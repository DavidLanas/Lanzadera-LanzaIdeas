// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! M6 grabación en arranger: MIDI a `ClipSourceKind::Midi` + `ArrangeClip`.
//! Count-in/punch/takes/latency metadata live in `ArrangerRecordState` + `TrackRecordSettings`.

use crate::rec::RecNote;
use crate::shared::SessionShared;
use lanzadera_core::{ClipSource, ClipSourceKind, Fade, MidiNote, TrackSourceMode, PPQ};

/// Aplica notas grabadas por `rec_rx` a una pista en modo `Arranger`.
pub fn apply_arranger_recording(shared: &SessionShared, track: usize, recorded: Vec<MidiNote>) {
    if recorded.is_empty() {
        return;
    }
    shared.edit(|st| {
        let Some(tr) = st.tracks.get_mut(track) else {
            return;
        };
        if tr.source_mode != TrackSourceMode::Arranger {
            return;
        }
        let track_id = tr.id;
        let punch_in = tr
            .record
            .punch_in_tick
            .or(st.arrangement.record_state.punch_in_tick);
        let punch_out = tr
            .record
            .punch_out_tick
            .or(st.arrangement.record_state.punch_out_tick);
        let latency_samples = tr
            .latency_offset_samples
            .saturating_add(tr.record.latency_offset_samples);
        let spt = if st.tempo > 0.0 {
            48_000.0 * 60.0 / (st.tempo * PPQ as f64)
        } else {
            100.0
        };
        let latency_ticks = (latency_samples as f64 / spt).round() as i64;
        let clip_start = st.arrangement.record_state.start_tick;
        let loop_takes = st.arrangement.record.loop_takes || tr.record.loop_takes;
        let mut notes = Vec::with_capacity(recorded.len());
        let mut max_end = 0u64;
        for mut n in recorded {
            // `RecNote` ticks ya son relativos al `rec_origin_ticks`; `apply_arranger_recording` recibe `MidiNote`.
            let on = n.tick_start as u64;
            let dur = n.tick_dur.max(1) as u64;
            let on_abs = (on as i64 + latency_ticks).max(0) as u64;
            let off_abs = (on_abs + dur).max(on_abs + 1);
            if let Some(pin) = punch_in {
                if off_abs <= pin {
                    continue;
                }
            }
            if let Some(pout) = punch_out {
                if on_abs >= pout {
                    continue;
                }
            }
            n.tick_start = on_abs as u32;
            n.tick_dur = (off_abs - on_abs).max(1) as u32;
            max_end = max_end.max(on_abs + n.tick_dur as u64);
            notes.push(n);
        }
        if notes.is_empty() {
            return;
        }
        notes.sort_by_key(|n| (n.tick_start, n.note, n.channel));
        let length = max_end
            .saturating_sub(clip_start)
            .max(lanzadera_core::TICKS_PER_BAR)
            .max(1);
        let src_id = st.arrangement.alloc_id();
        let id = st.arrangement.alloc_id();
        st.arrangement.sources.push(ClipSource {
            id: src_id,
            kind: ClipSourceKind::Midi {
                notes: notes.clone(),
                length_tick: length,
            },
            automation: vec![],
        });
        let loop_region = st.arrangement.loop_region;
        let loop_len =
            if loop_takes && loop_region.enabled && loop_region.end_tick > loop_region.start_tick {
                (loop_region.end_tick - loop_region.start_tick).max(1)
            } else {
                0
            };

        // Construir una o varias tomas (loop-recording => una por pasada de loop)
        let mut takes_to_create: Vec<(u64, u64, Vec<MidiNote>)> = Vec::new(); // (start, len, notes)
        if loop_len > 0 {
            let mut pass = 0u64;
            while pass < 64 {
                let pass_start = clip_start.saturating_add(pass.saturating_mul(loop_len));
                let pass_end = pass_start.saturating_add(loop_len);
                let mut pn: Vec<MidiNote> = notes
                    .iter()
                    .filter_map(|n| {
                        let on = n.tick_start as u64;
                        let off = on.saturating_add(n.tick_dur as u64);
                        if off <= pass_start || on >= pass_end {
                            return None;
                        }
                        let on2 = on.max(pass_start) - pass_start;
                        let off2 = off.min(pass_end) - pass_start;
                        let mut nn = n.clone();
                        nn.tick_start = on2 as u32;
                        nn.tick_dur = (off2.saturating_sub(on2)).max(1) as u32;
                        Some(nn)
                    })
                    .collect();
                if pn.is_empty() {
                    // si ya pasamos la última nota, parar
                    if pass_start > max_end {
                        break;
                    }
                    pass += 1;
                    continue;
                }
                pn.sort_by_key(|n| (n.tick_start, n.note, n.channel));
                takes_to_create.push((clip_start, loop_len, pn));
                pass += 1;
                if pass_start > max_end {
                    break;
                }
            }
            if takes_to_create.is_empty() {
                takes_to_create.push((clip_start, length, notes.clone()));
            }
        } else {
            takes_to_create.push((clip_start, length, notes.clone()));
        }

        let mut last_take_id: Option<u64> = None;
        for (ti, (t_start, t_len, t_notes)) in takes_to_create.into_iter().enumerate() {
            let src_id = st.arrangement.alloc_id();
            let id = st.arrangement.alloc_id();
            st.arrangement.sources.push(ClipSource {
                id: src_id,
                kind: ClipSourceKind::Midi {
                    notes: t_notes,
                    length_tick: t_len,
                },
                automation: vec![],
            });
            let take_n = (st.arrangement.record_state.next_take.max(1)) as u64;
            st.arrangement.record_state.next_take = take_n as u32 + 1;
            let muted = loop_len > 0 && ti + 1 < 9999; // provisional, ajustamos luego
            st.arrangement.add_clip(lanzadera_core::ArrangeClip {
                id,
                track_id,
                source_id: src_id,
                start_tick: t_start,
                length_tick: t_len,
                content_offset_tick: 0,
                loop_start_tick: 0,
                loop_length_tick: t_len,
                loop_count: 0,
                name: format!("Take {}", take_n),
                color: [220, 80, 80],
                muted,
                gain_db: 0.0,
                fade_in: Fade::default(),
                fade_out: Fade::default(),
                reverse: false,
                take: Some(take_n),
                linked: false,
                playback_rate: 1.0,
                preserve_pitch: true,
                warp_markers: Vec::new(),
            });
            last_take_id = Some(id);
        }
        // En loop-record, dejar solo la última toma activa en la misma región.
        if loop_len > 0 {
            if let Some(active_id) = last_take_id {
                for c in st.arrangement.clips.iter_mut() {
                    if c.track_id == track_id && c.start_tick == clip_start && c.take.is_some() {
                        c.muted = c.id != active_id;
                    }
                }
            }
        }
    });
}

/// Crea take(s) de audio en arranger (loop-record = una toma por pasada de loop).
pub fn apply_arranger_audio_recording(
    shared: &SessionShared,
    track: usize,
    path: String,
    sample_rate: u32,
    channels: u8,
    frames: u64,
    length_tick: u64,
) {
    if frames == 0 || length_tick == 0 {
        return;
    }
    shared.edit(|st| {
        let Some(tr) = st.tracks.get_mut(track) else {
            return;
        };
        if tr.source_mode != TrackSourceMode::Arranger {
            return;
        }
        let track_id = tr.id;
        let clip_start = st.arrangement.record_state.start_tick;
        let loop_takes = st.arrangement.record.loop_takes || tr.record.loop_takes;
        let loop_region = st.arrangement.loop_region;
        let loop_len =
            if loop_takes && loop_region.enabled && loop_region.end_tick > loop_region.start_tick {
                (loop_region.end_tick - loop_region.start_tick).max(1)
            } else {
                0
            };

        let mut takes: Vec<(u64, u64, u64)> = Vec::new(); // (start, len, content_offset)
        if loop_len > 0 {
            let mut pass = 0u64;
            let mut remaining = length_tick;
            while remaining > 0 && pass < 64 {
                let seg_len = remaining.min(loop_len);
                let content_offset = pass.saturating_mul(loop_len);
                takes.push((clip_start, seg_len, content_offset));
                remaining = remaining.saturating_sub(loop_len);
                pass += 1;
            }
            if takes.is_empty() {
                takes.push((clip_start, length_tick, 0));
            }
        } else {
            takes.push((clip_start, length_tick, 0));
        }

        let mut last_id = None;
        for (ti, (t_start, t_len, t_off)) in takes.into_iter().enumerate() {
            let src_id = st.arrangement.alloc_id();
            let id = st.arrangement.alloc_id();
            st.arrangement.sources.push(ClipSource {
                id: src_id,
                kind: ClipSourceKind::Audio {
                    path: path.clone(),
                    sample_rate,
                    channels,
                    frames,
                },
                automation: vec![],
            });
            let take_n = (st.arrangement.record_state.next_take.max(1)) as u64;
            st.arrangement.record_state.next_take = take_n as u32 + 1;
            let muted = loop_len > 0 && ti + 1 < usize::MAX;
            st.arrangement.add_clip(lanzadera_core::ArrangeClip {
                id,
                track_id,
                source_id: src_id,
                start_tick: t_start,
                length_tick: t_len,
                content_offset_tick: t_off,
                loop_start_tick: 0,
                loop_length_tick: t_len,
                loop_count: 0,
                name: format!("Take {}", take_n),
                color: [220, 120, 80],
                muted,
                gain_db: 0.0,
                fade_in: Fade::default(),
                fade_out: Fade::default(),
                reverse: false,
                take: Some(take_n),
                linked: false,
                playback_rate: 1.0,
                preserve_pitch: true,
                warp_markers: Vec::new(),
            });
            last_id = Some(id);
        }
        if loop_len > 0 {
            if let Some(active_id) = last_id {
                for c in st.arrangement.clips.iter_mut() {
                    if c.track_id == track_id && c.start_tick == clip_start && c.take.is_some() {
                        c.muted = c.id != active_id;
                    }
                }
            }
        }
    });
}

/// Convertir `RecNote` en `MidiNote`. Final marker `note==0 && vel==0 && dur==0` se ignora.
pub fn rec_note_to_midi(n: &RecNote) -> Option<MidiNote> {
    if n.note == 0 && n.vel == 0 && n.dur == 0 {
        return None;
    }
    if n.note == 0 || n.vel == 0 {
        return None;
    }
    Some(MidiNote {
        tick_start: n.tick,
        tick_dur: n.dur.max(1),
        note: n.note,
        vel: n.vel,
        channel: 0,
        occurrence: 0,
        probability: 1.0,
        muted: false,
        release_vel: 64,
        gain: 1.0,
        pan: 0.0,
        pitch_cents: 0.0,
        timbre: 0.0,
        pressure: 0.0,
    })
}
