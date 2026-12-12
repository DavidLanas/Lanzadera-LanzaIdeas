// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! Tokens visuales del Clip Launch / grid.
//! Deriva de `theme::T` para mantener una sola fuente de verdad.
use crate::theme::theme;
use egui::Color32;

// Grid / surfaces
#[allow(non_snake_case)]
pub fn GRID_LINE() -> Color32 { theme().border }
#[allow(non_snake_case)]
pub fn TRACK_HEADER_BG() -> Color32 { theme().strip_bg }
#[allow(non_snake_case)]
pub fn SCENE_COL_BG() -> Color32 { theme().transport_bg }
#[allow(non_snake_case)]
pub fn CLIP_BORDER() -> Color32 { theme().border_strong }

// Meters / progress
#[allow(non_snake_case)]
pub fn METER_BG() -> Color32 { theme().fader_track }
#[allow(non_snake_case)]
pub fn METER_FILL() -> Color32 { theme().state_play }
#[allow(non_snake_case)]
pub fn PROGRESS_FILL() -> Color32 { theme().state_play }

// Clip background states — semántica preservada
#[allow(non_snake_case)]
pub fn CLIP_BG_PLAYING() -> Color32 { Color32::from_rgb(42, 78, 52) }
#[allow(non_snake_case)]
pub fn CLIP_BG_TRIGGERED() -> Color32 { Color32::from_rgb(82, 74, 34) }
#[allow(non_snake_case)]
pub fn CLIP_BG_RECORDING() -> Color32 { Color32::from_rgb(110, 42, 42) }
#[allow(non_snake_case)]
pub fn CLIP_BG_STOPPED() -> Color32 { theme().panel_raised }

// Text / semantic
#[allow(non_snake_case)]
pub fn BADGE_TEXT() -> Color32 { theme().text_secondary }
#[allow(non_snake_case)]
pub fn TEXT_COLOR() -> Color32 { theme().text_primary }
#[allow(non_snake_case)]
pub fn RED() -> Color32 { theme().state_rec }
#[allow(non_snake_case)]
pub fn GRAY() -> Color32 { theme().text_disabled }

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
