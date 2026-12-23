// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! Loader thread — decodifica WAV/FLAC/OGG con symphonia, remuestea al rate
//! del stream y pre-calcula picos para la waveform. Publica en SampleStore
//! (ArcSwapOption). Nunca corre en el hilo de audio.
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

use crate::shared::{LoadStatus, SampleData, SessionShared};

pub fn spawn(shared: Arc<SessionShared>, target_rate: u32) -> std::thread::JoinHandle<()> {
    std::thread::Builder::new()
        .name("lanzadera-loader".into())
        .spawn(move || {
            loop {
                if shared.loader_stop.load(Ordering::Relaxed) {
                    break;
                }
                drain_rec_slot(&shared);

                let req = { shared.load_queue.lock().unwrap().pop_front() };
                let Some(req) = req else {
                    std::thread::sleep(Duration::from_millis(10));
                    continue;
                };
                // Arranger audio source -> ArrangeSampleStore.
                if req.track == usize::MAX {
                    match decode_file(&req.path, target_rate) {
                        Ok(sd) => {
                            let sid = req.scene as u64;
                            let sr = sd.sample_rate;
                            let ch = sd.channels.max(1);
                            let frames = (sd.data.len() / ch.max(1) as usize) as u64;
                            let sd = Arc::new(sd);
                            // Versiones de arrange: la activa pudo cambiar mientras
                            // decodificábamos y los `source_id` se repiten entre
                            // versiones. Solo se publica si la fuente sigue siendo
                            // el mismo archivo; el chequeo y el `store` van bajo el
                            // lock del estado (el cambio de versión también lo usa).
                            shared.edit(|st| {
                                if let Some(src) =
                                    st.arrangement.sources.iter_mut().find(|s| s.id == sid)
                                {
                                    if let lanzadera_core::ClipSourceKind::Audio {
                                        path,
                                        sample_rate,
                                        channels,
                                        frames: fr,
                                    } = &mut src.kind
                                    {
                                        if *path == req.path {
                                            shared.arrange_samples.store(sid, sd.clone());
                                            *sample_rate = sr;
                                            *channels = ch;
                                            *fr = frames;
                                        }
                                    }
                                }
                            });
                            *shared.status.lock().unwrap() = LoadStatus::Ready;
                        }
                        Err(e) => {
                            *shared.status.lock().unwrap() =
                                LoadStatus::Error(format!("{}: {}", req.path, e));
                        }
                    }
                    continue;
                }
                // .mid/.midi -> notas de clip. Audio -> SampleStore.
                // Ambas rutas corren aqui, fuera del callback de audio.
                if crate::midi_file::is_midi_file(&req.path) {
                    match crate::midi_file::install_midi(&shared, req.track, req.scene, &req.path) {
                        Ok(n) => {
                            println!(
                                "[midi] {} notas -> pista {} escena {}",
                                n,
                                req.track + 1,
                                req.scene + 1
                            );
                            *shared.status.lock().unwrap() = LoadStatus::Ready;
                        }
                        Err(e) => {
                            *shared.status.lock().unwrap() =
                                LoadStatus::Error(format!("{}: {}", req.path, e));
                        }
                    }
                    continue;
                }
                match decode_file(&req.path, target_rate) {
                    Ok(sd) => {
                        shared.samples.store(req.track, req.scene, Arc::new(sd));
                        *shared.status.lock().unwrap() = LoadStatus::Ready;
                    }
                    Err(e) => {
                        *shared.status.lock().unwrap() =
                            LoadStatus::Error(format!("{}: {}", req.path, e));
                    }
                }
            }
        })
        .expect("no se pudo lanzar el loader")
}

fn decode_file(path: &str, target_rate: u32) -> Result<SampleData, String> {
    let src = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mss = MediaSourceStream::new(Box::new(src), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = std::path::Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
    {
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
        .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
        .ok_or("sin pista de audio")?;
    let track_id = track.id;
    let params = track.codec_params.clone();
    let src_rate = params.sample_rate.unwrap_or(target_rate);
    let channels = params.channels.map(|c| c.count()).unwrap_or(2).max(1);
    let mut decoder = symphonia::default::get_codecs()
        .make(&params, &DecoderOptions::default())
        .map_err(|e| e.to_string())?;

    let mut interleaved: Vec<f32> = Vec::new();
    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(_) => break,
        };
        if packet.track_id() != track_id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(d) => d,
            Err(_) => continue,
        };
        let mut buf = SampleBuffer::<f32>::new(decoded.capacity() as u64, *decoded.spec());
        buf.copy_interleaved_ref(decoded);
        interleaved.extend_from_slice(buf.samples());
    }
    if interleaved.is_empty() {
        return Err("archivo sin muestras".into());
    }

    let data = if src_rate != target_rate {
        resample_linear(&interleaved, channels, src_rate, target_rate)
    } else {
        interleaved
    };
    let peaks = compute_peaks(&data, channels, 256);
    Ok(SampleData {
        sample_rate: target_rate,
        channels: channels as u8,
        data,
        peaks,
    })
}

fn resample_linear(data: &[f32], ch: usize, src: u32, dst: u32) -> Vec<f32> {
    let in_frames = data.len() / ch;
    if in_frames == 0 {
        return Vec::new();
    }
    let out_frames = ((in_frames as f64) * (dst as f64 / src as f64)).round() as usize;
    let ratio = src as f64 / dst as f64;
    let mut out = Vec::with_capacity(out_frames * ch);
    for i in 0..out_frames {
        let p = i as f64 * ratio;
        let i0 = (p as usize).min(in_frames - 1);
        let i1 = (i0 + 1).min(in_frames - 1);
        let fr = (p - i0 as f64) as f32;
        for c in 0..ch {
            let a = data[i0 * ch + c];
            let b = data[i1 * ch + c];
            out.push(a + (b - a) * fr);
        }
    }
    out
}

fn compute_peaks(data: &[f32], ch: usize, buckets: usize) -> Vec<f32> {
    let frames = data.len() / ch.max(1);
    let mut out = vec![0.0f32; buckets];
    if frames == 0 {
        return out;
    }
    for b in 0..buckets {
        let start = b * frames / buckets;
        let end = (((b + 1) * frames / buckets).max(start + 1)).min(frames);
        let mut m = 0.0f32;
        for f in start..end {
            for c in 0..ch {
                m = m.max(data[f * ch + c].abs());
            }
        }
        out[b] = m;
    }
    out
}
/// Latencia de grabación a compensar, en frames. Prioridad: variable de entorno, preferencias,
/// y por último una estimación automática de un buffer.
fn rec_latency_frames(sample_rate: u32) -> usize {
    let ms = std::env::var("LANZADERA_REC_LATENCY_MS")
        .ok()
        .and_then(|v| v.parse::<f32>().ok())
        .or(lanzadera_core::config::get().rec_latency_ms)
        .unwrap_or_else(|| {
            let buf = std::env::var("LANZADERA_BUFFER")
                .ok()
                .and_then(|v| v.parse::<u32>().ok())
                .filter(|b| *b > 0)
                .unwrap_or(256);
            // 1 buffer: punto medio entre no compensar (el loop sonaba atrasado) y compensar
            // dos buffers (sonaba adelantado). Se afina en Preferencias → Audio.
            1.0 * buf as f32 * 1000.0 / sample_rate.max(1) as f32
        });
    ((ms.max(0.0) / 1000.0) * sample_rate as f32) as usize
}

/// Suma una toma mono (`take`) sobre el audio existente (`base`, entrelazado, `ch` canales) en
/// la posición `start` (frames desde el inicio del archivo), dando la vuelta dentro de
/// `loop_start..loop_start+loop_len`. `lat` adelanta la toma esos frames (compensación de
/// latencia). Función pura (sin E/S) para poder probarla.
pub(crate) fn mix_take_into(
    base: &[f32],
    ch: usize,
    take: &[f32],
    start: usize,
    loop_start: usize,
    loop_len: usize,
    lat: usize,
) -> Vec<f32> {
    let ch = ch.max(1);
    let frames = base.len() / ch;
    let mut out = base.to_vec();
    if frames == 0 || loop_len == 0 {
        return out;
    }
    let loop_start = loop_start.min(frames - 1);
    let loop_len = loop_len.min(frames - loop_start).max(1);
    for (i, &v) in take.iter().enumerate() {
        // posición dentro del loop, con la latencia restada y dando la vuelta
        let pos = (start + i + loop_len - (lat % loop_len)) % loop_len;
        let f = loop_start + pos;
        for c in 0..ch {
            out[f * ch + c] += v;
        }
    }
    out
}

static OVERDUB_SEQ: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Overdub de audio: mezcla la toma con el audio que ya tiene el clip. Devuelve la ruta del WAV
/// mezclado si se pudo (el clip conserva largo, loop y arranque).
fn mix_overdub_take(
    shared: &SessionShared,
    t: usize,
    s: usize,
    clip: &crate::audio_record::RecordedClip,
    lat_frames: usize,
) -> Option<String> {
    let existing = shared.samples.load(t, s)?;
    let (tempo, bars, loop_start_sec, rate, warped) = {
        let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
        let c = st.tracks.get(t)?.clips.get(s)?.as_ref()?;
        (
            st.tempo.max(20.0),
            c.loop_bars.max(1) as f64,
            c.loop_start_sec.max(0.0) as f64,
            c.playback_rate,
            !c.warp_markers.is_empty(),
        )
    };
    if (rate - 1.0).abs() > 1e-3 || warped {
        eprintln!("[record] overdub de audio no disponible con velocidad ≠ 1 o warp: se sustituye");
        return None;
    }
    let ch = existing.channels.max(1) as usize;
    let frames = existing.data.len() / ch;
    if frames == 0 {
        return None;
    }
    let sr = existing.sample_rate.max(1) as f64;
    // La toma está al sample rate del motor; si el archivo difiere se remuestrea (vecino).
    let take: Vec<f32> = if clip.sample_rate == existing.sample_rate {
        clip.samples.clone()
    } else {
        let ratio = sr / clip.sample_rate.max(1) as f64;
        let n = (clip.samples.len() as f64 * ratio) as usize;
        (0..n)
            .map(|i| clip.samples[((i as f64 / ratio) as usize).min(clip.samples.len() - 1)])
            .collect()
    };
    let loop_start = (loop_start_sec * sr) as usize;
    let loop_len = ((bars * 240.0 / tempo) * sr) as usize;
    let phase = (clip.phase_frames as f64 * sr / clip.sample_rate.max(1) as f64) as usize;
    let lat = (lat_frames as f64 * sr / clip.sample_rate.max(1) as f64) as usize;
    let mixed = mix_take_into(&existing.data, ch, &take, phase, loop_start, loop_len, lat);

    let n = OVERDUB_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let wav_path = format!("/tmp/lanzadera_ovd_{}_{}_{}.wav", t, s, n);
    let spec = hound::WavSpec {
        channels: ch as u16,
        sample_rate: existing.sample_rate,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut w = hound::WavWriter::create(&wav_path, spec).ok()?;
    for &v in &mixed {
        w.write_sample(v).ok()?;
    }
    w.finalize().ok()?;
    println!("[record] overdub de audio mezclado: {}", wav_path);
    Some(wav_path)
}

fn drain_rec_slot(shared: &SessionShared) {
    let taken = {
        let mut slot = crate::audio_io::REC_SLOT
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        slot.take()
    };

    let Some((t, s, mut clip)) = taken else {
        return;
    };

    // Compensación de latencia de ida y vuelta (buffer de entrada + de salida): lo que se
    // captura llega con ese retraso respecto a lo que el músico oyó y tocó. Como el clip es
    // un loop, se desplaza esa cantidad para que caiga en tiempo (lo que sonó al final de la
    // toma aparece en el arranque del loop siguiente).
    let lat_frames = rec_latency_frames(clip.sample_rate);
    let ch_n = clip.channels.max(1) as usize;

    // Overdub sobre un clip que ya tiene audio: la toma se SUMA al audio existente.
    if clip.mix_into_existing {
        let take_peak = clip.samples.iter().fold(0.0f32, |a, s| a.max(s.abs()));
        if take_peak >= 0.0005 {
            if let Some(wav_path) = mix_overdub_take(shared, t, s, &clip, lat_frames) {
                shared.edit(|st| {
                    if let Some(tr) = st.tracks.get_mut(t) {
                        if let Some(Some(c)) = tr.clips.get_mut(s) {
                            c.audio_path = Some(wav_path.clone());
                        }
                    }
                });
                if let Ok(mut q) = shared.load_queue.lock() {
                    q.push_back(crate::shared::LoadRequest {
                        track: t,
                        scene: s,
                        path: wav_path,
                    });
                }
                crate::audio_record::recycle_buffer(clip.samples);
                return;
            }
        } else {
            println!("[record] overdub descartado por silencio");
            crate::audio_record::recycle_buffer(clip.samples);
            return;
        }
    }

    if lat_frames > 0 && lat_frames * ch_n < clip.samples.len() {
        clip.samples.rotate_left(lat_frames * ch_n);
        println!(
            "[record] latencia compensada: {} muestras ({:.1} ms)",
            lat_frames,
            lat_frames as f32 * 1000.0 / clip.sample_rate.max(1) as f32
        );
    }

    // Una toma completamente muda (p. ej. grabar MIDI sin nada en la entrada)
    // no debe convertirse en clip de audio: pisaria la onda MIDI y cambiaria
    // la longitud del clip. Se descarta y se devuelve el buffer al pool.
    let take_peak = clip.samples.iter().fold(0.0f32, |a, s| a.max(s.abs()));
    if take_peak < 0.0005 {
        println!(
            "[record] toma descartada por silencio ({} muestras)",
            clip.samples.len()
        );
        crate::audio_record::recycle_buffer(clip.samples);
        return;
    }
    let denom = (clip.sample_rate as usize * clip.channels as usize).max(1);
    let secs = clip.samples.len() / denom;
    let wav_path = format!("/tmp/lanzadera_rec_{}_{}.wav", t, s);

    let spec = hound::WavSpec {
        channels: clip.channels,
        sample_rate: clip.sample_rate,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };

    match hound::WavWriter::create(&wav_path, spec) {
        Ok(mut w) => {
            let mut ok = true;
            for &sm in &clip.samples {
                if w.write_sample(sm).is_err() {
                    ok = false;
                    break;
                }
            }

            if ok && w.finalize().is_ok() {
                println!(
                    "[record] WAV escrito (fuera de RT): {} ({} s)",
                    wav_path, secs
                );

                // Esto es lo que hace falta para que la GUI sepa que el clip
                // tiene audio y pueda dibujar la waveform.
                // El clip debe durar lo que dura el audio grabado. Si se
                // queda en los 2 compases por defecto, la reproduccion
                // loopea solo el principio (eff = min(loop, audio)).
                // Redondeo al compás superior para que quepa todo y el loop
                // quede alineado. Concepto de hybrid track de MAGDA (GPL-3).
                let ch = clip.channels.max(1) as usize;
                let frames = clip.samples.len() / ch;
                let audio_secs = frames as f64 / clip.sample_rate.max(1) as f64;
                let mut bars_used = 0u8;
                // Si Groove está activo, el clip grabado dura un múltiplo de su ciclo
                // (p. ej. 2 compases): así el loop vuelve a caer en el 1.1 de la
                // batería en cada vuelta. Un clip de 5 u 9 compases deriva.
                let g_bars: f64 = if shared
                    .caja_sched
                    .enabled
                    .load(std::sync::atomic::Ordering::Relaxed)
                {
                    ((shared.caja_sched.schedule.load_full().loop_ticks as u64
                        / lanzadera_core::TICKS_PER_BAR)
                        .max(1)) as f64
                } else {
                    1.0
                };
                shared.edit(|st| {
                    let tempo = st.tempo.max(20.0);
                    let q = st.quantize;
                    // 240 = 60 s/min * 4 beats/compás (4/4).
                    let raw = audio_secs * tempo / 240.0;
                    let bars =
                        (((raw / g_bars).round().max(1.0) * g_bars) as i64).clamp(1, 255) as u8;
                    bars_used = bars;
                    if let Some(tr) = st.tracks.get_mut(t) {
                        if let Some(slot) = tr.clips.get_mut(s) {
                            if let Some(c) = slot {
                                c.audio_path = Some(wav_path.clone());
                                c.loop_bars = bars;
                                // Cuantización automática de inicio al grid (E).
                                let grid = if matches!(c.quantize, lanzadera_core::clip::Quantize::Immediate) { q } else { c.quantize };
                                c.quantize_audio_start_to_grid(tempo, grid);
                            }
                        }
                    }
                });
                println!(
                    "[record] clip ajustado: {} compases para {:.1} s de audio",
                    bars_used, audio_secs
                );

                // Reusa el camino que ya funciona al insertar un .wav a mano:
                // load_queue -> decode_file -> compute_peaks -> samples.store.
                if let Ok(mut q) = shared.load_queue.lock() {
                    q.push_back(crate::shared::LoadRequest {
                        track: t,
                        scene: s,
                        path: wav_path,
                    });
                }
            } else {
                eprintln!("[record] error al escribir WAV: {}", wav_path);
            }
        }
        Err(e) => eprintln!("[record] error al crear WAV: {}", e),
    }

    // Devolver el buffer al pool para que la siguiente grabacion no asigne
    // memoria en el callback RT. Estamos fuera de RT (hilo del loader).
    crate::audio_record::recycle_buffer(clip.samples);
}

#[cfg(test)]
mod overdub_mix_tests {
    use super::mix_take_into;

    #[test]
    fn la_toma_se_suma_en_su_posicion_y_da_la_vuelta_en_el_loop() {
        // Base mono de 8 frames a 1.0; toma de 4 frames a 0.5 que empieza en el frame 6.
        let base = vec![1.0f32; 8];
        let take = vec![0.5f32; 4];
        let out = mix_take_into(&base, 1, &take, 6, 0, 8, 0);
        assert_eq!(out, vec![1.5, 1.5, 1.0, 1.0, 1.0, 1.0, 1.5, 1.5]);
    }

    #[test]
    fn la_latencia_adelanta_la_toma_y_el_estereo_recibe_la_toma_mono_en_ambos_canales() {
        let base = vec![0.0f32; 8]; // 4 frames estéreo
        let take = vec![1.0f32, 0.0, 0.0, 0.0];
        // empieza en el frame 1 con 1 frame de latencia: cae en el frame 0
        let out = mix_take_into(&base, 2, &take, 1, 0, 4, 1);
        assert_eq!(out, vec![1.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn el_loop_de_un_archivo_mas_largo_respeta_su_inicio() {
        // Archivo de 8 frames, loop de 4 frames desde el frame 2: nada fuera de 2..6.
        let base = vec![0.0f32; 8];
        let take = vec![1.0f32; 6];
        let out = mix_take_into(&base, 1, &take, 0, 2, 4, 0);
        assert_eq!(out[0], 0.0);
        assert_eq!(out[1], 0.0);
        assert_eq!(out[6], 0.0);
        assert_eq!(out[7], 0.0);
        // 6 frames de toma sobre un loop de 4: los 2 primeros se suman dos veces
        assert_eq!(out[2], 2.0);
        assert_eq!(out[3], 2.0);
        assert_eq!(out[4], 1.0);
        assert_eq!(out[5], 1.0);
    }
}
