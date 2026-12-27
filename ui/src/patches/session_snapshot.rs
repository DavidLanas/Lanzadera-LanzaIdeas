// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
use egui::Color32;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ClipStateView {
    #[default]
    Empty,
    Triggered,
    Playing,
    Stopping,
    Recording,
    Overdubbing,
    RecQueued,
}
#[derive(Clone, Debug)]
pub struct ClipSnapshot {
    pub name: String,
    pub color: Color32,
    pub state: ClipStateView,
    pub progress: f32,
    pub loop_bars: u8,
    pub quantize_bars: u8,
    pub peaks: Vec<f32>,
    /// Notas para el dibujo tipo piano roll: (inicio, fin) 0..1 y nota MIDI.
    pub notes: Vec<(f32, f32, u8)>,
    pub follow_icon: Option<&'static str>,
    pub muted: bool,
    pub kind_label: &'static str,
    pub is_groove: bool,
    pub loop_steps_len: u8,
    pub loop_steps_mask: u8,
    pub current_loop_pass: u32,
}
impl Default for ClipSnapshot {
    fn default() -> Self {
        Self {
            name: String::new(),
            color: Color32::TRANSPARENT,
            state: ClipStateView::Empty,
            progress: 0.0,
            loop_bars: 0,
            quantize_bars: 0,
            peaks: Vec::new(),
            notes: Vec::new(),
            follow_icon: None,
            muted: false,
            kind_label: "",
            is_groove: false,
            loop_steps_len: 1,
            loop_steps_mask: 0b1,
            current_loop_pass: 0,
        }
    }
}
#[derive(Clone, Debug)]
pub struct TrackSnapshot {
    pub name: String,
    pub color: Color32,
    pub armed: bool,
    pub muted: bool,
    pub soloed: bool,
    pub meter_level: f32,
    pub clips: Vec<Option<ClipSnapshot>>,
}
#[derive(Clone, Debug, Default)]
pub struct TransportSnapshot {
    pub bar_beat: (u32, u32),
    pub beat_in_bar: u32,
    pub bpm: f64,
    pub quantize_bars: u8,
    pub rec_queued: bool,
    pub metronome: bool,
    pub playing: bool,
}
#[derive(Clone, Debug, Default)]
pub struct GrooveSnapshotRow {
    pub name: String,
    pub clips: Vec<Option<ClipSnapshot>>,
    pub armed: bool,
    pub muted: bool,
    pub soloed: bool,
}

#[derive(Clone, Debug, Default)]
pub struct SessionSnapshot {
    pub tracks: Vec<TrackSnapshot>,
    pub scene_count: usize,
    pub transport: TransportSnapshot,
    pub groove: Option<GrooveSnapshotRow>,
    #[allow(dead_code)]
    pub selected_track: usize,
    #[allow(dead_code)]
    pub selected_scene: usize,
    pub scene_names: Vec<String>,
}
