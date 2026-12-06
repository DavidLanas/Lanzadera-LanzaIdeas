// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! Comandos de edición del arranger.
//!
//! En M0-M1 el historial global sigue usando snapshots JSON de `SessionState`
//! (incluye launcher + arranger). Estos comandos tipados son la base para
//! coalescing y deshacer/rehacer sin volcar todo el proyecto; se aplican sobre
//! `SessionState` preservando invariantes.

use crate::arrangement::{ArrangeClip, LoopRegion, Marker, TrackSourceMode};
use crate::SessionState;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum ArrangeEdit {
    AddClip {
        clip: ArrangeClip,
    },
    RemoveClip {
        id: u64,
    },
    MoveClip {
        id: u64,
        track_id: u64,
        start_tick: u64,
    },
    ResizeClip {
        id: u64,
        start_tick: u64,
        length_tick: u64,
    },
    SetClipContentOffset {
        id: u64,
        content_offset_tick: u64,
    },
    SetClipLoop {
        id: u64,
        loop_start_tick: u64,
        loop_length_tick: u64,
        loop_count: u32,
    },
    SetClipMuted {
        id: u64,
        muted: bool,
    },
    SetClipGain {
        id: u64,
        gain_db: f32,
    },
    SetClipReverse {
        id: u64,
        reverse: bool,
    },
    SetClipFadeIn {
        id: u64,
        length_tick: u64,
    },
    SetClipFadeOut {
        id: u64,
        length_tick: u64,
    },
    /// `n` copias independientes a `dx_ticks` una tras otra; `linked` comparte source_id.
    DuplicateClip {
        id: u64,
        dx_ticks: u64,
        n: u32,
        linked: bool,
    },
    /// Split en `at_tick` absoluto; crea segundo clip. Non-destructive sobre source.
    SplitClip {
        id: u64,
        at_tick: u64,
    },
    /// Unir clips seleccionados en un clip MIDI (source independiente).
    JoinClips {
        ids: Vec<u64>,
    },
    /// Cuantizar notas MIDI del clip (`grid` ticks; `amount` 0..1).
    QuantizeClip {
        id: u64,
        grid: u64,
        amount: f32,
    },
    /// Transponer notas MIDI (`semitones`, 0..127 clamp).
    TransposeClip {
        id: u64,
        semitones: i32,
    },
    /// Legato: extender nota hasta la siguiente del mismo canal.
    LegatoClip {
        id: u64,
    },
    // ── M5 automatización ──
    /// Pista: `track_id`; `track_lane=true` usa `Track.automation`, si no `ClipSource.automation` + `clip_id`.
    AddAutomationLane {
        track_id: u64,
        target: crate::AutomationTarget,
        track_lane: bool,
        clip_id: Option<u64>,
    },
    RemoveAutomationLane {
        track_id: u64,
        lane_index: usize,
        track_lane: bool,
        clip_id: Option<u64>,
    },
    SetAutomationMode {
        track_id: u64,
        lane_index: usize,
        mode: crate::AutomationMode,
        track_lane: bool,
        clip_id: Option<u64>,
    },
    AddAutomationPoint {
        track_id: u64,
        lane_index: usize,
        tick: u64,
        value: f32,
        curve: crate::arrangement::Curve,
        track_lane: bool,
        clip_id: Option<u64>,
    },
    RemoveAutomationPoint {
        track_id: u64,
        lane_index: usize,
        tick: u64,
        track_lane: bool,
        clip_id: Option<u64>,
    },
    ClearAutomationPoints {
        track_id: u64,
        lane_index: usize,
        track_lane: bool,
        clip_id: Option<u64>,
    },
    InsertTime {
        at_tick: u64,
        len_tick: u64,
    },
    DeleteTime {
        at_tick: u64,
        len_tick: u64,
    },
    AddMarker {
        marker: Marker,
    },
    RemoveMarker {
        id: u64,
    },
    SetLoopRegion {
        region: LoopRegion,
    },
    SetTrackSourceMode {
        track: usize,
        mode: TrackSourceMode,
    },
    SetTrackHeight {
        track: usize,
        height: f32,
    },
    SetTrackFolded {
        track: usize,
        folded: bool,
    },
    SetTrackGroup {
        track: usize,
        group_id: Option<u64>,
    },
}

pub fn apply_arrange_edit(st: &mut SessionState, cmd: ArrangeEdit) {
    match cmd {
        ArrangeEdit::AddClip { clip } => st.arrangement.add_clip(clip),
        ArrangeEdit::RemoveClip { id } => {
            st.arrangement.remove_clip(id);
        }
        ArrangeEdit::MoveClip {
            id,
            track_id,
            start_tick,
        } => {
            st.arrangement.move_clip(id, track_id, start_tick);
        }
        ArrangeEdit::ResizeClip {
            id,
            start_tick,
            length_tick,
        } => {
            if let Some(c) = st.arrangement.clip_mut(id) {
                c.start_tick = start_tick;
                c.length_tick = length_tick.max(1);
            }
        }
        ArrangeEdit::SetClipContentOffset {
            id,
            content_offset_tick,
        } => {
            if let Some(c) = st.arrangement.clip_mut(id) {
                c.content_offset_tick = content_offset_tick;
            }
        }
        ArrangeEdit::SetClipLoop {
            id,
            loop_start_tick,
            loop_length_tick,
            loop_count,
        } => {
            if let Some(c) = st.arrangement.clip_mut(id) {
                c.loop_start_tick = loop_start_tick;
                c.loop_length_tick = loop_length_tick.max(1);
                c.loop_count = loop_count;
            }
        }
        ArrangeEdit::SetClipMuted { id, muted } => {
            if let Some(c) = st.arrangement.clip_mut(id) {
                c.muted = muted;
            }
        }
        ArrangeEdit::SetClipGain { id, gain_db } => {
            if let Some(c) = st.arrangement.clip_mut(id) {
                c.gain_db = gain_db;
            }
        }
        ArrangeEdit::SetClipReverse { id, reverse } => {
            if let Some(c) = st.arrangement.clip_mut(id) {
                c.reverse = reverse;
            }
        }
        ArrangeEdit::SetClipFadeIn { id, length_tick } => {
            if let Some(c) = st.arrangement.clip_mut(id) {
                c.fade_in.length_tick = length_tick.min(c.length_tick);
            }
        }
        ArrangeEdit::SetClipFadeOut { id, length_tick } => {
            if let Some(c) = st.arrangement.clip_mut(id) {
                c.fade_out.length_tick = length_tick.min(c.length_tick);
            }
        }
        ArrangeEdit::DuplicateClip {
            id,
            dx_ticks,
            n,
            linked,
        } => duplicate_clip(st, id, dx_ticks, n, linked),
        ArrangeEdit::SplitClip { id, at_tick } => split_clip(st, id, at_tick),
        ArrangeEdit::JoinClips { ids } => join_clips(st, ids),
        ArrangeEdit::QuantizeClip { id, grid, amount } => quantize_clip(st, id, grid, amount),
        ArrangeEdit::TransposeClip { id, semitones } => transpose_clip(st, id, semitones),
        ArrangeEdit::LegatoClip { id } => legato_clip(st, id),
        ArrangeEdit::AddAutomationLane {
            track_id,
            target,
            track_lane,
            clip_id,
        } => add_automation_lane(st, track_id, target, track_lane, clip_id),
        ArrangeEdit::RemoveAutomationLane {
            track_id,
            lane_index,
            track_lane,
            clip_id,
        } => remove_automation_lane(st, track_id, lane_index, track_lane, clip_id),
        ArrangeEdit::SetAutomationMode {
            track_id,
            lane_index,
            mode,
            track_lane,
            clip_id,
        } => set_automation_mode(st, track_id, lane_index, mode, track_lane, clip_id),
        ArrangeEdit::AddAutomationPoint {
            track_id,
            lane_index,
            tick,
            value,
            curve,
            track_lane,
            clip_id,
        } => add_automation_point(
            st, track_id, lane_index, tick, value, curve, track_lane, clip_id,
        ),
        ArrangeEdit::RemoveAutomationPoint {
            track_id,
            lane_index,
            tick,
            track_lane,
            clip_id,
        } => remove_automation_point(st, track_id, lane_index, tick, track_lane, clip_id),
        ArrangeEdit::ClearAutomationPoints {
            track_id,
            lane_index,
            track_lane,
            clip_id,
        } => clear_automation_points(st, track_id, lane_index, track_lane, clip_id),
        ArrangeEdit::InsertTime { at_tick, len_tick } => st.insert_time(at_tick, len_tick),
        ArrangeEdit::DeleteTime { at_tick, len_tick } => st.delete_time(at_tick, len_tick),
        ArrangeEdit::AddMarker { marker } => st.arrangement.markers.push(marker),
        ArrangeEdit::RemoveMarker { id } => st.arrangement.markers.retain(|m| m.id != id),
        ArrangeEdit::SetLoopRegion { region } => st.arrangement.loop_region = region,
        ArrangeEdit::SetTrackSourceMode { track, mode } => {
            if let Some(tr) = st.tracks.get_mut(track) {
                tr.source_mode = mode;
            }
        }
        ArrangeEdit::SetTrackHeight { track, height } => {
            if let Some(tr) = st.tracks.get_mut(track) {
                tr.height = height.max(0.0);
            }
        }
        ArrangeEdit::SetTrackFolded { track, folded } => {
            if let Some(tr) = st.tracks.get_mut(track) {
                tr.folded = folded;
            }
        }
        ArrangeEdit::SetTrackGroup { track, group_id } => {
            if let Some(tr) = st.tracks.get_mut(track) {
                tr.group_id = group_id;
            }
        }
    }
}

fn duplicate_clip(st: &mut SessionState, id: u64, dx_ticks: u64, n: u32, linked: bool) {
    let Some(orig) = st.arrangement.clip(id).cloned() else {
        return;
    };
    let n = n.clamp(1, 64);
    let dx = dx_ticks.max(1);
    let base_source = orig.source_id;
    for k in 1..=n {
        let new_id = st.arrangement.alloc_id();
        let source_id = if linked {
            base_source
        } else {
            // Copia independiente: clonar source.
            let new_src_id = st.arrangement.alloc_id();
            if let Some(src) = st.arrangement.source(base_source).cloned() {
                let mut src = src;
                src.id = new_src_id;
                st.arrangement.sources.push(src);
            }
            new_src_id
        };
        let mut c = orig.clone();
        c.id = new_id;
        c.source_id = source_id;
        c.start_tick = orig.start_tick.saturating_add(dx.saturating_mul(k as u64));
        c.linked = linked;
        st.arrangement.add_clip(c);
    }
}

fn split_clip(st: &mut SessionState, id: u64, at_tick: u64) {
    let Some(orig) = st.arrangement.clip(id).cloned() else {
        return;
    };
    if at_tick <= orig.start_tick {
        return;
    }
    let end = orig.start_tick.saturating_add(orig.length_tick);
    if at_tick >= end {
        return;
    }
    let left_len = at_tick - orig.start_tick;
    let right_len = end - at_tick;
    let left_offset = orig.content_offset_tick;
    let right_offset = orig.content_offset_tick.saturating_add(left_len);
    // Izquierda acortada.
    if let Some(c) = st.arrangement.clip_mut(id) {
        c.length_tick = left_len;
    }
    let new_id = st.arrangement.alloc_id();
    let mut right = orig.clone();
    right.id = new_id;
    right.start_tick = at_tick;
    right.length_tick = right_len;
    right.content_offset_tick = right_offset;
    let _ = left_offset; // content_offset del clip izquierdo no cambia
    st.arrangement.add_clip(right);
}

fn join_clips(st: &mut SessionState, ids: Vec<u64>) {
    if ids.len() < 2 {
        return;
    }
    let mut clips: Vec<crate::ArrangeClip> = ids
        .iter()
        .filter_map(|id| st.arrangement.clip(*id).cloned())
        .collect();
    if clips.len() < 2 {
        return;
    }
    // Solo unir en la misma pista; cross-track no.
    let track_id = clips[0].track_id;
    if clips.iter().any(|c| c.track_id != track_id) {
        return;
    }
    clips.sort_by_key(|c| c.start_tick);
    let start = clips.iter().map(|c| c.start_tick).min().unwrap_or(0);
    let end = clips
        .iter()
        .map(|c| c.start_tick + c.length_tick)
        .max()
        .unwrap_or(start + 1);
    let mut notes = Vec::new();
    for c in &clips {
        // Unir MIDI no destructivo: copia notas con offset al inicio del clip.
        if let Some(src) = st.arrangement.source(c.source_id) {
            if let crate::ClipSourceKind::Midi {
                notes: src_notes, ..
            } = &src.kind
            {
                for n in src_notes {
                    let mut n = *n;
                    n.tick_start = n
                        .tick_start
                        .saturating_add(c.start_tick.saturating_sub(start) as u32);
                    notes.push(n);
                }
            }
        }
    }
    notes.sort_by_key(|n| (n.tick_start, n.note, n.channel));
    let name = clips[0].name.clone();
    let color = clips[0].color;
    let src_len = (end - start).max(1);
    let new_src = crate::ClipSource {
        id: st.arrangement.alloc_id(),
        kind: crate::ClipSourceKind::Midi {
            notes,
            length_tick: src_len,
        },
        automation: vec![],
    };
    let new_id = st.arrangement.alloc_id();
    // Eliminar originales y crear unido.
    for c in &clips {
        st.arrangement.remove_clip(c.id);
    }
    let src_id = new_src.id;
    st.arrangement.sources.push(new_src);
    st.arrangement.add_clip(crate::ArrangeClip {
        id: new_id,
        track_id,
        source_id: src_id,
        start_tick: start,
        length_tick: src_len,
        content_offset_tick: 0,
        loop_start_tick: 0,
        loop_length_tick: src_len,
        loop_count: 0,
        name,
        color,
        muted: false,
        gain_db: 0.0,
        fade_in: crate::Fade::default(),
        fade_out: crate::Fade::default(),
        reverse: false,
        take: None,
        linked: false,
        playback_rate: 1.0,
        preserve_pitch: true,
        warp_markers: Vec::new(),
    });
}

fn source_notes_mut(st: &mut SessionState, clip_id: u64) -> Option<&mut Vec<crate::MidiNote>> {
    let source_id = st.arrangement.clip(clip_id)?.source_id;
    let src = st.arrangement.source_mut(source_id)?;
    match &mut src.kind {
        crate::ClipSourceKind::Midi { notes, .. } => Some(notes),
        _ => None,
    }
}

fn snap_tick_round(tick: u32, grid: u64) -> u32 {
    let g = grid.max(1) as u32;
    ((tick + g / 2) / g) * g
}

fn quantize_clip(st: &mut SessionState, id: u64, grid: u64, amount: f32) {
    let amount = amount.clamp(0.0, 1.0);
    let grid = grid.max(1);
    let Some(notes) = source_notes_mut(st, id) else {
        return;
    };
    for n in notes.iter_mut() {
        let target = snap_tick_round(n.tick_start, grid);
        n.tick_start =
            (n.tick_start as f32 + (target as f32 - n.tick_start as f32) * amount).max(0.0) as u32;
        let end = n.tick_start + n.tick_dur;
        let target_end = snap_tick_round(end, grid).max(n.tick_start + 1);
        n.tick_dur =
            (n.tick_dur as f32 + (target_end as f32 - end as f32) * amount).max(1.0) as u32;
    }
}

fn transpose_clip(st: &mut SessionState, id: u64, semitones: i32) {
    let Some(notes) = source_notes_mut(st, id) else {
        return;
    };
    for n in notes.iter_mut() {
        n.note = (n.note as i32 + semitones).clamp(0, 127) as u8;
    }
}

fn legato_clip(st: &mut SessionState, id: u64) {
    let Some(notes) = source_notes_mut(st, id) else {
        return;
    };
    notes.sort_by_key(|n| (n.tick_start, n.note, n.channel));
    let len = notes.len();
    for i in 0..len {
        let next_start = notes
            .iter()
            .skip(i + 1)
            .find(|m| m.channel == notes[i].channel)
            .map(|m| m.tick_start);
        if let Some(ns) = next_start {
            if ns > notes[i].tick_start {
                notes[i].tick_dur = (ns - notes[i].tick_start).max(1);
            }
        }
    }
}

fn lane_source_id(
    st: &SessionState,
    track_lane: bool,
    clip_id: Option<u64>,
    track_id: u64,
) -> Option<u64> {
    let _ = track_id;
    if track_lane {
        None
    } else {
        clip_id.and_then(|id| st.arrangement.clip(id).map(|c| c.source_id))
    }
}

fn with_lanes<F: FnOnce(&mut Vec<crate::AutomationLane>)>(
    st: &mut SessionState,
    track_id: u64,
    track_lane: bool,
    clip_id: Option<u64>,
    f: F,
) {
    if track_lane {
        if let Some(tr) = st.tracks.iter_mut().find(|t| t.id == track_id) {
            f(&mut tr.automation);
        }
    } else {
        let source_id = lane_source_id(st, track_lane, clip_id, track_id);
        if let Some(sid) = source_id {
            if let Some(src) = st.arrangement.source_mut(sid) {
                f(&mut src.automation);
            }
        }
    }
}

fn add_automation_lane(
    st: &mut SessionState,
    track_id: u64,
    target: crate::AutomationTarget,
    track_lane: bool,
    clip_id: Option<u64>,
) {
    with_lanes(st, track_id, track_lane, clip_id, |lanes| {
        lanes.push(crate::AutomationLane::new(target))
    });
}

fn remove_automation_lane(
    st: &mut SessionState,
    track_id: u64,
    lane_index: usize,
    track_lane: bool,
    clip_id: Option<u64>,
) {
    with_lanes(st, track_id, track_lane, clip_id, |lanes| {
        if lane_index < lanes.len() {
            lanes.remove(lane_index);
        }
    });
}

fn set_automation_mode(
    st: &mut SessionState,
    track_id: u64,
    lane_index: usize,
    mode: crate::AutomationMode,
    track_lane: bool,
    clip_id: Option<u64>,
) {
    with_lanes(st, track_id, track_lane, clip_id, |lanes| {
        if let Some(l) = lanes.get_mut(lane_index) {
            l.mode = mode;
            l.touching = false;
            if !matches!(mode, crate::AutomationMode::Latch) {
                l.latch_active = false;
            }
        }
    });
}

fn add_automation_point(
    st: &mut SessionState,
    track_id: u64,
    lane_index: usize,
    tick: u64,
    value: f32,
    curve: crate::arrangement::Curve,
    track_lane: bool,
    clip_id: Option<u64>,
) {
    with_lanes(st, track_id, track_lane, clip_id, |lanes| {
        if let Some(l) = lanes.get_mut(lane_index) {
            l.points.retain(|p| p.tick != tick);
            l.points
                .push(crate::arrangement::AutomationPoint { tick, value, curve });
            l.points.sort_by_key(|p| p.tick);
        }
    });
}

fn remove_automation_point(
    st: &mut SessionState,
    track_id: u64,
    lane_index: usize,
    tick: u64,
    track_lane: bool,
    clip_id: Option<u64>,
) {
    with_lanes(st, track_id, track_lane, clip_id, |lanes| {
        if let Some(l) = lanes.get_mut(lane_index) {
            l.points.retain(|p| p.tick != tick);
        }
    });
}

fn clear_automation_points(
    st: &mut SessionState,
    track_id: u64,
    lane_index: usize,
    track_lane: bool,
    clip_id: Option<u64>,
) {
    with_lanes(st, track_id, track_lane, clip_id, |lanes| {
        if let Some(l) = lanes.get_mut(lane_index) {
            l.points.clear();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arrangement::{ClipSource, ClipSourceKind, Fade};

    fn clip(id: u64, track: u64, start: u64, len: u64) -> ArrangeClip {
        ArrangeClip {
            id,
            track_id: track,
            source_id: 1,
            start_tick: start,
            length_tick: len,
            content_offset_tick: 0,
            loop_start_tick: 0,
            loop_length_tick: len.max(1),
            loop_count: 0,
            name: format!("c{id}"),
            color: [1, 2, 3],
            muted: false,
            gain_db: 0.0,
            fade_in: Fade::default(),
            fade_out: Fade::default(),
            reverse: false,
            take: None,
            linked: false,
            playback_rate: 1.0,
            preserve_pitch: true,
            warp_markers: Vec::new(),
        }
    }

    #[test]
    fn duplicate_independiente_y_linked() {
        let mut st = SessionState::default();
        st.arrangement.sources.push(ClipSource {
            id: 1,
            kind: ClipSourceKind::Midi {
                notes: vec![],
                length_tick: 1920,
            },
            automation: vec![],
        });
        st.arrangement.add_clip(clip(10, 1, 0, 480));
        apply_arrange_edit(
            &mut st,
            ArrangeEdit::DuplicateClip {
                id: 10,
                dx_ticks: 480,
                n: 2,
                linked: false,
            },
        );
        assert_eq!(st.arrangement.clips.len(), 3);
        let sources = st.arrangement.sources.len();
        assert!(sources >= 3);
        apply_arrange_edit(
            &mut st,
            ArrangeEdit::DuplicateClip {
                id: 10,
                dx_ticks: 480,
                n: 1,
                linked: true,
            },
        );
        assert_eq!(st.arrangement.clips.len(), 4);
    }

    #[test]
    fn split_clip_crea_dos_y_conserva_source() {
        let mut st = SessionState::default();
        st.arrangement.add_clip(clip(10, 1, 0, 1920));
        apply_arrange_edit(
            &mut st,
            ArrangeEdit::SplitClip {
                id: 10,
                at_tick: 960,
            },
        );
        assert_eq!(st.arrangement.clips.len(), 2);
        let a = st.arrangement.clip(10).unwrap();
        assert_eq!(a.length_tick, 960);
        let b = st.arrangement.clips.iter().find(|c| c.id != 10).unwrap();
        assert_eq!(b.start_tick, 960);
        assert_eq!(b.length_tick, 960);
        assert_eq!(b.content_offset_tick, 960);
        assert_eq!(a.source_id, b.source_id);
    }
}
