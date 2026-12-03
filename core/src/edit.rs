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
        ArrangeEdit::DuplicateClip {
            id,
            dx_ticks,
            n,
            linked,
        } => duplicate_clip(st, id, dx_ticks, n, linked),
        ArrangeEdit::SplitClip { id, at_tick } => split_clip(st, id, at_tick),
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
