// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! M7 offline render / bounce / export. Not real-time; no cpal.
//! Reuses `ArrangeEngine` + `Synth`. `ClipSource::Audio` + arranger samples. No metronome.
//! Plugin CLAP/VST3 not processed offline yet; MIDI fallback synth + tracks mix.

use crate::arrange_engine::{apply_arranger_automation, ArrangeEngine, RtSource};
use crate::clip_engine::ClipEvent;
use crate::shared::SessionShared;
use crate::synth::Synth;
use lanzadera_core::{TrackKind, PPQ};
use std::sync::Arc;

pub const OFFLINE_SAMPLE_RATE: u32 = 48_000;

/// Render `frames` to WAV. `track_only` = stem. No metronome.
pub fn render_arranger_wav(
    shared: &SessionShared,
    out_path: &str,
    frames: usize,
    track_only: Option<usize>,
) -> Result<(), String> {
    render_arranger_wav_range(shared, out_path, 0, frames, track_only)
}

/// Render un rango [start_frame, start_frame+frames) a WAV.
pub fn render_arranger_wav_range(
    shared: &SessionShared,
    out_path: &str,
    start_frame: usize,
    frames: usize,
    track_only: Option<usize>,
) -> Result<(), String> {
    let sample_rate = OFFLINE_SAMPLE_RATE;
    let audio_src = *shared.audio.latest();
    let rt_arc = shared
        .arrangement_rt
        .load_full()
        .unwrap_or_else(|| std::sync::Arc::new(crate::arrange_engine::ArrangementRt::default()));
    let n = audio_src.track_count as usize;
    let spt = if audio_src.tempo > 0.0 {
        sample_rate as f64 * 60.0 / (audio_src.tempo * PPQ as f64)
    } else {
        100.0
    };
    let mut synth = Synth::new(sample_rate as f32);
    let mut arrange = ArrangeEngine::new();
    let mut events: Vec<ClipEvent> = Vec::with_capacity(256);
    // Sampler nativo offline (por pista).
    let mut sampler_rts: Vec<Option<crate::native_sampler::NativeSamplerTrack>> =
        (0..n).map(|_| None).collect();
    let mut sampler_maps: Vec<Option<Arc<crate::native_sampler::SampleMap>>> =
        (0..n).map(|_| None).collect();
    let mut sampler_params: Vec<lanzadera_core::sampler::SamplerAudio> =
        (0..n).map(|_| lanzadera_core::sampler::SamplerAudio::OFF).collect();
    let mut sampler_evs: Vec<crate::plugin_events::PluginEvents> =
        (0..n).map(|_| crate::plugin_events::PluginEvents::new()).collect();
    {
        let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
        for t in 0..n {
            let Some(tr) = st.tracks.get(t) else { continue; };
            let active = lanzadera_core::is_native_sampler_path(tr.plugin_path.as_deref());
            sampler_params[t] = lanzadera_core::sampler::SamplerAudio::from_state(&tr.sampler, active);
            if active {
                sampler_rts[t] = Some(crate::native_sampler::NativeSamplerTrack::new(sample_rate));
                sampler_maps[t] = shared.sampler.map_for_offline(t, sample_rate, &tr.sampler.folder);
            }
        }
    }
    let mut out = vec![0.0f32; frames.saturating_mul(2)];
    let mut track_out_l = vec![0.0f32; n.max(1)];
    let mut track_out_r = vec![0.0f32; n.max(1)];

    for i in 0..frames {
        let f = start_frame + i;
        let block_start_tick = f as f64 / spt;
        let audio = audio_src;
        events.clear();
        arrange.process_block(&audio, &rt_arc, block_start_tick, 1, spt, &mut events);
        let audio = apply_arranger_automation(audio, &rt_arc, block_start_tick);
        for t in 0..n {
            sampler_evs[t].clear();
        }
        for ev in events.drain(..) {
            match ev {
                ClipEvent::NoteOn {
                    track,
                    note,
                    vel,
                    channel,
                    offset,
                    gain,
                    pan,
                    pitch_cents,
                    timbre,
                    pressure,
                } => {
                    let t = track as usize;
                    if t < n {
                        if sampler_params[t].active {
                            sampler_evs[t].note_on(offset, note, vel, channel);
                        } else {
                            synth.note_on_ex(
                                track,
                                note,
                                vel,
                                channel,
                                gain,
                                pan,
                                pitch_cents,
                                timbre,
                                pressure,
                            );
                        }
                    }
                }
                ClipEvent::NoteOff {
                    track,
                    note,
                    channel,
                    offset,
                    release_vel,
                } => {
                    let t = track as usize;
                    if t < n {
                        if sampler_params[t].active {
                            sampler_evs[t].note_off(offset, note, release_vel, channel);
                        } else {
                            synth.note_off(track, note);
                        }
                    }
                }
                ClipEvent::StateChange { .. } => {}
            }
        }
        // `audio` applied; recompute simple stereo.
        synth.advance();
        for b in &mut track_out_l {
            *b = 0.0;
        }
        for b in &mut track_out_r {
            *b = 0.0;
        }
        for t in 0..n {
            let (mut l, mut r) = if sampler_params[t].active {
                (0.0f32, 0.0f32)
            } else {
                synth.track_sum(t)
            };
            if sampler_params[t].active {
                if let Some(rt) = sampler_rts[t].as_mut() {
                    let mut ll = [0.0f32; 1];
                    let mut rr = [0.0f32; 1];
                    rt.process_block(
                        sampler_maps[t].as_deref(),
                        sampler_evs[t].as_slice(),
                        &sampler_params[t],
                        audio.tempo as f32,
                        1,
                        &mut ll,
                        &mut rr,
                    );
                    l = ll[0];
                    r = rr[0];
                }
            }
            if let Some(only) = track_only {
                if t != only {
                    continue;
                }
            }
            track_out_l[t] = l;
            track_out_r[t] = r;
        }
        // audio source clips
        for c in &rt_arc.clips {
            if c.muted {
                continue;
            }
            let RtSource::Audio { source_id, .. } = c.source else {
                continue;
            };
            let t = c.track_index as usize;
            if t >= n {
                continue;
            }
            if let Some(only) = track_only {
                if t != only {
                    continue;
                }
            }
            let start = c.start_tick as f64;
            let end = c.end_tick() as f64;
            if block_start_tick < start || block_start_tick >= end {
                continue;
            }
            if let Some(sd) = shared.arrange_samples.load(source_id) {
                let ch = sd.channels.max(1) as usize;
                let df = sd.data.len() / ch;
                if df > 0 {
                    let local = block_start_tick - start;
                    let loop_len = c.loop_len() as f64;
                    let looped = if loop_len > 0.0 {
                        local % loop_len
                    } else {
                        local
                    };
                    let frames_per_tick = df as f64 / c.length_tick.max(1) as f64;
                    let p = (looped + c.content_offset_tick as f64) * frames_per_tick;
                    let i0 = (p as usize).min(df - 1);
                    let i1 = (i0 + 1) % df;
                    let fr = (p - i0 as f64) as f32;
                    let gain = 10f32.powf(c.gain_db / 20.0);
                    if ch == 1 {
                        let s = sd.data[i0] + (sd.data[i1] - sd.data[i0]) * fr;
                        track_out_l[t] += s * gain;
                        track_out_r[t] += s * gain;
                    } else {
                        let a = sd.data[i0 * ch];
                        let b = sd.data[i1 * ch];
                        let cc = sd.data[i0 * ch + 1];
                        let d = sd.data[i1 * ch + 1];
                        track_out_l[t] += (a + (b - a) * fr) * gain;
                        track_out_r[t] += (cc + (d - cc) * fr) * gain;
                    }
                }
            }
        }
        // mixer + routing simplified.
        let mut ml = 0.0f32;
        let mut mr = 0.0f32;
        for t in 0..n {
            let ta = &audio.tracks[t];
            let audible = !ta.mute
                && (!audio.tracks.iter().any(|x| x.solo) || ta.solo)
                && ta.kind != TrackKind::Return
                && ta.kind != TrackKind::Master;
            if !audible {
                continue;
            }
            if let Some(only) = track_only {
                if t != only {
                    continue;
                }
            }
            let vol = ta.volume.clamp(0.0, 1.0);
            let pan = ta.pan.clamp(-1.0, 1.0);
            let ang = (pan + 1.0) * std::f32::consts::FRAC_PI_4;
            let mut l = track_out_l[t];
            let mut r = track_out_r[t];
            if ta.mono {
                let m = (l + r) * std::f32::consts::FRAC_1_SQRT_2;
                l = m;
                r = m;
            }
            let sl = ang.cos() * vol * l;
            let sr = ang.sin() * vol * r;
            // Group routing: pista con output a grupo suma en grupo; aquí simplificado suma master si no hay grupo.
            ml += sl;
            mr += sr;
        }
        let master = audio.master_volume.clamp(0.0, 1.0);
        out[i * 2] = (ml * master).clamp(-1.0, 1.0);
        out[i * 2 + 1] = (mr * master).clamp(-1.0, 1.0);
    }

    let spec = hound::WavSpec {
        channels: 2,
        sample_rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut w = hound::WavWriter::create(out_path, spec).map_err(|e| e.to_string())?;
    for s in &out {
        let v = (s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
        w.write_sample(v).map_err(|e| e.to_string())?;
    }
    w.finalize().map_err(|e| e.to_string())?;
    Ok(())
}

/// Bounce in place: render arranger to new WAV `out_path`.
pub fn bounce_in_place(
    shared: &SessionShared,
    out_path: &str,
    frames: usize,
) -> Result<(), String> {
    render_arranger_wav(shared, out_path, frames, None)
}

pub fn bounce_in_place_range(
    shared: &SessionShared,
    out_path: &str,
    start_frame: usize,
    frames: usize,
) -> Result<(), String> {
    render_arranger_wav_range(shared, out_path, start_frame, frames, None)
}

/// Bounce in place real: renderiza rango y crea clip de audio en la pista/posición.
pub fn bounce_selection_to_clip(
    shared: &SessionShared,
    track_index: usize,
    start_tick: u64,
    length_tick: u64,
    out_path: &str,
) -> Result<u64, String> {
    let sr = OFFLINE_SAMPLE_RATE as f64;
    let bpm = shared.audio.latest().tempo as f64;
    let frames_per_tick = sr / ((bpm / 60.0) * PPQ as f64);
    let start_frame = (start_tick as f64 * frames_per_tick).max(0.0) as usize;
    let frames = (length_tick as f64 * frames_per_tick).max(1.0) as usize;
    render_arranger_wav_range(shared, out_path, start_frame, frames, Some(track_index))?;
    let mut new_id = 0u64;
    shared.edit(|st| {
        let Some(track) = st.tracks.get(track_index) else {
            return;
        };
        let track_id = track.id;
        let src_id = st.arrangement.alloc_id();
        let id = st.arrangement.alloc_id();
        new_id = id;
        st.arrangement
            .sources
            .push(lanzadera_core::arrangement::ClipSource {
                id: src_id,
                kind: lanzadera_core::arrangement::ClipSourceKind::Audio {
                    path: out_path.to_string(),
                    sample_rate: OFFLINE_SAMPLE_RATE,
                    channels: 2,
                    frames: frames as u64,
                },
                automation: vec![],
            });
        st.arrangement.add_clip(lanzadera_core::ArrangeClip {
            id,
            track_id,
            source_id: src_id,
            start_tick,
            length_tick,
            content_offset_tick: 0,
            loop_start_tick: 0,
            loop_length_tick: length_tick,
            loop_count: 0,
            name: "Bounce".into(),
            color: [120, 180, 220],
            muted: false,
            gain_db: 0.0,
            fade_in: lanzadera_core::Fade::default(),
            fade_out: lanzadera_core::Fade::default(),
            reverse: false,
            take: None,
            linked: false,
            playback_rate: 1.0,
            preserve_pitch: true,
            warp_markers: Vec::new(),
        });
    });
    Ok(new_id)
}

/// Freeze: bounce y marca pista como frozen (desactiva source_mode/render futuro TBD).
pub fn freeze_track_range(
    shared: &SessionShared,
    track_index: usize,
    start_tick: u64,
    length_tick: u64,
    out_path: &str,
) -> Result<u64, String> {
    let id = bounce_selection_to_clip(shared, track_index, start_tick, length_tick, out_path)?;
    shared.edit(|st| {
        // mute clips MIDI/audio originales de la pista en ese rango (freeze simple)
        let tid = st.tracks.get(track_index).map(|t| t.id);
        if let Some(tid) = tid {
            for c in st.arrangement.clips.iter_mut() {
                if c.track_id == tid && c.id != id {
                    let c_end = c.start_tick + c.length_tick;
                    let overlaps = c.start_tick < start_tick + length_tick && c_end > start_tick;
                    if overlaps {
                        c.muted = true;
                    }
                }
            }
        }
    });
    Ok(id)
}

/// Stems: one WAV per track. `dir` must exist.
pub fn export_stems(
    shared: &SessionShared,
    dir: &str,
    frames: usize,
) -> Result<Vec<String>, String> {
    export_stems_range(shared, dir, 0, frames)
}

pub fn export_stems_range(
    shared: &SessionShared,
    dir: &str,
    start_frame: usize,
    frames: usize,
) -> Result<Vec<String>, String> {
    let n = shared.audio.latest().track_count as usize;
    let mut paths = Vec::new();
    let _ = std::fs::create_dir_all(dir);
    for t in 0..n {
        let p = format!("{}/stem_{:02}.wav", dir.trim_end_matches('/'), t + 1);
        render_arranger_wav_range(shared, &p, start_frame, frames, Some(t))?;
        paths.push(p);
    }
    Ok(paths)
}

pub fn export_master_range(
    shared: &SessionShared,
    out_path: &str,
    start_frame: usize,
    frames: usize,
) -> Result<(), String> {
    render_arranger_wav_range(shared, out_path, start_frame, frames, None)
}

// -----------------------------------------------------------------------------
// Fase 0: benchmark offline de diagnóstico (no RT, sin cpal). No cambia render.
// -----------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct AudioDiagBenchCase {
    pub name: &'static str,
    pub block: usize,
    pub avg_us: f64,
    pub p99_us: f64,
    pub max_us: f64,
    pub budget_us: f64,
    pub pct_avg: f64,
    pub pct_p99: f64,
    pub pct_max: f64,
}

#[derive(Debug, Clone)]
pub struct AudioDiagBenchReport {
    pub sample_rate: u32,
    pub blocks_measured: usize,
    pub cases: Vec<AudioDiagBenchCase>,
}

fn percentile_us(mut v: Vec<u64>, p: f64) -> f64 {
    if v.is_empty() { return 0.0; }
    v.sort_unstable();
    let idx = ((v.len() as f64 - 1.0) * p).round() as usize;
    v[idx.min(v.len()-1)] as f64
}

fn make_silence_sample(sr: u32, frames: usize) -> std::sync::Arc<crate::shared::SampleData> {
    std::sync::Arc::new(crate::shared::SampleData { sample_rate: sr, channels: 1, data: vec![0.0; frames], peaks: vec![0.0; 1] })
}

fn setup_groove_samples(shared: &SessionShared, sr: u32) {
    // 25 "celdas" con una muestra silenciosa (ejercita camino de sample-voice/render, sin assets externos).
    let smp = make_silence_sample(sr, (sr as usize) / 10);
    for t in 0..lanzadera_core::MAX_TRACKS.min(25) {
        shared.samples.store(t, 0, smp.clone());
        shared.edit(|st| {
            if let Some(tr) = st.tracks.get_mut(t) {
                tr.kind = TrackKind::Instrument;
                let mut c = lanzadera_core::Clip::default();
                c.name = "smp".into();
                c.loop_bars = 1;
                tr.clips[0] = Some(c);
            }
        });
    }
    // arrancar transporte
    let _ = shared.ctrl_rx.push(lanzadera_core::control::ControlCmd::Play.encode());
}

fn setup_groove_synth(shared: &SessionShared) {
    // Sin carpeta/muestras: el motor de Caja usa el sintetizador interno (drum_synth) cuando no hay sample.
    shared.edit(|st| {
        // (benchmark) no tocamos transporte; medimos render block
        for t in 0..lanzadera_core::MAX_TRACKS.min(8) {
            if let Some(tr) = st.tracks.get_mut(t) {
                tr.kind = TrackKind::Instrument;
            }
        }
    });
    // Disparar pads vía cola de triggers (camino real). 25 celdas.
    for i in 0..25u8 {
        let m: u32 = 0x90 | ((36u32 + i as u32) << 8) | (100u32 << 16);
        let _ = shared.trig_rx.push(m);
    }
}

fn setup_delay_reverb(shared: &SessionShared) {
    shared.edit(|st| {
        // (benchmark) no tocamos transporte; medimos render block
        for tr in st.tracks.iter_mut().take(4) {
            tr.delay_on = true; tr.delay_mix = 0.35; tr.delay_time_ms = 320.0; tr.delay_feedback = 0.4;
            tr.reverb_on = true; tr.reverb_mix = 0.25; tr.reverb_size = 0.7; tr.reverb_damp = 0.3;
        }
    });
}

fn measure_case<F>(name: &'static str, block: usize, sr: u32, warmup: usize, measure: usize, mut render_one: F) -> AudioDiagBenchCase
where F: FnMut(&mut [f32]),
{
    let mut out = vec![0.0f32; block * 2];
    for _ in 0..warmup { render_one(&mut out); }
    let mut samples: Vec<u64> = Vec::with_capacity(measure);
    for _ in 0..measure {
        let t0 = std::time::Instant::now();
        render_one(&mut out);
        samples.push(t0.elapsed().as_nanos() as u64);
    }
    let sum: u128 = samples.iter().map(|&v| v as u128).sum();
    let avg_ns = (sum / samples.len().max(1) as u128) as f64;
    let p99_ns = percentile_us(samples.clone(), 0.99);
    let max_ns = *samples.iter().max().unwrap_or(&0) as f64;
    let budget_us = (block as f64 * 1_000_000.0) / sr as f64;
    let to_us = |ns: f64| ns / 1000.0;
    AudioDiagBenchCase { name, block, avg_us: to_us(avg_ns), p99_us: to_us(p99_ns), max_us: to_us(max_ns), budget_us, pct_avg: (to_us(avg_ns) / budget_us) * 100.0, pct_p99: (to_us(p99_ns) / budget_us) * 100.0, pct_max: (to_us(max_ns) / budget_us) * 100.0 }
}

/// Benchmark offline (Fase 0). Renderiza bloques y reporta us/bloque (medio,p99,max) y % presupuesto.
/// Separa "coste fijo por callback" (caso vacío) de DSP. Sin cpal, sin RT real.
pub fn run_audio_diag_bench(sample_rate: u32, blocks: usize) -> AudioDiagBenchReport {
    let blocks_measured = blocks.max(64);
    let warmup = 16usize;
    let sizes = [128usize, 256, 512, 1024];
    let mut cases = Vec::new();
    for &block in &sizes {
        // (a) proyecto vacío
        {
            let shared = SessionShared::new();
            let mut r = crate::audio_io::Renderer::new_for_bench(shared.clone(), sample_rate);
            cases.push(measure_case("vacio (coste fijo)", block, sample_rate, warmup, blocks_measured, |out| r.render(out, &shared)));
        }
        // (b) Groove Machine con samples tocando 25 celdas
        {
            let shared = SessionShared::new();
            setup_groove_samples(&shared, sample_rate);
            let mut r = crate::audio_io::Renderer::new_for_bench(shared.clone(), sample_rate);
            cases.push(measure_case("groove samples 25 celdas", block, sample_rate, warmup, blocks_measured, |out| r.render(out, &shared)));
        }
        // (c) Groove Machine sin carpeta (sintetizador interno)
        {
            let shared = SessionShared::new();
            setup_groove_synth(&shared);
            let mut r = crate::audio_io::Renderer::new_for_bench(shared.clone(), sample_rate);
            cases.push(measure_case("groove synth interno (sin carpeta)", block, sample_rate, warmup, blocks_measured, |out| r.render(out, &shared)));
        }
        // (d) pista con Delay y Reverb nativos activados
        {
            let shared = SessionShared::new();
            setup_delay_reverb(&shared);
            let mut r = crate::audio_io::Renderer::new_for_bench(shared.clone(), sample_rate);
            cases.push(measure_case("delay+reverb nativos (4 pistas)", block, sample_rate, warmup, blocks_measured, |out| r.render(out, &shared)));
        }
    }
    AudioDiagBenchReport { sample_rate, blocks_measured, cases }
}

impl AudioDiagBenchReport {
    pub fn to_text(&self) -> String {
        use std::fmt::Write;
        let mut s = String::new();
        let _ = writeln!(s, "Audio diag bench (offline) sr={} bloques_medidos={}", self.sample_rate, self.blocks_measured);
        let _ = writeln!(s, "{:<38} {:>6} {:>9} {:>9} {:>9} {:>9} {:>8} {:>8} {:>8}", "caso", "blk", "avg_us", "p99_us", "max_us", "bud_us", "avg%", "p99%", "max%");
        for c in &self.cases {
            let _ = writeln!(s, "{:<38} {:>6} {:>9.1} {:>9.1} {:>9.1} {:>9.1} {:>7.2}% {:>7.2}% {:>7.2}%", c.name, c.block, c.avg_us, c.p99_us, c.max_us, c.budget_us, c.pct_avg, c.pct_p99, c.pct_max);
        }
        let base: Vec<_> = self.cases.iter().filter(|c| c.name.starts_with("vacio")).collect();
        if let (Some(b128), Some(b1024)) = (base.iter().find(|c| c.block==128), base.iter().find(|c| c.block==1024)) {
            let _ = writeln!(s, "-- coste fijo por callback (vacio): 128={:.1}us 1024={:.1}us (delta={:.1}us) => overhead ~fijo, no escala lineal con bloque", b128.avg_us, b1024.avg_us, b1024.avg_us-b128.avg_us);
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore] // Fase 0: ejecutar manualmente en --release para números reales
    fn audio_diag_bench_phase0() {
        let rep = run_audio_diag_bench(48000, 256);
        println!("{}", rep.to_text());
        assert!(!rep.cases.is_empty());
    }
}

