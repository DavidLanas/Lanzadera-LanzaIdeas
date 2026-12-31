// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! lanzadera-ui — widgets egui del launcher (Fase 3A).
pub mod arranger;
pub mod bitwig;
pub mod lcd;
pub mod eq_pro_window;
pub mod eq_view;
pub mod icons;
pub mod piano_roll;
pub mod theme;
pub mod view;
pub mod welcome;
pub mod widgets;

pub use piano_roll::PianoRoll;
pub use view::SessionView;
/// Ventanas flotantes de parámetros de plugin (Fase 3H).
pub mod plugin_window;
pub mod echo_delay_editor;
pub mod reverb_editor;
pub mod native_sampler_editor;

// ── Patches Lanzadera ──
pub mod patches;
pub mod sample_editor;
pub mod sample_pieces;
pub mod sample_side;
pub mod sample_timeline;
pub mod roll_ui;
pub mod waveform;
