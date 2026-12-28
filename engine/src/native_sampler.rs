// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! Sampler nativo "Rhodes Sampler" integrado en Lanzadera.
//!
//! Portado del plugin Rhodes Sampler (GPL-3.0-or-later, del mismo autor):
//! - Escaneo de carpeta (wav/flac/aiff/aif/mp3, hasta 3 niveles), detección de
//!   nota por nombre de archivo o chunk `smpl`, capas ordenadas por RMS.
//! - Motor polifónico (hermite, envolvente, sustain, robo de voces) y efectos
//!   tremolo/auto-pan, chorus y delay estéreo con ping-pong y sync a tempo.
//! - Caché global de hasta 2 carpetas por frecuencia de muestreo, hilo de carga
//!   con progreso y última carpeta usada como respaldo.
//!
//! Integración Lanzadera:
//! - `SamplerHub` vive en `SessionShared` (UI/estado), publica mapas por pista
//!   con `ArcSwapOption` y el renderer los lee sin locks.
//! - El renderer posee `NativeSamplerTrack` por pista (pool de voces + FX) y
//!   consume la cola neutral `pev` con precisión de sample.
//! - Los datos de parámetros llegan al hilo de audio por `SamplerAudio` (POD).
use std::collections::BTreeMap;
use std::f32::consts::TAU;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;

use arc_swap::ArcSwapOption;
use lanzadera_core::audio_state::SessionAudio;
use lanzadera_core::sampler::{
    is_native_sampler_path, DelaySync, LayerMode, RhodesSamplerState, SamplerAudio,
    NATIVE_SAMPLER_PATH,
};
use lanzadera_core::{SessionState, MAX_TRACKS};
use regex::Regex;
use rubato::{FftFixedIn, Resampler};
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::DecoderOptions;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

use crate::plugin_events::{EvKind, PluginEv};

// ---------------------------------------------------------------------------
// Progreso / peticiones de carga
// ---------------------------------------------------------------------------

/// Progreso de carga por pista, compartido con la GUI sin locks.
#[derive(Default)]
pub struct LoadProgress {
    pub loading: AtomicBool,
    pub done: AtomicU32,
    pub total: AtomicU32,
}

#[derive(Clone, Debug)]
struct SamplerRequest {
    track: usize,
    path: PathBuf,
    sample_rate: u32,
    force: bool,
}

/// Estado visible de la carga de una pista.
#[derive(Clone, Copy, Debug, Default)]
pub struct ProgressSnapshot {
    pub loading: bool,
    pub done: u32,
    pub total: u32,
}

/// Estadísticas de un mapa cargado.
#[derive(Clone, Copy, Debug)]
pub struct MapStats {
    pub notes: usize,
    pub samples: usize,
    pub lo: u8,
    pub hi: u8,
    pub min_layers: usize,
    pub max_layers: usize,
    pub megabytes: f32,
}

// ---------------------------------------------------------------------------
// Muestras y mapa
// ---------------------------------------------------------------------------

#[derive(Clone)]
pub struct SampleEntry {
    pub path: PathBuf,
    pub base_note: u8,
    /// Audio intercalado (1 o 2 canales), ya en la frecuencia de muestreo del host.
    pub frames: Arc<Vec<f32>>,
    pub channels: u8,
    /// Volumen RMS de los primeros 0.5 s (para ordenar capas).
    pub rms: f32,
}

/// nota MIDI base → capas ordenadas de suave a fuerte.
#[derive(Default)]
pub struct SampleMap {
    notes: BTreeMap<u8, Vec<SampleEntry>>,
    /// Carpeta y frecuencia de muestreo con las que se cargó.
    pub source: Option<(PathBuf, u32)>,
}

impl SampleMap {
    pub fn is_empty(&self) -> bool {
        self.notes.is_empty()
    }

    pub fn layer_count(&self, note: u8) -> usize {
        self.notes.get(&note).map(|v| v.len()).unwrap_or(0)
    }

    /// 128 bits (dos u64) con las notas que tienen alguna muestra mapeada.
    pub fn mapped_mask(&self) -> [u64; 2] {
        let mut mask = [0u64; 2];
        for &n in self.notes.keys() {
            let n = n.min(127) as usize;
            mask[n / 64] |= 1u64 << (n % 64);
        }
        mask
    }

    pub fn stats(&self) -> Option<MapStats> {
        let lo = *self.notes.keys().next()?;
        let hi = *self.notes.keys().next_back()?;
        let samples: usize = self.notes.values().map(|v| v.len()).sum();
        let bytes: usize = self
            .notes
            .values()
            .flatten()
            .map(|e| e.frames.len() * 4)
            .sum();
        Some(MapStats {
            notes: self.notes.len(),
            samples,
            lo,
            hi,
            min_layers: self.notes.values().map(|v| v.len()).min().unwrap_or(0),
            max_layers: self.notes.values().map(|v| v.len()).max().unwrap_or(0),
            megabytes: bytes as f32 / (1024.0 * 1024.0),
        })
    }

    /// Nota cargada más cercana a `query` (empate → la de abajo).
    pub fn nearest_note(&self, query: u8) -> Option<u8> {
        let below = self.notes.range(..=query).next_back().map(|(k, _)| *k);
        let above = self.notes.range(query..).next().map(|(k, _)| *k);
        match (below, above) {
            (Some(b), Some(a)) => {
                if (query - b) <= (a - query) {
                    Some(b)
                } else {
                    Some(a)
                }
            }
            (Some(b), None) => Some(b),
            (None, Some(a)) => Some(a),
            _ => None,
        }
    }

    /// Elige la muestra para `query` según velocity (0..1) o round robin.
    pub fn pick(
        &self,
        query: u8,
        velocity: f32,
        mode: LayerMode,
        rr_counter: usize,
    ) -> Option<&SampleEntry> {
        let note = self.nearest_note(query)?;
        let layers = self.notes.get(&note)?;
        let n = layers.len();
        if n == 0 {
            return None;
        }
        let idx = match mode {
            LayerMode::Velocity => ((velocity.clamp(0.0, 1.0) * n as f32) as usize).min(n - 1),
            LayerMode::RoundRobin => rr_counter % n,
        };
        layers.get(idx)
    }
}

// ---------------------------------------------------------------------------
// Nombre de archivo → nota MIDI
// ---------------------------------------------------------------------------

fn note_offset(letter: &str) -> Option<i16> {
    match letter.to_ascii_lowercase().as_str() {
        "c" | "do" => Some(0),
        "d" | "re" => Some(2),
        "e" | "mi" => Some(4),
        "f" | "fa" => Some(5),
        "g" | "sol" => Some(7),
        "a" | "la" => Some(9),
        "b" | "si" => Some(11),
        _ => None,
    }
}

/// Nombre de nota + octava (C3 = 48, convención C4 = 60). Acepta Do/Re/Mi…
/// y exige que la letra no esté pegada a otra letra (evita "take2" → E2).
fn parse_note_name(stem: &str) -> Option<(usize, u8)> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(
            r"(?i)(?:^|[^a-z])(sol|do|re|mi|fa|la|si|[a-g])(sharp|flat|#|b|s)?(-?\d)(?:[^0-9]|$)",
        )
        .unwrap()
    });
    for caps in re.captures_iter(stem) {
        let letter = caps.get(1)?;
        let mut off = note_offset(letter.as_str())?;
        match caps
            .get(2)
            .map(|m| m.as_str().to_ascii_lowercase())
            .as_deref()
        {
            Some("#") | Some("s") | Some("sharp") => off += 1,
            Some("b") | Some("flat") => off -= 1,
            _ => {}
        }
        let octave: i16 = caps[3].parse().ok()?;
        let midi = (octave + 1) * 12 + off;
        if (0..=127).contains(&midi) {
            return Some((letter.start(), midi as u8));
        }
    }
    // camelCase pegado al nombre: "RhodesA4", "PianoBb3" (la nota va en mayúscula)
    static RE_CAMEL: OnceLock<Regex> = OnceLock::new();
    let re2 = RE_CAMEL
        .get_or_init(|| Regex::new(r"[a-z]([A-G])(#|b)?(-?\d)(?:[^0-9]|$)").unwrap());
    if let Some(caps) = re2.captures(stem) {
        let letter = caps.get(1)?;
        let mut off = note_offset(letter.as_str())?;
        match caps.get(2).map(|m| m.as_str()) {
            Some("#") => off += 1,
            Some("b") => off -= 1,
            _ => {}
        }
        let octave: i16 = caps[3].parse().ok()?;
        let midi = (octave + 1) * 12 + off;
        if (0..=127).contains(&midi) {
            return Some((letter.start(), midi as u8));
        }
    }
    None
}

/// Número MIDI suelto de 2–3 dígitos entre separadores ("060_C3", "Rhodes_60").
fn parse_numeric(stem: &str) -> Option<(usize, u8)> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"(?:^|[^0-9A-Za-z])(\d{2,3})(?:[^0-9A-Za-z]|$)").unwrap());
    for caps in re.captures_iter(stem) {
        let m = caps.get(1)?;
        if let Ok(n) = m.as_str().parse::<u16>() {
            if n <= 127 {
                return Some((m.start(), n as u8));
            }
        }
    }
    None
}

pub fn parse_note_from_filename(path: &Path) -> Option<u8> {
    let stem = path.file_stem()?.to_str()?;
    let name = parse_note_name(stem);
    let num = parse_numeric(stem);
    match (name, num) {
        // "060_C3" / "041-F2": el número va primero y coincide con la nota → manda el número
        // (así respeta la convención de octavas del autor, p. ej. C3 = 60).
        (Some((npos, n)), Some((xpos, x)))
            if xpos < npos && x >= 21 && (n as i16 - x as i16).rem_euclid(12) == 0 =>
        {
            Some(x)
        }
        (Some((_, n)), _) => Some(n),
        (None, Some((_, x))) => Some(x),
        _ => None,
    }
}

/// Nota raíz desde el chunk `smpl` de un WAV.
fn read_smpl_unity_note(path: &Path) -> Option<u8> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = fs::File::open(path).ok()?;
    let mut header = [0u8; 12];
    file.read_exact(&mut header).ok()?;
    if &header[0..4] != b"RIFF" || &header[8..12] != b"WAVE" {
        return None;
    }
    loop {
        let mut hdr = [0u8; 8];
        if file.read_exact(&mut hdr).is_err() {
            break;
        }
        let size = u32::from_le_bytes(hdr[4..8].try_into().ok()?) as u64;
        if &hdr[0..4] == b"smpl" {
            if size < 16 {
                return None;
            }
            file.seek(SeekFrom::Current(12)).ok()?;
            let mut unity = [0u8; 4];
            file.read_exact(&mut unity).ok()?;
            let n = u32::from_le_bytes(unity);
            return if n <= 127 { Some(n as u8) } else { None };
        }
        if file.seek(SeekFrom::Current((size + (size & 1)) as i64)).is_err() {
            break;
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Decodificación y resampleo
// ---------------------------------------------------------------------------

fn load_audio_file(path: &Path) -> Result<(Vec<f32>, u8, u32), String> {
    let file = fs::File::open(path).map_err(|e| e.to_string())?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| e.to_string())?;
    let mut format = probed.format;
    let track = format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != symphonia::core::codecs::CODEC_TYPE_NULL)
        .ok_or_else(|| "No audio track".to_string())?;
    let track_id = track.id;
    let sample_rate = track
        .codec_params
        .sample_rate
        .ok_or_else(|| "Unknown sample rate".to_string())?;
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| e.to_string())?;

    let mut out_channels = 0usize;
    let mut samples: Vec<f32> = Vec::new();
    let mut buf: Option<SampleBuffer<f32>> = None;

    while let Ok(packet) = format.next_packet() {
        if packet.track_id() != track_id {
            continue;
        }
        match decoder.decode(&packet) {
            Ok(audio) => {
                let spec = *audio.spec();
                let ch = spec.channels.count();
                if buf.is_none() {
                    buf = Some(SampleBuffer::new(audio.capacity() as u64, spec));
                    out_channels = ch;
                }
                let b = buf.as_mut().unwrap();
                b.copy_interleaved_ref(audio);
                if ch <= 2 {
                    samples.extend_from_slice(b.samples());
                } else {
                    // más de 2 canales: nos quedamos con L/R
                    for fr in b.samples().chunks_exact(ch) {
                        samples.push(fr[0]);
                        samples.push(fr[1]);
                    }
                }
            }
            Err(symphonia::core::errors::Error::DecodeError(_)) => continue,
            Err(_) => break,
        }
    }
    if samples.is_empty() {
        return Err("Decoded zero samples".into());
    }
    Ok((samples, out_channels.clamp(1, 2) as u8, sample_rate))
}

fn resample_to_host(
    samples: &[f32],
    channels: u8,
    from: u32,
    to: u32,
) -> Result<Vec<f32>, String> {
    if from == to {
        return Ok(samples.to_vec());
    }
    let ch = channels as usize;
    let frames = samples.len() / ch;
    if frames == 0 {
        return Ok(Vec::new());
    }
    let planar: Vec<Vec<f32>> = (0..ch)
        .map(|c| (0..frames).map(|i| samples[i * ch + c]).collect())
        .collect();

    let mut rs = FftFixedIn::<f32>::new(from as usize, to as usize, 1024, 2, ch)
        .map_err(|e| e.to_string())?;
    let delay = rs.output_delay();
    let expected = (frames as f64 * to as f64 / from as f64).round() as usize;
    let mut out: Vec<Vec<f32>> = (0..ch)
        .map(|_| Vec::with_capacity(expected + delay + 2048))
        .collect();

    let mut pos = 0usize;
    while out[0].len() < expected + delay {
        let need = rs.input_frames_next();
        let chunk: Vec<Vec<f32>> = (0..ch)
            .map(|c| {
                let mut v = vec![0.0f32; need];
                if pos < frames {
                    let take = need.min(frames - pos);
                    v[..take].copy_from_slice(&planar[c][pos..pos + take]);
                }
                v
            })
            .collect();
        let o = rs.process(&chunk, None).map_err(|e| e.to_string())?;
        for c in 0..ch {
            out[c].extend_from_slice(&o[c]);
        }
        pos += need;
    }

    let mut inter = Vec::with_capacity(expected * ch);
    for i in 0..expected {
        for c in 0..ch {
            if let Some(v) = out[c].get(delay + i) {
                inter.push(*v);
            }
        }
    }
    Ok(inter)
}

fn rms_of_start(frames: &[f32], channels: u8, sr: u32) -> f32 {
    let ch = channels as usize;
    let n = ((sr as f32 * 0.5) as usize).min(frames.len() / ch);
    if n == 0 {
        return 0.0;
    }
    let mut acc = 0.0f64;
    for i in 0..n {
        let mut s = 0.0f32;
        for c in 0..ch {
            s += frames[i * ch + c];
        }
        let m = (s / ch as f32) as f64;
        acc += m * m;
    }
    (acc / n as f64).sqrt() as f32
}

fn is_audio(p: &Path) -> bool {
    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if name.starts_with('.') {
        return false; // ._archivo.wav de macOS, etc.
    }
    matches!(
        p.extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .as_deref(),
        Some("wav" | "flac" | "aiff" | "aif" | "mp3")
    )
}

fn is_archive_path(p: &Path) -> bool {
    matches!(
        p.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref(),
        Some("zip" | "multisample")
    )
}

fn cache_root() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))?;
    Some(base.join("lanzadera").join("sampler_archives"))
}

fn sanitize_name(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' || ch == '.' {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() { "archive".into() } else { out }
}

fn extract_archive(path: &Path) -> Result<PathBuf, String> {
    let root = cache_root().ok_or_else(|| "No se pudo resolver carpeta de caché".to_string())?;
    std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    let mtime = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("archive");
    let name = format!("{}_{}", sanitize_name(stem), mtime);
    let dest = root.join(name);
    let marker = dest.join(".extracted_ok");
    if marker.is_file() {
        return Ok(dest);
    }
    if dest.exists() {
        let _ = std::fs::remove_dir_all(&dest);
    }
    std::fs::create_dir_all(&dest).map_err(|e| e.to_string())?;
    // Preferir unzip; fallback a 7z.
    let status = std::process::Command::new("unzip")
        .arg("-oq")
        .arg(path)
        .arg("-d")
        .arg(&dest)
        .status();
    let ok = match status {
        Ok(s) => s.success(),
        Err(_) => false,
    };
    if !ok {
        let status7 = std::process::Command::new("7z")
            .arg("x")
            .arg(format!("-o{}", dest.to_string_lossy()))
            .arg("-y")
            .arg(path)
            .status()
            .map_err(|e| format!("No se pudo extraer el archivo (unzip/7z): {e}"))?;
        if !status7.success() {
            return Err("7z no pudo extraer el archivo".into());
        }
    }
    let _ = std::fs::write(&marker, b"ok");
    Ok(dest)
}

fn resolve_scan_dir(path: &Path) -> Result<PathBuf, String> {
    if path.is_dir() {
        return Ok(path.to_path_buf());
    }
    if path.is_file() && is_archive_path(path) {
        return extract_archive(path);
    }
    Err("La ruta no es una carpeta ni un archivo .zip/.multisample".into())
}

fn collect_audio_files(dir: &Path, depth: u32, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            if depth > 0 {
                collect_audio_files(&p, depth - 1, out);
            }
        } else if is_audio(&p) {
            out.push(p);
        }
    }
}

fn load_one(p: &Path, host_sr: u32) -> Option<SampleEntry> {
    let midi = parse_note_from_filename(p).or_else(|| read_smpl_unity_note(p));
    let Some(midi) = midi else {
        eprintln!("[sampler] Sin nota detectable, se omite: {}", p.display());
        return None;
    };
    let (raw, channels, sr) = match load_audio_file(p) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("[sampler] Error al cargar {}: {e}", p.display());
            return None;
        }
    };
    let frames = match resample_to_host(&raw, channels, sr, host_sr) {
        Ok(f) if !f.is_empty() => f,
        _ => {
            eprintln!("[sampler] Error de resampleo: {}", p.display());
            return None;
        }
    };
    let rms = rms_of_start(&frames, channels, host_sr);
    Some(SampleEntry {
        path: p.to_path_buf(),
        base_note: midi,
        frames: Arc::new(frames),
        channels,
        rms,
    })
}

/// Escanea la carpeta (hasta 3 niveles), carga en paralelo y arma el mapa.
/// También acepta archivos .zip/.multisample (se extraen a caché).
pub fn scan_folder(path: &Path, host_sr: u32, progress: &LoadProgress) -> SampleMap {
    let scan_dir = match resolve_scan_dir(path) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("[sampler] No se pudo abrir {}: {e}", path.display());
            return SampleMap::default();
        }
    };
    let mut files = Vec::new();
    collect_audio_files(&scan_dir, 3, &mut files);
    files.sort();

    progress.done.store(0, Ordering::Relaxed);
    progress.total.store(files.len() as u32, Ordering::Relaxed);

    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<SampleEntry>> = Mutex::new(Vec::new());
    let n_threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .clamp(1, 8);

    std::thread::scope(|s| {
        for _ in 0..n_threads {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= files.len() {
                    break;
                }
                if let Some(e) = load_one(&files[i], host_sr) {
                    results.lock().unwrap().push(e);
                }
                progress.done.fetch_add(1, Ordering::Relaxed);
            });
        }
    });

    let mut all = results.into_inner().unwrap();
    all.sort_by(|a, b| a.path.cmp(&b.path));

    let mut map = SampleMap {
        source: Some((path.to_path_buf(), host_sr)),
        ..Default::default()
    };
    for e in all {
        map.notes.entry(e.base_note).or_default().push(e);
    }
    for layers in map.notes.values_mut() {
        layers.sort_by(|a, b| {
            a.rms
                .partial_cmp(&b.rms)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.path.cmp(&b.path))
        });
    }
    map
}

// ---------------------------------------------------------------------------
// Caché global + última carpeta
// ---------------------------------------------------------------------------

static CACHE: Mutex<Vec<Arc<SampleMap>>> = Mutex::new(Vec::new());

fn cache_get(path: &Path, sr: u32) -> Option<Arc<SampleMap>> {
    let cache = CACHE.lock().ok()?;
    cache
        .iter()
        .find(|m| {
            m.source
                .as_ref()
                .map(|(p, r)| p == path && *r == sr)
                .unwrap_or(false)
        })
        .cloned()
}

fn cache_put(map: Arc<SampleMap>) {
    if let Ok(mut cache) = CACHE.lock() {
        cache.retain(|m| m.source != map.source);
        cache.push(map);
        while cache.len() > 2 {
            cache.remove(0);
        }
    }
}

fn last_folder_file() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("rhodes_sampler").join("last_folder"))
}

/// Última carpeta usada con éxito (respaldo para pistas nuevas).
pub fn read_last_folder() -> Option<String> {
    let txt = std::fs::read_to_string(last_folder_file()?).ok()?;
    let txt = txt.trim().to_string();
    if !txt.is_empty() && Path::new(&txt).is_dir() {
        Some(txt)
    } else {
        None
    }
}

fn write_last_folder(path: &Path) {
    if let Some(file) = last_folder_file() {
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(file, path.to_string_lossy().as_bytes());
    }
}

// ---------------------------------------------------------------------------
// Hub (UI/estado): mapas publicados por pista + hilo de carga
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
struct RequestKey {
    folder: String,
    sr: u32,
}

pub struct SamplerHub {
    maps: [ArcSwapOption<SampleMap>; MAX_TRACKS],
    progress: [LoadProgress; MAX_TRACKS],
    active_notes: [[AtomicU64; 2]; MAX_TRACKS],
    mapped_masks: [[AtomicU64; 2]; MAX_TRACKS],
    sample_rate: AtomicU32,
    requested: Mutex<[Option<RequestKey>; MAX_TRACKS]>,
    tx: Mutex<Sender<SamplerRequest>>,
}

impl SamplerHub {
    pub fn new() -> Arc<Self> {
        let (tx, rx) = mpsc::channel::<SamplerRequest>();
        let hub = Arc::new(Self {
            maps: std::array::from_fn(|_| ArcSwapOption::from(None)),
            progress: std::array::from_fn(|_| LoadProgress::default()),
            active_notes: std::array::from_fn(|_| [AtomicU64::new(0), AtomicU64::new(0)]),
            mapped_masks: std::array::from_fn(|_| [AtomicU64::new(0), AtomicU64::new(0)]),
            sample_rate: AtomicU32::new(44_100),
            requested: Mutex::new(std::array::from_fn(|_| None)),
            tx: Mutex::new(tx),
        });
        let weak = Arc::downgrade(&hub);
        let _ = std::thread::Builder::new()
            .name("lanzadera-sampler-loader".into())
            .spawn(move || loader_thread(rx, weak));
        hub
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate.load(Ordering::Relaxed)
    }

    /// Llamado al arrancar/reiniciar el audio. Si cambia la tasa, invalida los
    /// mapas (estaban remuestreados a otra frecuencia) y vuelve a pedirlos.
    pub fn set_sample_rate(&self, sr: u32, state: &SessionState) {
        let sr = sr.max(1);
        let prev = self.sample_rate.swap(sr, Ordering::Relaxed);
        if prev != sr {
            for t in 0..MAX_TRACKS {
                self.maps[t].store(None);
                self.mapped_masks[t][0].store(0, Ordering::Relaxed);
                self.mapped_masks[t][1].store(0, Ordering::Relaxed);
                self.progress[t].loading.store(false, Ordering::Relaxed);
                self.progress[t].done.store(0, Ordering::Relaxed);
                self.progress[t].total.store(0, Ordering::Relaxed);
            }
            if let Ok(mut req) = self.requested.lock() {
                for r in req.iter_mut() {
                    *r = None;
                }
            }
        }
        self.sync_tracks(state);
    }

    /// Sincroniza las pistas con el estado del proyecto. Barato: solo manda
    /// petición cuando cambia (marcador activo, carpeta o frecuencia).
    pub fn sync_tracks(&self, state: &SessionState) {
        let sr = self.sample_rate();
        for t in 0..MAX_TRACKS {
            let tr = state.tracks.get(t);
            let active = tr
                .map(|tr| is_native_sampler_path(tr.plugin_path.as_deref()))
                .unwrap_or(false);
            let folder = tr
                .map(|tr| tr.sampler.folder.trim().to_string())
                .unwrap_or_default();
            if !active || folder.is_empty() {
                let changed = {
                    let mut req = self.requested.lock().unwrap_or_else(|e| e.into_inner());
                    req[t].is_some()
                };
                if changed {
                    let mut req = self.requested.lock().unwrap_or_else(|e| e.into_inner());
                    req[t] = None;
                    self.maps[t].store(None);
                    self.mapped_masks[t][0].store(0, Ordering::Relaxed);
                    self.mapped_masks[t][1].store(0, Ordering::Relaxed);
                    self.progress[t].loading.store(false, Ordering::Relaxed);
                    self.progress[t].done.store(0, Ordering::Relaxed);
                    self.progress[t].total.store(0, Ordering::Relaxed);
                    self.active_notes[t][0].store(0, Ordering::Relaxed);
                    self.active_notes[t][1].store(0, Ordering::Relaxed);
                }
                continue;
            }
            let key = RequestKey {
                folder: folder.clone(),
                sr,
            };
            let need = {
                let mut req = self.requested.lock().unwrap_or_else(|e| e.into_inner());
                if req[t].as_ref() == Some(&key) {
                    false
                } else {
                    req[t] = Some(key);
                    true
                }
            };
            if need {
                let path = PathBuf::from(&folder);
                let supported = path.is_dir() || (path.is_file() && is_archive_path(&path));
                if supported {
                    self.send_request(SamplerRequest {
                        track: t,
                        path,
                        sample_rate: sr,
                        force: false,
                    });
                } else {
                    // Ruta inexistente o a medio escribir: sin mapa, sin carga.
                    // No fijamos la petición para reintentar si la carpeta aparece luego.
                    if let Ok(mut req) = self.requested.lock() {
                        req[t] = None;
                    }
                    self.maps[t].store(None);
                    self.mapped_masks[t][0].store(0, Ordering::Relaxed);
                    self.mapped_masks[t][1].store(0, Ordering::Relaxed);
                    self.progress[t].loading.store(false, Ordering::Relaxed);
                    self.progress[t].done.store(0, Ordering::Relaxed);
                    self.progress[t].total.store(0, Ordering::Relaxed);
                }
            }
        }
    }

    fn send_request(&self, req: SamplerRequest) {
        if let Ok(tx) = self.tx.lock() {
            let _ = tx.send(req);
        }
    }

    /// Recarga forzada de la carpeta actual de la pista (botón Recargar).
    pub fn reload_track(&self, t: usize, folder: &str) {
        if t >= MAX_TRACKS {
            return;
        }
        let folder = folder.trim();
        let path = PathBuf::from(folder);
        let supported = path.is_dir() || (path.is_file() && is_archive_path(&path));
        if folder.is_empty() || !supported {
            return;
        }
        self.progress[t].loading.store(true, Ordering::Relaxed);
        self.progress[t].done.store(0, Ordering::Relaxed);
        self.progress[t].total.store(0, Ordering::Relaxed);
        self.send_request(SamplerRequest {
            track: t,
            path,
            sample_rate: self.sample_rate(),
            force: true,
        });
    }

    pub fn map_arc(&self, t: usize) -> Option<Arc<SampleMap>> {
        if t >= MAX_TRACKS {
            return None;
        }
        self.maps[t].load_full()
    }

    pub fn stats(&self, t: usize) -> Option<MapStats> {
        self.map_arc(t).and_then(|m| m.stats())
    }

    /// Mapa para render offline a una tasa distinta de la del stream (bloqueante,
    /// fuera del hilo de audio). Usa la caché global o escanea al vuelo.
    pub fn map_for_offline(&self, t: usize, sr: u32, folder: &str) -> Option<Arc<SampleMap>> {
        let folder = folder.trim();
        if folder.is_empty() {
            return None;
        }
        let path = PathBuf::from(folder);
        let supported = path.is_dir() || (path.is_file() && is_archive_path(&path));
        if !supported {
            return None;
        }
        if sr == self.sample_rate() {
            if let Some(m) = self.map_arc(t) {
                if m.source.as_ref().map(|(_, r)| *r == sr).unwrap_or(false) {
                    return Some(m);
                }
            }
        }
        if let Some(m) = cache_get(&path, sr) {
            return Some(m);
        }
        let progress = LoadProgress::default();
        let map = Arc::new(scan_folder(&path, sr, &progress));
        if map.is_empty() {
            return None;
        }
        cache_put(map.clone());
        Some(map)
    }

    pub fn progress(&self, t: usize) -> ProgressSnapshot {
        if t >= MAX_TRACKS {
            return ProgressSnapshot::default();
        }
        let p = &self.progress[t];
        ProgressSnapshot {
            loading: p.loading.load(Ordering::Relaxed),
            done: p.done.load(Ordering::Relaxed),
            total: p.total.load(Ordering::Relaxed),
        }
    }

    pub fn mapped_notes_mask(&self, t: usize) -> [u64; 2] {
        if t >= MAX_TRACKS {
            return [0, 0];
        }
        [
            self.mapped_masks[t][0].load(Ordering::Relaxed),
            self.mapped_masks[t][1].load(Ordering::Relaxed),
        ]
    }

    pub fn active_notes_mask(&self, t: usize) -> [u64; 2] {
        if t >= MAX_TRACKS {
            return [0, 0];
        }
        [
            self.active_notes[t][0].load(Ordering::Relaxed),
            self.active_notes[t][1].load(Ordering::Relaxed),
        ]
    }

    pub fn publish_active(&self, t: usize, mask: [u64; 2]) {
        if t < MAX_TRACKS {
            self.active_notes[t][0].store(mask[0], Ordering::Relaxed);
            self.active_notes[t][1].store(mask[1], Ordering::Relaxed);
        }
    }

    /// Publica un mapa recién cargado (lo llama el hilo de carga).
    fn publish_map(&self, t: usize, map: Arc<SampleMap>) {
        if t >= MAX_TRACKS {
            return;
        }
        let mask = map.mapped_mask();
        self.maps[t].store(Some(map));
        self.mapped_masks[t][0].store(mask[0], Ordering::Relaxed);
        self.mapped_masks[t][1].store(mask[1], Ordering::Relaxed);
    }

}

fn process_request(hub: &Arc<SamplerHub>, req: SamplerRequest) {
    let t = req.track;
    if t >= MAX_TRACKS {
        return;
    }
    let same = |m: &SampleMap| {
        m.source
            .as_ref()
            .map(|(p, r)| *p == req.path && *r == req.sample_rate)
            .unwrap_or(false)
    };
    if !req.force {
        if let Some(cur) = hub.maps[t].load_full() {
            if same(&cur) {
                hub.progress[t].loading.store(false, Ordering::Relaxed);
                return;
            }
        }
        if let Some(cached) = cache_get(&req.path, req.sample_rate) {
            eprintln!(
                "[sampler] Reutilizando muestras en caché de {}",
                req.path.display()
            );
            write_last_folder(&req.path);
            hub.publish_map(t, cached);
            hub.progress[t].loading.store(false, Ordering::Relaxed);
            return;
        }
    }

    hub.progress[t].loading.store(true, Ordering::Relaxed);
    hub.progress[t].done.store(0, Ordering::Relaxed);
    hub.progress[t].total.store(0, Ordering::Relaxed);
    eprintln!(
        "[sampler] Cargando {} @ {} Hz",
        req.path.display(),
        req.sample_rate
    );
    let new_map = Arc::new(scan_folder(&req.path, req.sample_rate, &hub.progress[t]));
    let notes = new_map.stats().map(|s| s.notes).unwrap_or(0);
    if notes > 0 {
        cache_put(new_map.clone());
        write_last_folder(&req.path);
    }
    hub.publish_map(t, new_map);
    hub.progress[t].loading.store(false, Ordering::Relaxed);
    eprintln!("[sampler] {} notas cargadas", notes);
}

fn loader_thread(rx: Receiver<SamplerRequest>, hub: Weak<SamplerHub>) {
    while let Ok(first) = rx.recv() {
        let mut batch = vec![first];
        while let Ok(r) = rx.try_recv() {
            batch.push(r);
        }
        // Si hay varios pedidos para la misma pista, nos quedamos con el último.
        let mut by_track: Vec<Option<SamplerRequest>> = (0..MAX_TRACKS).map(|_| None).collect();
        for req in batch {
            let t = req.track;
            if t < MAX_TRACKS {
                by_track[t] = Some(req);
            }
        }
        for req in by_track.into_iter().flatten() {
            let Some(hub) = hub.upgrade() else {
                return;
            };
            process_request(&hub, req);
        }
        // Pequeña espera para no consumir CPU si llegan ráfagas.
        std::thread::sleep(Duration::from_millis(1));
    }
}

// ---------------------------------------------------------------------------
// Motor de voces
// ---------------------------------------------------------------------------

pub const MAX_VOICES: usize = 32;
const SILENCE_THRESHOLD: f32 = 1e-4;
/// Fundido en los últimos frames de la muestra para evitar clics al terminar.
const END_FADE_FRAMES: f64 = 256.0;

#[derive(Clone, Copy, PartialEq)]
enum EnvState {
    Attack,
    Sustain,
    Release,
}

/// Coeficientes que se calculan una vez por bloque.
#[derive(Clone, Copy)]
pub struct EnvCoefs {
    pub attack_inc: f32,
    pub release_mul: f32,
    pub gain: f32,
}

impl EnvCoefs {
    pub fn new(attack_ms: f32, release_ms: f32, gain_db: f32, sr: f32) -> Self {
        let attack_inc = if attack_ms <= 0.05 {
            1.0
        } else {
            1.0 / (attack_ms * 0.001 * sr)
        };
        // `release_ms` = tiempo aprox. hasta -60 dB
        let release_mul = (-6.9078 / (release_ms.max(1.0) * 0.001 * sr)).exp();
        Self {
            attack_inc,
            release_mul,
            gain: 10f32.powf(gain_db / 20.0),
        }
    }
}

#[derive(Clone)]
struct Voice {
    active: bool,
    midi_note: u8,
    amp: f32,
    frames: Option<Arc<Vec<f32>>>,
    channels: usize,
    total_frames: f64,
    playhead: f64,
    pitch_ratio: f64,
    env_state: EnvState,
    env_level: f32,
    key_down: bool,
    pedal_held: bool,
    age: u64,
}

impl Default for Voice {
    fn default() -> Self {
        Self {
            active: false,
            midi_note: 0,
            amp: 0.0,
            frames: None,
            channels: 2,
            total_frames: 0.0,
            playhead: 0.0,
            pitch_ratio: 1.0,
            env_state: EnvState::Release,
            env_level: 0.0,
            key_down: false,
            pedal_held: false,
            age: 0,
        }
    }
}

#[inline]
fn hermite(frac: f32, p0: f32, p1: f32, p2: f32, p3: f32) -> f32 {
    let c1 = 0.5 * (p2 - p0);
    let c2 = p0 - 2.5 * p1 + 2.0 * p2 - 0.5 * p3;
    let c3 = 0.5 * (p3 - p0) + 1.5 * (p1 - p2);
    ((c3 * frac + c2) * frac + c1) * frac + p1
}

impl Voice {
    fn stop(&mut self) {
        self.active = false;
        self.frames = None; // suelta la referencia a la muestra
    }

    #[inline]
    fn render(&mut self, c: &EnvCoefs) -> (f32, f32) {
        let Some(frames) = self.frames.as_ref() else {
            self.active = false;
            return (0.0, 0.0);
        };
        let total = self.total_frames as usize;
        if total == 0 || self.playhead < 0.0 || self.playhead >= self.total_frames {
            self.stop();
            return (0.0, 0.0);
        }
        let idx = self.playhead as usize;
        let frac = self.playhead.fract() as f32;
        let last = total - 1;
        let i0 = idx.saturating_sub(1).min(last);
        let i1 = idx.min(last);
        let i2 = (idx + 1).min(last);
        let i3 = (idx + 2).min(last);

        let (sl, sr) = if self.channels == 1 {
            let s = hermite(frac, frames[i0], frames[i1], frames[i2], frames[i3]);
            (s, s)
        } else {
            (
                hermite(
                    frac,
                    frames[i0 * 2],
                    frames[i1 * 2],
                    frames[i2 * 2],
                    frames[i3 * 2],
                ),
                hermite(
                    frac,
                    frames[i0 * 2 + 1],
                    frames[i1 * 2 + 1],
                    frames[i2 * 2 + 1],
                    frames[i3 * 2 + 1],
                ),
            )
        };

        let remaining = self.total_frames - self.playhead;
        self.playhead += self.pitch_ratio;

        match self.env_state {
            EnvState::Attack => {
                self.env_level += c.attack_inc;
                if self.env_level >= 1.0 {
                    self.env_level = 1.0;
                    self.env_state = EnvState::Sustain;
                }
            }
            EnvState::Sustain => {}
            EnvState::Release => {
                self.env_level *= c.release_mul;
                if self.env_level < SILENCE_THRESHOLD {
                    self.stop();
                    return (0.0, 0.0);
                }
            }
        }

        if self.playhead >= self.total_frames {
            self.stop();
            return (0.0, 0.0);
        }

        let end_fade = if remaining < END_FADE_FRAMES {
            (remaining / END_FADE_FRAMES) as f32
        } else {
            1.0
        };
        let a = self.amp * self.env_level * c.gain * end_fade;
        (sl * a, sr * a)
    }
}

pub struct VoicePool {
    voices: [Voice; MAX_VOICES],
    next_age: u64,
    pedal: bool,
}

impl Default for VoicePool {
    fn default() -> Self {
        Self {
            voices: std::array::from_fn(|_| Voice::default()),
            next_age: 0,
            pedal: false,
        }
    }
}

impl VoicePool {
    pub fn reset(&mut self) {
        for v in &mut self.voices {
            v.stop();
        }
        self.next_age = 0;
        self.pedal = false;
    }

    /// `ratio` = relación de velocidad de reproducción respecto a la muestra original.
    #[allow(clippy::too_many_arguments)]
    pub fn note_on(
        &mut self,
        note: u8,
        amp: f32,
        entry: &SampleEntry,
        ratio: f64,
        max_voices: usize,
        start_frame: f64,
    ) {
        let max_v = max_voices.clamp(1, MAX_VOICES);

        // libre → si no, la más vieja en release → si no, la más vieja
        let slot = self.voices[..max_v]
            .iter()
            .position(|v| !v.active)
            .or_else(|| {
                self.voices[..max_v]
                    .iter()
                    .enumerate()
                    .filter(|(_, v)| v.env_state == EnvState::Release)
                    .min_by_key(|(_, v)| v.age)
                    .map(|(i, _)| i)
            })
            .unwrap_or_else(|| {
                self.voices[..max_v]
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, v)| v.age)
                    .map(|(i, _)| i)
                    .unwrap_or(0)
            });

        let ch = entry.channels.max(1) as usize;
        let total = (entry.frames.len() / ch) as f64;
        let start = start_frame.clamp(0.0, (total - 1.0).max(0.0));
        self.voices[slot] = Voice {
            active: true,
            midi_note: note,
            amp,
            frames: Some(entry.frames.clone()),
            channels: ch,
            total_frames: total,
            playhead: start,
            pitch_ratio: ratio,
            env_state: EnvState::Attack,
            env_level: 0.0,
            key_down: true,
            pedal_held: false,
            age: self.next_age,
        };
        self.next_age = self.next_age.wrapping_add(1);
    }

    pub fn note_off(&mut self, note: u8) {
        let pedal = self.pedal;
        for v in &mut self.voices {
            if v.active && v.key_down && v.midi_note == note {
                v.key_down = false;
                if pedal {
                    v.pedal_held = true;
                } else {
                    v.env_state = EnvState::Release;
                }
            }
        }
    }

    pub fn set_pedal(&mut self, down: bool) {
        self.pedal = down;
        if !down {
            for v in &mut self.voices {
                if v.active && v.pedal_held {
                    v.pedal_held = false;
                    v.env_state = EnvState::Release;
                }
            }
        }
    }

    pub fn all_notes_off(&mut self) {
        for v in &mut self.voices {
            if v.active {
                v.key_down = false;
                v.pedal_held = false;
                v.env_state = EnvState::Release;
            }
        }
    }

    #[inline]
    pub fn render_sample(&mut self, c: &EnvCoefs) -> (f32, f32) {
        let (mut l, mut r) = (0.0, 0.0);
        for v in &mut self.voices {
            if v.active {
                let (a, b) = v.render(c);
                l += a;
                r += b;
            }
        }
        (l, r)
    }

    pub fn active_mask(&self) -> [u64; 2] {
        let (mut lo, mut hi) = (0u64, 0u64);
        for v in &self.voices {
            if v.active {
                if v.midi_note < 64 {
                    lo |= 1 << v.midi_note;
                } else {
                    hi |= 1 << (v.midi_note - 64);
                }
            }
        }
        [lo, hi]
    }

    pub fn active_count(&self) -> usize {
        self.voices.iter().filter(|v| v.active).count()
    }
}

// ---------------------------------------------------------------------------
// Efectos del bus maestro: tremolo, chorus, delay estéreo
// ---------------------------------------------------------------------------

struct DelayLine {
    buf: Vec<f32>,
    write: usize,
}

impl DelayLine {
    fn new(len: usize) -> Self {
        Self {
            buf: vec![0.0; len.max(8)],
            write: 0,
        }
    }

    fn clear(&mut self) {
        self.buf.iter_mut().for_each(|s| *s = 0.0);
        self.write = 0;
    }

    /// Lee `delay` muestras atrás (interpolación lineal). Llamar antes de `push`.
    #[inline]
    fn read(&self, delay: f32) -> f32 {
        let len = self.buf.len();
        let d = delay.clamp(1.0, (len - 2) as f32);
        let mut rpos = self.write as f32 - d;
        if rpos < 0.0 {
            rpos += len as f32;
        }
        let i0 = (rpos as usize) % len;
        let i1 = (i0 + 1) % len;
        let frac = rpos - rpos.floor();
        self.buf[i0] * (1.0 - frac) + self.buf[i1] * frac
    }

    #[inline]
    fn push(&mut self, x: f32) {
        self.buf[self.write] = x;
        self.write += 1;
        if self.write >= self.buf.len() {
            self.write = 0;
        }
    }
}

#[derive(Default)]
pub struct Tremolo {
    phase: f32,
}

impl Tremolo {
    pub fn reset(&mut self) {
        self.phase = 0.0;
    }

    #[inline]
    pub fn process(&mut self, l: f32, r: f32, rate: f32, depth: f32, sr: f32) -> (f32, f32) {
        if depth <= 0.0001 {
            return (l, r);
        }
        self.phase += rate / sr;
        if self.phase >= 1.0 {
            self.phase -= 1.0;
        }
        let s = (self.phase * TAU).sin();
        // canales en oposición de fase (estilo Suitcase)
        let gl = 1.0 - depth * 0.5 * (1.0 + s);
        let gr = 1.0 - depth * 0.5 * (1.0 - s);
        (l * gl, r * gr)
    }
}

pub struct Chorus {
    l: DelayLine,
    r: DelayLine,
    phase: f32,
}

impl Chorus {
    pub fn new(sr: f32) -> Self {
        let len = (sr * 0.06) as usize + 8;
        Self {
            l: DelayLine::new(len),
            r: DelayLine::new(len),
            phase: 0.0,
        }
    }

    pub fn reset(&mut self) {
        self.l.clear();
        self.r.clear();
        self.phase = 0.0;
    }

    #[inline]
    #[allow(clippy::too_many_arguments)]
    pub fn process(
        &mut self,
        l: f32,
        r: f32,
        rate: f32,
        depth: f32,
        mix: f32,
        sr: f32,
    ) -> (f32, f32) {
        // siempre alimentamos las líneas para no tener saltos al subir el mix
        let ms = sr * 0.001;
        let base = 11.0 * ms;
        let swing = depth * 5.0 * ms;

        self.phase += rate / sr;
        if self.phase >= 1.0 {
            self.phase -= 1.0;
        }
        let lfo = |ph: f32| (ph.fract() * TAU).sin();
        // dos voces por canal; L y R desfasados
        let wl = 0.5
            * (self.l.read(base + swing * lfo(self.phase))
                + self.l.read(base + swing * lfo(self.phase + 0.5)));
        let wr = 0.5
            * (self.r.read(base + swing * lfo(self.phase + 0.25))
                + self.r.read(base + swing * lfo(self.phase + 0.75)));
        self.l.push(l);
        self.r.push(r);

        if mix <= 0.0001 {
            return (l, r);
        }
        (
            l * (1.0 - mix) + wl * mix,
            r * (1.0 - mix) + wr * mix,
        )
    }
}

pub struct StereoDelay {
    l: DelayLine,
    r: DelayLine,
    lp_l: f32,
    lp_r: f32,
    cur_delay: f32,
}

impl StereoDelay {
    pub fn new(sr: f32) -> Self {
        let len = (sr * 2.1) as usize + 8;
        Self {
            l: DelayLine::new(len),
            r: DelayLine::new(len),
            lp_l: 0.0,
            lp_r: 0.0,
            cur_delay: sr * 0.3,
        }
    }

    pub fn reset(&mut self) {
        self.l.clear();
        self.r.clear();
        self.lp_l = 0.0;
        self.lp_r = 0.0;
    }

    /// `target_delay` en muestras; `tone_coeff` es el coeficiente del 1-polo del feedback.
    #[inline]
    #[allow(clippy::too_many_arguments)]
    pub fn process(
        &mut self,
        l: f32,
        r: f32,
        target_delay: f32,
        feedback: f32,
        tone_coeff: f32,
        pingpong: bool,
        mix: f32,
    ) -> (f32, f32) {
        // glide suave al cambiar el tiempo (evita clics)
        self.cur_delay += (target_delay - self.cur_delay) * 0.0006;

        let wl = self.l.read(self.cur_delay);
        let wr = self.r.read(self.cur_delay);
        self.lp_l += tone_coeff * (wl - self.lp_l);
        self.lp_r += tone_coeff * (wr - self.lp_r);
        let (fl, fr) = (self.lp_l * feedback, self.lp_r * feedback);

        if pingpong {
            // la entrada (mono) va a la izquierda; el feedback rebota entre lados
            self.l.push((l + r) * 0.5 + fr);
            self.r.push(fl);
        } else {
            self.l.push(l + fl);
            self.r.push(r + fr);
        }
        (l + wl * mix, r + wr * mix)
    }
}

// ---------------------------------------------------------------------------
// Runtime por pista (vive en el Renderer)
// ---------------------------------------------------------------------------

/// Suavizado lineal de 40 muestras (equivalente a SmoothingStyle::Linear(40)).
struct LinearSmooth {
    cur: f32,
    target: f32,
    step: f32,
    remaining: u32,
}

impl LinearSmooth {
    fn new(v: f32) -> Self {
        Self {
            cur: v,
            target: v,
            step: 0.0,
            remaining: 0,
        }
    }
    fn reset_to(&mut self, v: f32) {
        self.cur = v;
        self.target = v;
        self.step = 0.0;
        self.remaining = 0;
    }
    fn set_target(&mut self, v: f32) {
        if (v - self.target).abs() > 1e-9 {
            self.target = v;
            self.step = (v - self.cur) / 40.0;
            self.remaining = 40;
        }
    }
    #[inline]
    fn next(&mut self) -> f32 {
        if self.remaining > 0 {
            self.cur += self.step;
            self.remaining -= 1;
            if self.remaining == 0 {
                self.cur = self.target;
            }
        }
        self.cur
    }
}

/// Suavizado logarítmico de 40 muestras (para el cutoff del lowpass).
struct LogSmooth {
    cur: f32,
    target: f32,
    ratio: f32,
    remaining: u32,
}

impl LogSmooth {
    fn new(v: f32) -> Self {
        Self {
            cur: v,
            target: v,
            ratio: 1.0,
            remaining: 0,
        }
    }
    fn reset_to(&mut self, v: f32) {
        self.cur = v;
        self.target = v;
        self.ratio = 1.0;
        self.remaining = 0;
    }
    fn set_target(&mut self, v: f32) {
        if (v - self.target).abs() > 1e-4 {
            self.target = v;
            let c = self.cur.max(1.0);
            let t = v.max(1.0);
            self.ratio = (t / c).powf(1.0 / 40.0);
            self.remaining = 40;
        }
    }
    #[inline]
    fn next(&mut self) -> f32 {
        if self.remaining > 0 {
            self.cur *= self.ratio;
            self.remaining -= 1;
            if self.remaining == 0 {
                self.cur = self.target;
            }
        }
        self.cur
    }
}

/// Motor completo de una pista: pool de voces + cadena de FX nativa.
pub struct NativeSamplerTrack {
    sr: f32,
    voices: VoicePool,
    rr_counter: usize,
    lp_l: f32,
    lp_r: f32,
    lp_smooth: LogSmooth,
    tremolo: Tremolo,
    trem_depth_smooth: LinearSmooth,
    chorus: Chorus,
    chorus_mix_smooth: LinearSmooth,
    width_smooth: LinearSmooth,
    delay: StereoDelay,
    delay_fb_smooth: LinearSmooth,
    delay_mix_smooth: LinearSmooth,
    smooth_init: bool,
    was_active: bool,
}

impl NativeSamplerTrack {
    pub fn new(sr: u32) -> Self {
        let sr = sr.max(1) as f32;
        Self {
            sr,
            voices: VoicePool::default(),
            rr_counter: 0,
            lp_l: 0.0,
            lp_r: 0.0,
            lp_smooth: LogSmooth::new(20_000.0),
            tremolo: Tremolo::default(),
            trem_depth_smooth: LinearSmooth::new(0.0),
            chorus: Chorus::new(sr),
            chorus_mix_smooth: LinearSmooth::new(0.35),
            width_smooth: LinearSmooth::new(1.0),
            delay: StereoDelay::new(sr),
            delay_fb_smooth: LinearSmooth::new(0.35),
            delay_mix_smooth: LinearSmooth::new(0.15),
            smooth_init: false,
            was_active: false,
        }
    }

    pub fn is_active(&self) -> bool {
        self.was_active
    }

    fn reset(&mut self) {
        self.voices.reset();
        self.rr_counter = 0;
        self.lp_l = 0.0;
        self.lp_r = 0.0;
        self.tremolo.reset();
        self.chorus.reset();
        self.delay.reset();
        self.smooth_init = false;
    }

    /// Produce el bloque del sampler sumándolo a `out_l/out_r`.
    /// `events` es la cola neutral de la pista (ya transformada por Note FX).
    #[allow(clippy::too_many_arguments)]
    pub fn process_block(
        &mut self,
        map: Option<&SampleMap>,
        events: &[PluginEv],
        p: &SamplerAudio,
        tempo: f32,
        frames: usize,
        out_l: &mut [f32],
        out_r: &mut [f32],
    ) {
        let sr = self.sr;
        if frames == 0 {
            return;
        }
        if !p.active {
            if self.was_active {
                self.reset();
                self.was_active = false;
            }
            return;
        }
        if !self.was_active {
            // Primera activación: estado limpio y sin rampas iniciales.
            self.reset();
            self.was_active = true;
        }

        let env = EnvCoefs::new(p.attack_ms, p.release_ms, p.gain_db, sr);
        let shift = p.octave_shift as i16;
        let sens = p.vel_sens.clamp(0.0, 1.0);
        let layer_mode = p.layer_mode;
        let max_voices = p.max_voices as usize;
        let trem_rate = p.trem_rate_hz;
        let ch_rate = p.chorus_rate_hz;
        let ch_depth = p.chorus_depth;
        let pingpong = p.delay_pingpong;
        let tempo = tempo.max(20.0);
        let target_delay = match p.delay_sync {
            DelaySync::Free => p.delay_time_ms * 0.001 * sr,
            s => s.beats().unwrap_or(1.0) * 60.0 / tempo * sr,
        }
        .clamp(16.0, sr * 2.0);
        let tone_hz = p.delay_tone_hz.max(1.0);
        let tone_coeff = 1.0 - (-TAU * tone_hz / sr).exp();
        let tuning_ratio = 2.0f64.powf(p.tuning_cents as f64 / 1200.0);
        let start_frame = p.start_trim_ms.max(0.0) as f64 * 0.001 * sr as f64;

        // Objetivos de parámetros suavizados una vez por bloque.
        if !self.smooth_init {
            self.lp_smooth.reset_to(p.lowpass_hz);
            self.trem_depth_smooth.reset_to(p.trem_depth);
            self.chorus_mix_smooth.reset_to(p.chorus_mix);
            self.width_smooth.reset_to(p.stereo_width);
            self.delay_fb_smooth.reset_to(p.delay_feedback);
            self.delay_mix_smooth.reset_to(p.delay_mix);
            self.smooth_init = true;
        } else {
            self.lp_smooth.set_target(p.lowpass_hz);
            self.trem_depth_smooth.set_target(p.trem_depth);
            self.chorus_mix_smooth.set_target(p.chorus_mix);
            self.width_smooth.set_target(p.stereo_width);
            self.delay_fb_smooth.set_target(p.delay_feedback);
            self.delay_mix_smooth.set_target(p.delay_mix);
        }

        let mut ev_idx = 0usize;
        let ev_len = events.len();
        for i in 0..frames {
            while ev_idx < ev_len && events[ev_idx].frame as usize <= i {
                let ev = events[ev_idx];
                ev_idx += 1;
                self.handle_event(&ev, map, p, &env, shift, sens, layer_mode, max_voices, tuning_ratio, start_frame);
            }

            // ── Voces ──
            let (mut l, mut r) = self.voices.render_sample(&env);

            // ── Anchura estéreo (adaptación de librería) ──
            let width = self.width_smooth.next();
            if (width - 1.0).abs() > 1e-4 {
                let mid = (l + r) * 0.5;
                let side = (l - r) * 0.5 * width;
                l = mid + side;
                r = mid - side;
            }

            // ── Lowpass global ──
            let cutoff = self.lp_smooth.next();
            if cutoff < 19_500.0 {
                let coeff = 1.0 - (-TAU * cutoff / sr).exp();
                self.lp_l += coeff * (l - self.lp_l);
                self.lp_r += coeff * (r - self.lp_r);
                l = self.lp_l;
                r = self.lp_r;
            } else {
                self.lp_l = l;
                self.lp_r = r;
            }

            // ── Efectos: tremolo → chorus → delay ──
            let trem_depth = self.trem_depth_smooth.next();
            (l, r) = self.tremolo.process(l, r, trem_rate, trem_depth, sr);

            let ch_mix = self.chorus_mix_smooth.next();
            (l, r) = self.chorus.process(l, r, ch_rate, ch_depth, ch_mix, sr);

            let fb = self.delay_fb_smooth.next();
            let dl_mix = self.delay_mix_smooth.next();
            (l, r) = self
                .delay
                .process(l, r, target_delay, fb, tone_coeff, pingpong, dl_mix);

            out_l[i] += l;
            out_r[i] += r;
        }

        // Eventos que cayeron más allá del bloque (no debería pasar): procesarlos
        // al final evita perder note-offs si un Note FX adelanta frames.
        while ev_idx < ev_len {
            let ev = events[ev_idx];
            ev_idx += 1;
            self.handle_event(&ev, map, p, &env, shift, sens, layer_mode, max_voices, tuning_ratio, start_frame);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_event(
        &mut self,
        ev: &PluginEv,
        map: Option<&SampleMap>,
        p: &SamplerAudio,
        _env: &EnvCoefs,
        shift: i16,
        sens: f32,
        layer_mode: LayerMode,
        max_voices: usize,
        tuning_ratio: f64,
        start_frame: f64,
    ) {
        match ev.kind {
            EvKind::NoteOn => {
                let note = ev.a.min(127);
                let velocity = (ev.b.min(127) as f32) / 127.0;
                let query = (note as i16 - 12 * shift).clamp(0, 127) as u8;
                if let Some(map) = map {
                    if let Some(entry) =
                        map.pick(query, velocity, layer_mode, self.rr_counter)
                    {
                        let mut ratio =
                            2f64.powf((query as f64 - entry.base_note as f64) / 12.0);
                        ratio *= tuning_ratio;
                        let amp = (1.0 - sens) + sens * velocity;
                        self.voices.note_on(
                            note,
                            amp,
                            entry,
                            ratio,
                            max_voices,
                            start_frame,
                        );
                        self.rr_counter = self.rr_counter.wrapping_add(1);
                    }
                }
                let _ = p; // p disponible para futuras expresiones por nota
            }
            EvKind::NoteOff => {
                self.voices.note_off(ev.a.min(127));
            }
            EvKind::Midi3 => {
                let status = ev.a & 0xF0;
                let d1 = ev.b;
                let d2 = ev.c;
                if status == 0xB0 {
                    match d1 {
                        64 => self.voices.set_pedal(d2 >= 64), // sustain
                        120 | 123 => self.voices.all_notes_off(), // all sound/notes off
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    pub fn active_mask(&self) -> [u64; 2] {
        self.voices.active_mask()
    }

    pub fn active_count(&self) -> usize {
        self.voices.active_count()
    }
}

/// Aplica el sampler activo de cada pista sobre `audio` (llamado desde el
/// renderer). Publica las máscaras de notas activas en el hub.
/// Se mantiene fuera del renderer para poder probar el motor por separado.
pub fn publish_active_masks(hub: &SamplerHub, runtimes: &[NativeSamplerTrack; MAX_TRACKS]) {
    for t in 0..MAX_TRACKS {
        if runtimes[t].is_active() {
            hub.publish_active(t, runtimes[t].active_mask());
        } else {
            hub.publish_active(t, [0, 0]);
        }
    }
}

/// Sanea el estado que llega de un proyecto y devuelve la ruta de carpeta.
pub fn sanitize_state(state: &mut RhodesSamplerState) {
    state.sanitize();
}

/// Comprueba si la pista `t` del snapshot tiene el sampler activo.
pub fn sampler_active(audio: &SessionAudio, t: usize) -> bool {
    audio
        .tracks
        .get(t)
        .map(|tr| tr.sampler.active)
        .unwrap_or(false)
}

/// Ruta centinela reexportada para comodidad de UI/engine.
pub fn native_path() -> &'static str {
    NATIVE_SAMPLER_PATH
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> PathBuf {
        PathBuf::from(s)
    }

    #[test]
    fn parse_names() {
        let cases = [
            ("Rhodes_C3.wav", 48),
            ("Rhodes_A#4.wav", 70),
            ("piano-Bb3.wav", 58),
            ("E2_Rhodes.wav", 40),
            ("RhodesA4.flac", 69),
            ("041-F2.wav", 41),
            ("60.wav", 60),
            ("Rhodes_060_C3.wav", 60),
            ("Rhodes_C3_100.wav", 48),
            ("Rhodes_C3_v4.wav", 48),
            ("Rhodes_C3_060.wav", 48),
            ("take2_C3.wav", 48),
            ("Rhodes_Do3_2.wav", 48),
            ("Rhodes_Mib3.wav", 51),
            ("Rhodes_Fs3_1.wav", 54),
            ("Rhodes_C-1.wav", 0),
        ];
        for (name, want) in cases {
            assert_eq!(parse_note_from_filename(&p(name)), Some(want), "{name}");
        }
        assert_eq!(parse_note_from_filename(&p("kick.wav")), None);
    }

    fn write_wav(path: &Path, sr: u32, amp: f32, freq: f32) {
        let n = sr as usize; // 1 s
        let mut data = Vec::new();
        for i in 0..n {
            let t = i as f32 / sr as f32;
            let v = (amp * (2.0 * std::f32::consts::PI * freq * t).sin() * 32767.0) as i16;
            data.extend_from_slice(&v.to_le_bytes());
        }
        let mut f = Vec::new();
        f.extend_from_slice(b"RIFF");
        f.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        f.extend_from_slice(b"WAVEfmt ");
        f.extend_from_slice(&16u32.to_le_bytes());
        f.extend_from_slice(&1u16.to_le_bytes());
        f.extend_from_slice(&1u16.to_le_bytes());
        f.extend_from_slice(&sr.to_le_bytes());
        f.extend_from_slice(&(sr * 2).to_le_bytes());
        f.extend_from_slice(&2u16.to_le_bytes());
        f.extend_from_slice(&16u16.to_le_bytes());
        f.extend_from_slice(b"data");
        f.extend_from_slice(&(data.len() as u32).to_le_bytes());
        f.extend_from_slice(&data);
        fs::write(path, f).unwrap();
    }

    #[test]
    fn scan_orders_layers_by_loudness() {
        let dir = std::env::temp_dir().join(format!("lanzadera_sampler_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        write_wav(&dir.join("Rhodes_C3_1.wav"), 44_100, 0.9, 261.6);
        write_wav(&dir.join("Rhodes_C3_2.wav"), 44_100, 0.6, 261.6);
        write_wav(&dir.join("Rhodes_C3_3.wav"), 44_100, 0.3, 261.6);
        write_wav(&dir.join("Rhodes_C3_4.wav"), 44_100, 0.1, 261.6);
        write_wav(&dir.join("Rhodes_E3_1.wav"), 44_100, 0.5, 329.6);
        write_wav(&dir.join("._Rhodes_G3.wav"), 44_100, 0.5, 392.0);

        let progress = LoadProgress::default();
        let map = scan_folder(&dir, 48_000, &progress);
        let st = map.stats().unwrap();
        assert_eq!(st.notes, 2);
        assert_eq!(st.samples, 5);
        assert_eq!((st.lo, st.hi), (48, 52));
        assert_eq!(st.max_layers, 4);

        let soft = map.pick(48, 0.0, LayerMode::Velocity, 0).unwrap();
        let hard = map.pick(48, 1.0, LayerMode::Velocity, 0).unwrap();
        assert!(soft.rms < hard.rms);
        assert!(soft.path.ends_with("Rhodes_C3_4.wav"));
        assert!(hard.path.ends_with("Rhodes_C3_1.wav"));
        assert!((hard.frames.len() as i64 - 48_000).abs() < 8);
        assert_eq!(map.nearest_note(50), Some(48));
        assert_eq!(map.nearest_note(51), Some(52));
        let _ = fs::remove_dir_all(&dir);
    }

    fn entry(len: usize) -> SampleEntry {
        let frames: Vec<f32> = (0..len * 2)
            .map(|i| ((i / 2) as f32 * 0.05).sin() * 0.5)
            .collect();
        SampleEntry {
            path: PathBuf::new(),
            base_note: 60,
            frames: Arc::new(frames),
            channels: 2,
            rms: 0.3,
        }
    }

    #[test]
    fn voice_plays_and_releases() {
        let sr = 48_000.0;
        let c = EnvCoefs::new(1.0, 100.0, 0.0, sr);
        let mut pool = VoicePool::default();
        pool.note_on(60, 1.0, &entry(48_000), 1.0, 8, 0.0);
        let mut peak = 0.0f32;
        for _ in 0..4800 {
            let (l, r) = pool.render_sample(&c);
            assert!(l.is_finite() && r.is_finite());
            peak = peak.max(l.abs());
        }
        assert!(peak > 0.1);
        pool.note_off(60);
        for _ in 0..48_000 {
            pool.render_sample(&c);
        }
        assert_eq!(pool.active_count(), 0);
    }

    #[test]
    fn sustain_pedal_holds_notes() {
        let sr = 48_000.0;
        let c = EnvCoefs::new(1.0, 50.0, 0.0, sr);
        let mut pool = VoicePool::default();
        pool.set_pedal(true);
        pool.note_on(60, 1.0, &entry(480_000), 1.0, 8, 0.0);
        pool.note_off(60);
        for _ in 0..24_000 {
            pool.render_sample(&c);
        }
        assert_eq!(pool.active_count(), 1, "el pedal debe mantener la nota");
        pool.set_pedal(false);
        for _ in 0..24_000 {
            pool.render_sample(&c);
        }
        assert_eq!(pool.active_count(), 0);
    }

    #[test]
    fn voice_stealing_respects_limit() {
        let mut pool = VoicePool::default();
        for n in 0..10u8 {
            pool.note_on(40 + n, 1.0, &entry(48_000), 1.0, 4, 0.0);
        }
        assert_eq!(pool.active_count(), 4);
    }

    #[test]
    fn delay_echo_on_time_and_pingpong() {
        let sr = 48_000.0;
        let mut d = StereoDelay::new(sr);
        d.cur_delay = 4800.0;
        let mut out_l = Vec::new();
        for i in 0..6000 {
            let x = if i == 0 { 1.0 } else { 0.0 };
            let (l, _) = d.process(x, x, 4800.0, 0.0, 1.0, false, 1.0);
            out_l.push(l);
        }
        assert!((out_l[4800] - 1.0).abs() < 1e-3, "echo = {}", out_l[4800]);
        assert!(out_l[3000].abs() < 1e-6);

        let mut d = StereoDelay::new(sr);
        d.cur_delay = 1000.0;
        let (mut l1, mut r1, mut l2, mut r2) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        for i in 0..2100 {
            let x = if i == 0 { 1.0 } else { 0.0 };
            let (l, r) = d.process(x, x, 1000.0, 0.8, 1.0, true, 1.0);
            if i == 1000 {
                l1 = l;
                r1 = r;
            }
            if i == 2000 {
                l2 = l;
                r2 = r;
            }
        }
        assert!(l1 > 0.4 && r1.abs() < 1e-3, "1st echo L only: {l1} {r1}");
        assert!(r2 > 0.2 && l2.abs() < 1e-3, "2nd echo R only: {l2} {r2}");
    }

    #[test]
    fn chorus_is_finite_and_bounded() {
        let sr = 44_100.0;
        let mut c = Chorus::new(sr);
        let mut peak = 0.0f32;
        for i in 0..44_100 {
            let x = (i as f32 * 0.05).sin();
            let (l, r) = c.process(x, x, 0.8, 1.0, 0.5, sr);
            assert!(l.is_finite() && r.is_finite());
            peak = peak.max(l.abs()).max(r.abs());
        }
        assert!(peak <= 1.05);
    }

    #[test]
    fn hub_loads_bounded_map() {
        let dir = std::env::temp_dir().join(format!("lanzadera_hub_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        write_wav(&dir.join("Rhodes_C3.wav"), 48_000, 0.5, 261.6);
        let hub = SamplerHub::new();
        hub.set_sample_rate(48_000, &SessionState::default());
        let mut st = SessionState::default();
        st.tracks[0].plugin_path = Some(NATIVE_SAMPLER_PATH.into());
        st.tracks[0].sampler.folder = dir.to_string_lossy().into_owned();
        hub.sync_tracks(&st);
        let mut loaded = false;
        for _ in 0..200 {
            if let Some(stats) = hub.stats(0) {
                if stats.notes == 1 {
                    loaded = true;
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(loaded, "el loader debe publicar el mapa");
        assert!(hub.sample_rate() == 48_000);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn runtime_plays_note_event() {
        let mut rt = NativeSamplerTrack::new(48_000);
        let p = SamplerAudio::from_state(&RhodesSamplerState::default(), true);
        let map = SampleMap {
            notes: {
                let mut m = BTreeMap::new();
                m.insert(60, vec![entry(48_000)]);
                m
            },
            source: None,
        };
        let mut evs = crate::plugin_events::PluginEvents::new();
        evs.note_on(0, 60, 100, 0);
        let mut l = [0.0f32; 256];
        let mut r = [0.0f32; 256];
        rt.process_block(Some(&map), evs.as_slice(), &p, 120.0, 256, &mut l, &mut r);
        assert!(l.iter().any(|v| v.abs() > 0.01));
        assert_eq!(rt.active_mask()[0], 1u64 << 60);
    }
}
