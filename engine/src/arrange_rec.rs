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
        let take = if loop_takes {
            let t = st.arrangement.record_state.next_take.max(1);
            st.arrangement.record_state.next_take = t + 1;
            Some(t as u64)
        } else {
            None
        };
        st.arrangement.add_clip(lanzadera_core::ArrangeClip {
            id,
            track_id,
            source_id: src_id,
            start_tick: clip_start,
            length_tick: length,
            content_offset_tick: 0,
            loop_start_tick: 0,
            loop_length_tick: length,
            loop_count: 0,
            name: format!("Rec {}", id),
            color: [220, 80, 80],
            muted: false,
            gain_db: 0.0,
            fade_in: Fade::default(),
            fade_out: Fade::default(),
            reverse: false,
            take,
            linked: false,
            playback_rate: 1.0,
            preserve_pitch: true,
            warp_markers: Vec::new(),
        });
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
