// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! lanzadera-core — modelo de datos puro del clip launcher.
//! Sin audio ni UI: estado, comandos y primitivas de concurrencia
//! (TripleBuffer / Spsc) portadas textualmente de caja-core.

pub mod clip;
pub mod track;
pub mod arrangement;
pub mod edit;
pub mod scene;
pub mod b64;
pub mod config;
pub mod session;
pub mod audio_state;
pub mod control;
pub mod remote;
pub mod modulation;
pub mod schedule;
pub mod spsc;
pub mod json;

pub use clip::{Clip, ClipState, FollowAction, LaunchMode, MidiNote, Quantize};
pub use track::{PluginKind, PluginSlot, Track, TrackKind};
pub use arrangement::{ArrangeClip, Arrangement, ArrangerTool, ArrangerViewState, AutomationLane, AutomationMode, AutomationTarget, ClipSource, ClipSourceKind, DockTab, Fade, GridSettings, LoopRegion, Marker, Snap, TimeSignature, TrackSourceMode, ARRANGER_MAX_CLIPS};
pub use scene::Scene;
pub use session::{fx_return_label, SessionState, FORMAT_VERSION, FX_RETURN_CHORUS, FX_RETURN_DELAY, FX_RETURN_DRIVE, FX_RETURN_OFF, FX_RETURN_REVERB};
pub use audio_state::{ClipAudioRef, ClipMeta, SessionAudio, TrackAudio};
pub use control::{ControlCmd, SCENE_CURSOR, TRACK_CURSOR};
pub use remote::{DeviceRef, DeviceRemoteControls, MacroMapping, MacroSlot, MidiLearnBinding, ParamTarget, RemoteCmd, RemoteControlPage, RemoteParamUpdate};
pub use modulation::{compile_mod_snapshot, compile_patch_rt, compile_track_patch_rt, AdsrParams, GrooveModTarget, ModCmd, ModCurve, ModMacroRt, ModParamBaseRt, ModPatch, ModRouting, ModSnapshotRt, ModSource, ModSourceKind, ModSourceParams, ModTarget, ModWave, MixerModTarget};
pub use schedule::TripleBuffer;
pub use spsc::Spsc;

pub const MAX_TRACKS: usize = 32;
pub const MAX_SCENES: usize = 32;
pub const MAX_CLIPS_PER_TRACK: usize = MAX_SCENES; // columna = escena
pub const PPQ: u32 = 480; // mismos 480 PPQ que caja-core
pub const TICKS_PER_BAR: u64 = (PPQ as u64) * 4; // compás 4/4 (Fase 2: compases variables)
