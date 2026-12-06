// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! Hosting de plugins VST3 (Fase 7) usando vst3-host 0.11 (MIT).
//!
//! # Atribución
//!   - vst3-host: https://github.com/HelgeSverre/rust-vst3-host (MIT)
//!   - VST3 SDK: Steinberg (MIT desde 2025)
//!
//! # API verificada en source de vst3-host 0.11.1
//!   - simple::load_plugin(path) -> Result<Plugin> (no requiere guardar Vst3Host)
//!   - plugin.get_parameters() -> Result<Vec<Parameter>>
//!   - plugin.start_processing() -> Result<()>
//!   - plugin.process_bus_audio(&mut BusAudioBuffers) -> Result<()>
//!   - plugin.send_midi_event_at(MidiEvent, sample_offset) -> Result<()>
//!   - plugin.set_parameter_at(id, value, sample_offset) -> Result<()>

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use vst3_host::{
    audio::BusAudioBuffers,
    midi::{MidiChannel, MidiEvent, NoteExpressionType as Vst3NoteExprType, NoteId},
    plugin::Plugin,
    simple, PluginWindow,
};

use crate::plugin_events::{EvKind, NoteExprKind, PluginEv, MAX_PLUGIN_EVENTS};

/// (ruta, nombre) de un plugin VST3 encontrado por `scan`.
pub type Vst3Ref = (String, String);

/// Información de un parámetro VST3 expuesto por el plugin.
#[derive(Clone, Debug)]
pub struct Vst3ParamInfo {
    pub id: u32,
    pub name: String,
    pub value: f32, // normalizado 0-1
    pub min: f64,
    pub max: f64,
}

/// Slot de plugin VST3 para una pista.
///
/// `plugin` va en `Arc<Mutex<..>>` porque la GUI nativa (`PluginWindow`, hilo
/// principal) y el procesado de audio (callback RT) tocan el MISMO objeto
/// `Plugin`, igual que hace `simple::play` de vst3-host. El hilo de audio
/// NUNCA bloquea: usa `try_lock` con un spin acotado (`lock_for_audio`).
pub struct Vst3Slot {
    pub plugin: Arc<Mutex<Plugin>>,
    pub buffers: BusAudioBuffers, // reutilizar en cada frame
    pub params: Vec<Vst3ParamInfo>,
    pub is_instrument: bool, // true si category == "Instrument"
    pub name: String,
    pub has_editor: bool,
    pub latency_samples: u32,
    /// Eventos que no se pudieron entregar porque la GUI tenia el lock en
    /// ese bloque (evita notas colgadas por un NoteOff perdido). Capacidad
    /// fija reservada en `load`: sin alloc en RT.
    pending: Vec<PluginEv>,
    /// Mapa nota MIDI -> NoteId VST3 para asociar NoteExpr al note-on real.
    /// Necesario porque VST3 note expressions van dirigidas por NoteId, no por pitch.
    note_ids: [Option<NoteId>; 128],
    /// Tipos de note expression que el plugin anuncia. Si no anuncia ninguno,
    /// se asume soporte permisivo (fallback) para no perder expresiones.
    note_expr_supported: [bool; 5],
    pub dead: bool,
}

/// Carpetas estándar de VST3 (para mostrarlas en Preferencias).
pub fn standard_dirs() -> Vec<PathBuf> {
    vst3_dirs()
}

/// Carpetas donde se buscan plugins VST3: las estándar (si no se desactivan) más las del usuario.
pub fn scan_dirs() -> Vec<PathBuf> {
    let c = lanzadera_core::config::get();
    let mut v = if c.use_default_plugin_paths {
        vst3_dirs()
    } else {
        Vec::new()
    };
    for p in &c.vst3_paths {
        let pb = PathBuf::from(p);
        if !v.contains(&pb) {
            v.push(pb);
        }
    }
    v
}

/// Directorios estándar de VST3 en Linux (mas `$VST3_PATH`, separado por ':').
fn vst3_dirs() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(home) = std::env::var_os("HOME") {
        v.push(PathBuf::from(home).join(".vst3"));
    }
    v.push("/usr/lib/vst3".into());
    v.push("/usr/lib64/vst3".into());
    v.push("/usr/local/lib/vst3".into());
    if let Some(extra) = std::env::var_os("VST3_PATH") {
        for p in std::env::split_paths(&extra) {
            v.push(p);
        }
    }
    v
}

/// En Linux un `.vst3` es un BUNDLE (directorio `Foo.vst3/Contents/x86_64-linux/Foo.so`),
/// no un archivo. El escaneo anterior comprobaba `is_dir()` ANTES que la
/// extension y entraba dentro del bundle sin listarlo nunca. Ahora la
/// extension manda y no se desciende dentro de un `.vst3`.
pub fn walk_public(
    dir: &Path,
    out: &mut Vec<PathBuf>,
    depth: usize,
    seen: &mut std::collections::HashSet<PathBuf>,
) {
    walk(dir, out, depth, seen)
}

fn walk(
    dir: &Path,
    out: &mut Vec<PathBuf>,
    depth: usize,
    seen: &mut std::collections::HashSet<PathBuf>,
) {
    if depth > 6 {
        return;
    }
    // canonicalize: evita bucles por symlinks a un ancestro.
    let Ok(real) = dir.canonicalize() else { return };
    if !seen.insert(real) {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.extension().and_then(|x| x.to_str()) == Some("vst3") {
            out.push(p);
        } else if p.is_dir() {
            walk(&p, out, depth + 1, seen);
        }
    }
}

/// Escanea los directorios estándar y devuelve (ruta_del_bundle, nombre).
pub fn scan() -> Vec<Vst3Ref> {
    let mut paths = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for d in scan_dirs() {
        if d.exists() {
            walk(&d, &mut paths, 0, &mut seen);
        }
    }
    paths.sort();
    paths.dedup();
    let mut out: Vec<Vst3Ref> = paths
        .into_iter()
        .filter_map(|p| {
            let name = p.file_stem()?.to_str()?.to_string();
            Some((p.to_string_lossy().into_owned(), name))
        })
        .collect();
    out.sort_by(|a, b| a.1.to_lowercase().cmp(&b.1.to_lowercase()));
    out
}

/// Como `scan`, con el rol de cada plugin leído de `moduleinfo.json` (sub-categorías
/// "Instrument" / "Fx"). Sin ese archivo no se instancia nada: queda Unknown.
pub fn scan_kinds() -> Vec<(Vst3Ref, lanzadera_core::PluginKind)> {
    scan()
        .into_iter()
        .map(|r| {
            let k = kind_of(&r.0);
            (r, k)
        })
        .collect()
}

pub fn kind_of(path: &str) -> lanzadera_core::PluginKind {
    use lanzadera_core::PluginKind;
    let bundle = resolve_bundle(path);
    let Ok(Some(info)) = vst3_host::discovery::read_module_info(&bundle) else {
        return PluginKind::Unknown;
    };
    let (mut inst, mut fx) = (false, false);
    for c in &info.classes {
        if !c.category.contains("Audio Module Class") {
            continue;
        }
        for sc in &c.sub_categories {
            for part in sc.split('|') {
                match part.trim().to_lowercase().as_str() {
                    "instrument" => inst = true,
                    "fx" => fx = true,
                    _ => {}
                }
            }
        }
    }
    if inst {
        PluginKind::Instrument
    } else if fx {
        PluginKind::Fx
    } else {
        PluginKind::Unknown
    }
}

/// Acepta la ruta del bundle, o un archivo de dentro (`.../Foo.so`), o lo que
/// el usuario haya escrito a mano, y devuelve el `.vst3` que hay que cargar.
pub fn resolve_bundle(path: &str) -> PathBuf {
    let p = Path::new(path.trim());
    for a in p.ancestors() {
        if a.extension().and_then(|x| x.to_str()) == Some("vst3") {
            return a.to_path_buf();
        }
    }
    p.to_path_buf()
}

/// Formatea un error con toda su cadena de causas (yabridge/wine anidan errores).
fn err_chain(e: &dyn std::error::Error) -> String {
    let mut s = e.to_string();
    let mut src = e.source();
    while let Some(c) = src {
        s.push_str(" <- ");
        s.push_str(&c.to_string());
        src = c.source();
    }
    s
}

/// Detecta si un bundle VST3 es un proxy yabridge leyendo
/// `<bundle>/Contents/x86_64-linux/libyabridge*.so` (más fiable que el nombre).
fn is_yabridge_bundle(bundle: &Path) -> bool {
    let so_dir = bundle.join("Contents/x86_64-linux");
    let Ok(rd) = std::fs::read_dir(&so_dir) else {
        return false;
    };
    rd.flatten().any(|e| {
        let n = e.file_name().to_string_lossy().into_owned();
        n.starts_with("libyabridge") && n.ends_with(".so")
    })
}

/// Carga y activa un plugin VST3. Hilo principal (los plugins VST3 exigen que
/// la creacion/teardown ocurran fuera del hilo de audio).
pub fn load(path: &str, sample_rate: u32, max_frames: u32) -> Result<Vst3Slot, String> {
    let bundle = resolve_bundle(path);
    if !bundle.exists() {
        return Err(format!("no existe: {}", bundle.display()));
    }
    let is_yabridge = is_yabridge_bundle(&bundle) || bundle.to_string_lossy().contains("yabridge");
    if is_yabridge {
        let wine_ok = std::process::Command::new("wine")
            .arg("--version")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|st| st.success())
            .unwrap_or(false);
        if !wine_ok {
            return Err(format!(
                "plugin yabridge '{}': wine no encontrado en PATH. \
                 Instala wine y ejecuta `yabridgectl sync`.",
                bundle.file_stem().unwrap_or_default().to_string_lossy()
            ));
        }
        println!(
            "[vst3] yabridge detectado: {} — aislamiento automático",
            bundle.display()
        );
    }
    // Modo seguro opcional (como LYNX/Bitwig): hosting en proceso separado.
    // Si el plugin o el proxy de yabridge hace SIGSEGV, muere el helper y
    // Lanzadera sobrevive. Activar con: LANZADERA_VST3_ISOLATE=1
    // Aislamiento SELECTIVO (estrategia LYNX: aislar solo lo problemático).
    //   LANZADERA_VST3_ISOLATE=1|all  -> todo aislado
    //   LANZADERA_VST3_ISOLATE=0|none -> nada aislado
    //   sin variable (auto)           -> solo rutas yabridge (wine)
    // Los VST3 nativos van in-process: su editor X11 funciona ahí. El helper
    // todavía NO implementa CreateGui/CloseGui en Linux (solo macOS).
    // Default: TODO in-process (GUI X11 disponible y sin retardo IPC, como en
    // tus otros DAWs). El teardown cuelgue-privado vive en AudioHandle::drop
    // (hilo aparte), así que in-process ya no congela la app al cambiar plugin.
    // Válvula de escape: LANZADERA_VST3_ISOLATE=1 aísla todo (si un wine es
    // inestable y prefieres perder su ventana a riesgo de crash).
    let mode = std::env::var("LANZADERA_VST3_ISOLATE").unwrap_or_default();
    let isolate = matches!(mode.as_str(), "1" | "all" | "yes");
    let mut plugin = if isolate {
        println!("[vst3] {} -> proceso aislado", bundle.display());
        let mut host = vst3_host::Vst3Host::builder()
            .sample_rate(sample_rate as f64)
            .block_size(max_frames as usize)
            .input_channels(2)
            .output_channels(2)
            .with_process_isolation(true)
            .build()
            .map_err(|e| format!("host builder: {}", err_chain(&e)))?;
        host.load_plugin(&bundle).map_err(|e| {
            format!(
                "load_plugin aislado({}): {}",
                bundle.display(),
                err_chain(&e)
            )
        })?
    } else {
        simple::load_plugin_with_settings(&bundle, sample_rate as f64, max_frames as usize)
            .map_err(|e| format!("load_plugin({}): {}", bundle.display(), err_chain(&e)))?
    };

    let info = plugin.info();
    let is_instrument = info.category.to_lowercase().contains("instrument");
    let name = info.name.clone();

    // Crear buffers de audio reutilizables.
    let buffers = plugin
        .create_bus_audio_buffers(max_frames as usize)
        .map_err(|e| format!("create_bus_audio_buffers: {}", err_chain(&e)))?;

    let params = describe_params(&plugin);
    let has_editor = plugin.has_editor();
    let note_expr_supported = probe_note_expr_support(&plugin);

    let latency_samples = plugin.latency_samples();
    plugin
        .start_processing()
        .map_err(|e| format!("start_processing: {}", err_chain(&e)))?;

    Ok(Vst3Slot {
        plugin: Arc::new(Mutex::new(plugin)),
        buffers,
        params,
        is_instrument,
        name,
        has_editor,
        latency_samples,
        pending: Vec::with_capacity(MAX_PLUGIN_EVENTS * 2),
        note_ids: [None; 128],
        note_expr_supported,
        dead: false,
    })
}

/// Enumera los parámetros expuestos por el plugin.
pub fn describe_params(plugin: &Plugin) -> Vec<Vst3ParamInfo> {
    let mut out = Vec::new();
    if let Ok(params) = plugin.get_parameters() {
        for param in params {
            out.push(Vst3ParamInfo {
                id: param.id,
                name: param.name.clone(),
                value: param.value as f32,
                min: param.min,
                max: param.max,
            });
        }
    }
    out
}

/// Convierte u8 channel (0-15) a MidiChannel enum.
pub fn to_midi_channel(ch: u8) -> MidiChannel {
    match ch {
        0 => MidiChannel::Ch1,
        1 => MidiChannel::Ch2,
        2 => MidiChannel::Ch3,
        3 => MidiChannel::Ch4,
        4 => MidiChannel::Ch5,
        5 => MidiChannel::Ch6,
        6 => MidiChannel::Ch7,
        7 => MidiChannel::Ch8,
        8 => MidiChannel::Ch9,
        9 => MidiChannel::Ch10,
        10 => MidiChannel::Ch11,
        11 => MidiChannel::Ch12,
        12 => MidiChannel::Ch13,
        13 => MidiChannel::Ch14,
        14 => MidiChannel::Ch15,
        _ => MidiChannel::Ch16,
    }
}

/// Lock para el hilo de audio: NUNCA bloquea. Reintenta unos microsegundos
/// (la GUI solo retiene el lock durante `service_run_loop`) y si no lo logra
/// devuelve None; el llamador conserva los eventos para el bloque siguiente.
#[inline]
fn lock_for_audio(m: &Mutex<Plugin>) -> Option<std::sync::MutexGuard<'_, Plugin>> {
    use std::sync::TryLockError;
    let t0 = std::time::Instant::now();
    loop {
        match m.try_lock() {
            Ok(g) => return Some(g),
            Err(TryLockError::Poisoned(p)) => return Some(p.into_inner()),
            Err(TryLockError::WouldBlock) => {
                if t0.elapsed().as_micros() > 300 {
                    return None;
                }
                std::hint::spin_loop();
            }
        }
    }
}

fn note_expr_idx(kind: NoteExprKind) -> usize {
    match kind {
        NoteExprKind::Volume => 0,
        NoteExprKind::Pan => 1,
        NoteExprKind::Tuning => 2,
        NoteExprKind::Brightness => 3,
        NoteExprKind::Pressure => 4,
    }
}

fn vst3_note_expr(kind: NoteExprKind, value: f64) -> Option<(Vst3NoteExprType, f64)> {
    let (ty, norm) = match kind {
        NoteExprKind::Volume => (Vst3NoteExprType::Volume, value.clamp(0.0, 1.0)),
        NoteExprKind::Pan => (Vst3NoteExprType::Pan, (value * 0.5 + 0.5).clamp(0.0, 1.0)),
        // VST3 tuning is normalized 0..1 bipolar; map +/- 2400 cents to full range.
        NoteExprKind::Tuning => (
            Vst3NoteExprType::Tuning,
            (value / 2400.0 * 0.5 + 0.5).clamp(0.0, 1.0),
        ),
        NoteExprKind::Brightness => (Vst3NoteExprType::Brightness, value.clamp(0.0, 1.0)),
        // No direct VST3 Pressure note-expression type; map to Expression.
        NoteExprKind::Pressure => (Vst3NoteExprType::Expression, value.clamp(0.0, 1.0)),
    };
    Some((ty, norm))
}

fn probe_note_expr_support(plugin: &Plugin) -> [bool; 5] {
    let Ok(list) = plugin.note_expressions() else {
        return [true; 5];
    };
    if list.is_empty() {
        return [true; 5];
    }
    let mut supported = [false; 5];
    for e in list {
        match e.kind {
            Vst3NoteExprType::Volume => supported[0] = true,
            Vst3NoteExprType::Pan => supported[1] = true,
            Vst3NoteExprType::Tuning => supported[2] = true,
            Vst3NoteExprType::Brightness => supported[3] = true,
            Vst3NoteExprType::Expression => supported[4] = true,
            _ => {}
        }
    }
    if supported.iter().any(|&s| s) {
        supported
    } else {
        [true; 5]
    }
}

/// Traduce un evento de la cola neutral y lo entrega al plugin.
fn deliver(
    plugin: &mut Plugin,
    note_ids: &mut [Option<NoteId>; 128],
    note_expr_supported: &[bool; 5],
    ev: &PluginEv,
) {
    let frame = ev.frame as i32;
    match ev.kind {
        EvKind::NoteOn => {
            let ch = to_midi_channel(ev.c);
            let note = ev.a as usize;
            // Use note_on_at to obtain a NoteId for per-note expressions (VST3/MPE-style).
            match plugin.note_on_at(ch, ev.a, ev.b, frame) {
                Ok(id) => {
                    if note < 128 {
                        note_ids[note] = Some(id);
                    }
                }
                Err(_) => {
                    let _ = plugin.send_midi_event_at(
                        MidiEvent::NoteOn {
                            channel: ch,
                            note: ev.a,
                            velocity: ev.b,
                        },
                        frame,
                    );
                }
            }
        }
        EvKind::NoteOff => {
            let note = ev.a as usize;
            if note < 128 {
                if let Some(id) = note_ids[note].take() {
                    let _ = plugin.note_off_at(id, frame);
                    return;
                }
            }
            let _ = plugin.send_midi_event_at(
                MidiEvent::NoteOff {
                    channel: to_midi_channel(ev.c),
                    note: ev.a,
                    velocity: 0,
                },
                frame,
            );
        }
        EvKind::Midi3 => {
            // Midi3: a = status, b = data1, c = data2. (El codigo anterior
            // usaba `c` como canal, que aqui es data2.)
            let ch = to_midi_channel(ev.a & 0x0F);
            let e = match ev.a & 0xF0 {
                0xB0 => Some(MidiEvent::ControlChange {
                    channel: ch,
                    controller: ev.b,
                    value: ev.c,
                }),
                0xE0 => Some(MidiEvent::PitchBend {
                    channel: ch,
                    value: ((ev.c as u16 & 0x7F) << 7) | (ev.b as u16 & 0x7F),
                }),
                _ => None,
            };
            if let Some(e) = e {
                let _ = plugin.send_midi_event_at(e, frame);
            }
        }
        EvKind::Param => {
            let _ = plugin.set_parameter_at(ev.id, ev.plain.clamp(0.0, 1.0), frame);
        }
        EvKind::NoteExpr => {
            let note = ev.a as usize;
            let Some(id) = (note < 128).then(|| note_ids[note]).flatten() else {
                return;
            };
            let kind = match ev.c {
                0 => NoteExprKind::Volume,
                1 => NoteExprKind::Pan,
                2 => NoteExprKind::Tuning,
                3 => NoteExprKind::Brightness,
                4 => NoteExprKind::Pressure,
                _ => return,
            };
            if !note_expr_supported[note_expr_idx(kind)] {
                return;
            }
            if let Some((ty, norm)) = vst3_note_expr(kind, ev.plain) {
                let _ = plugin.send_note_expression_at(id, ty, norm, frame);
            }
        }
    }
}

/// Setea un parámetro normalizado (0..1) desde el hilo de audio con try_lock.
pub fn set_param_normalized(slot: &mut Vst3Slot, param_id: u32, norm: f32) -> bool {
    let Some(mut plugin) = lock_for_audio(&slot.plugin) else {
        return false;
    };
    plugin
        .set_parameter_at(param_id, norm.clamp(0.0, 1.0) as f64, 0)
        .is_ok()
}

/// Procesa UN bloque: entrega eventos + `process_bus_audio`. RT-safe (sin
/// alloc, sin bloqueo). Devuelve true si el plugin proceso y `slot.buffers`
/// tiene la salida; false si la GUI tenia el lock (el bloque se omite y los
/// eventos se aplazan).
pub fn process(
    slot: &mut Vst3Slot,
    events: &[PluginEv],
    frames: usize,
    in_l: &[f32],
    in_r: &[f32],
) -> bool {
    process_with_sidechain(slot, events, frames, in_l, in_r, &[], &[])
}

pub fn process_with_sidechain(
    slot: &mut Vst3Slot,
    events: &[PluginEv],
    frames: usize,
    in_l: &[f32],
    in_r: &[f32],
    sc_l: &[f32],
    sc_r: &[f32],
) -> bool {
    if slot.dead {
        return false;
    }
    let Some(mut plugin) = lock_for_audio(&slot.plugin) else {
        for e in events {
            if slot.pending.len() < slot.pending.capacity() {
                let mut e = *e;
                e.frame = 0;
                slot.pending.push(e);
            }
        }
        return false;
    };
    // El tamaño real lo fija el callback. Se acota por la CAPACIDAD reservada
    // (no por block_size, que cambia cada bloque) para no reasignar en RT.
    let cap = slot
        .buffers
        .outputs
        .iter()
        .chain(slot.buffers.inputs.iter())
        .flat_map(|b| b.channels.iter())
        .map(|c| c.capacity())
        .min()
        .unwrap_or(frames);
    let n = frames.min(cap).max(1);
    for bus in slot
        .buffers
        .inputs
        .iter_mut()
        .chain(slot.buffers.outputs.iter_mut())
    {
        for ch in bus.channels.iter_mut() {
            if ch.len() != n {
                ch.resize(n, 0.0);
            }
        }
    }
    slot.buffers.clear();
    // CRÍTICO: el plugin toma numSamples de block_size. Si se queda en MAX_BLOCK
    // (4096) y el callback entrega p.ej. 256, procesa 4096 sobre buffers de 256:
    // sonido saturado/comprimido "como con poco buffer" y posible corrupción.
    slot.buffers.block_size = n;

    // Alimentar buses de entrada activos (efectos). Bus 0 = main, bus 1 = sidechain (si hay).
    if !in_l.is_empty() || !in_r.is_empty() || !sc_l.is_empty() {
        for (bi, bus) in slot.buffers.inputs.iter_mut().enumerate() {
            if !bus.active {
                continue;
            }
            let use_sc = bi == 1 && (!sc_l.is_empty() || !sc_r.is_empty());
            for (ci, ch) in bus.channels.iter_mut().enumerate() {
                let src = if use_sc {
                    if ci == 1 && !sc_r.is_empty() {
                        sc_r
                    } else {
                        sc_l
                    }
                } else if bi == 0 {
                    if ci == 1 && !in_r.is_empty() {
                        in_r
                    } else {
                        in_l
                    }
                } else {
                    // otros buses auxiliares: silencio por defecto
                    &[]
                };
                if src.is_empty() {
                    for s in ch.iter_mut() {
                        *s = 0.0;
                    }
                } else {
                    let m = ch.len().min(src.len());
                    ch[..m].copy_from_slice(&src[..m]);
                    for s in ch[m..].iter_mut() {
                        *s = 0.0;
                    }
                }
            }
        }
    }

    for e in slot.pending.iter() {
        deliver(
            &mut plugin,
            &mut slot.note_ids,
            &slot.note_expr_supported,
            e,
        );
    }
    slot.pending.clear();
    for e in events {
        deliver(
            &mut plugin,
            &mut slot.note_ids,
            &slot.note_expr_supported,
            e,
        );
    }
    match plugin.process_bus_audio(&mut slot.buffers) {
        Ok(()) => true,
        Err(e) => {
            eprintln!("[vst3] plugin muerto/desconectado ({}): {}", slot.name, e);
            slot.dead = true;
            false
        }
    }
}

// ───────────────────────── GUI nativa VST3 ─────────────────────────

/// Ventanas del editor VST3 abiertas, una por pista. Hilo principal.
///
/// Usa `vst3_host::PluginWindow` (MIT): crea una ventana X11 y embebe la vista
/// del plugin (`X11EmbedWindowID`). Las GUI VSTGUI de Linux solo se dibujan si
/// el host llama a `service_run_loop` cada frame: `poll` lo hace.
#[derive(Default)]
pub struct Vst3Gui {
    wins: Vec<(usize, PluginWindow)>,
}

impl Vst3Gui {
    pub fn is_open(&self, track: usize) -> bool {
        self.wins.iter().any(|(t, _)| *t == track)
    }

    /// Abre o cierra el editor de la pista. Devuelve el nuevo estado `abierta`.
    pub fn toggle(&mut self, track: usize, plugin: &Arc<Mutex<Plugin>>) -> Result<bool, String> {
        if self.is_open(track) {
            self.close(track);
            return Ok(false);
        }
        let mut w = PluginWindow::new(plugin.clone());
        w.open().map_err(|e| format!("abrir editor VST3: {}", e))?;
        self.wins.push((track, w));
        Ok(true)
    }

    pub fn close(&mut self, track: usize) {
        // Drop de PluginWindow = close(): suelta la vista del plugin y luego
        // destruye la ventana padre, en ese orden.
        self.wins.retain(|(t, _)| *t != track);
    }

    pub fn close_all(&mut self) {
        self.wins.clear();
    }

    /// Cada frame: da cuerda al run loop del plugin, aplica resizes y detecta
    /// cierre por la X. Devuelve las pistas cuyo editor se cerro.
    pub fn poll(&mut self, plugins: &[(usize, Arc<Mutex<Plugin>>)]) -> Vec<usize> {
        let mut closed = Vec::new();
        for (t, w) in self.wins.iter() {
            if w.closed_by_user() {
                closed.push(*t);
                continue;
            }
            let _ = w.service_platform_events();
            if let Some((_, p)) = plugins.iter().find(|(i, _)| i == t) {
                // try_lock: si el audio esta procesando, se salta este frame.
                if let Ok(mut g) = p.try_lock() {
                    g.service_run_loop();
                }
            }
        }
        for t in &closed {
            self.close(*t);
        }
        closed
    }
}
