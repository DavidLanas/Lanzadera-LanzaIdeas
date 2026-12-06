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
    let mut bufs: Vec<[Vec<f32>; 2]> = (0..n.max(1))
        .map(|_| [vec![0.0; 1], vec![0.0; 1]])
        .collect();
    for b in &mut bufs {
        b[0].resize(1, 0.0);
        b[1].resize(1, 0.0);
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
        for ev in events.drain(..) {
            match ev {
                ClipEvent::NoteOn {
                    track,
                    note,
                    vel,
                    channel,
                    offset: _,
                    gain,
                    pan,
                    pitch_cents,
                    timbre,
                    pressure,
                } => {
                    let t = track as usize;
                    if t < n {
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
                ClipEvent::NoteOff {
                    track,
                    note,
                    channel: _,
                    offset: _,
                    release_vel: _,
                } => synth.note_off(track, note),
                ClipEvent::StateChange { .. } => {}
            }
        }
        // `n` used below
        let _ = n;
        // `audio` applied; recompute simple stereo.
        synth.advance();
        for b in &mut track_out_l {
            *b = 0.0;
        }
        for b in &mut track_out_r {
            *b = 0.0;
        }
        for t in 0..n {
            let (l, r) = synth.track_sum(t);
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
                && (!audio.any_solo || ta.solo)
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
        let _ = &bufs;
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
