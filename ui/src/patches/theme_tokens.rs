// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! Tokens visuales del Clip Launch / grid.
//! Deriva de `theme::T` para mantener una sola fuente de verdad.
use crate::theme::T;
use egui::Color32;

// Grid / surfaces
pub const GRID_LINE: Color32 = T.border;
pub const TRACK_HEADER_BG: Color32 = T.strip_bg;
pub const SCENE_COL_BG: Color32 = T.transport_bg;
pub const CLIP_BORDER: Color32 = T.border_strong;

// Meters / progress
pub const METER_BG: Color32 = T.fader_track;
pub const METER_FILL: Color32 = T.state_play;
pub const PROGRESS_FILL: Color32 = T.state_play;

// Clip background states — semántica preservada
pub const CLIP_BG_PLAYING: Color32 = Color32::from_rgb(42, 78, 52);
pub const CLIP_BG_TRIGGERED: Color32 = Color32::from_rgb(82, 74, 34);
pub const CLIP_BG_RECORDING: Color32 = Color32::from_rgb(110, 42, 42);
pub const CLIP_BG_STOPPED: Color32 = T.panel_raised;

// Text / semantic
pub const BADGE_TEXT: Color32 = T.text_secondary;
pub const TEXT_COLOR: Color32 = T.text_primary;
pub const RED: Color32 = T.state_rec;
pub const GRAY: Color32 = T.text_disabled;

// Layout (unchanged)
pub const HEADER_H: f32 = 48.0;
pub const MIN_CELL_W: f32 = 100.0;
pub const MAX_CELL_W: f32 = 200.0;
pub const MIN_CELL_H: f32 = 40.0;
pub const MAX_CELL_H: f32 = 80.0;
pub const TRACK_HEADER_W: f32 = 160.0;
pub const FONT_SMALL: f32 = 10.0;
pub const FONT_BASE: f32 = 11.0;
pub const FONT_MEDIUM: f32 = 12.0;
pub const FONT_LARGE: f32 = 14.0;
