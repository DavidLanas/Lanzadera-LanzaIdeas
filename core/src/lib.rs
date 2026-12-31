// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! lanzadera-core — modelo de datos puro del clip launcher.
//! Sin audio ni UI: estado, comandos y primitivas de concurrencia
//! (TripleBuffer / Spsc) portadas textualmente de caja-core.

pub mod prefs;
pub mod arrangement;
pub mod arrange_versions;
pub mod audio_state;
pub mod b64;
pub mod clip;
pub mod config;
pub mod control;
pub mod edit;
pub mod groove;
pub mod json;
pub mod loop_steps;
pub mod meter_scale;
pub mod mixer_layout;
pub mod modulation;
pub mod remote;
pub mod echo_delay;
pub mod sampler;
pub mod eq_pro;
pub mod reverb;
pub mod scene;
pub mod schedule;
pub mod session;
pub mod spsc;
pub mod toolbar_layout;
pub mod track;

pub use arrangement::{
    ArrangeClip, Arrangement, ArrangerTool, ArrangerViewState, AutomationLane, AutomationMode,
    AutomationTarget, ClipSource, ClipSourceKind, DockTab, Fade, GridSettings, LoopRegion, Marker,
    Snap, TimeSignature, TrackSourceMode, ARRANGER_MAX_CLIPS,
};
pub use arrange_versions::{ArrangementSlot, ARRANGE_VERSIONS_MAX};
pub use audio_state::{ClipAudioRef, ClipMeta, SessionAudio, TrackAudio};
pub use clip::{Clip, ClipState, FollowAction, LaunchMode, MidiNote, Quantize};
pub use loop_steps::LoopSteps;
pub use control::{ControlCmd, SCENE_CURSOR, TRACK_CURSOR};
pub use modulation::{
    compile_mod_snapshot, compile_patch_rt, compile_track_patch_rt, AdsrParams, GrooveModTarget,
    MixerModTarget, ModCmd, ModCurve, ModMacroRt, ModParamBaseRt, ModPatch, ModRouting,
    ModSnapshotRt, ModSource, ModSourceKind, ModSourceParams, ModTarget, ModWave,
};
pub use remote::{
    DeviceRef, DeviceRemoteControls, MacroMapping, MacroSlot, MidiLearnBinding, ParamTarget,
    RemoteCmd, RemoteControlPage, RemoteParamUpdate,
};
pub use sampler::{
    is_native_sampler_path, DelaySync, LayerMode, RhodesSamplerState, SamplerAudio,
    NATIVE_SAMPLER_PATH,
};
pub use echo_delay::{EchoDelayAudio, EchoDelayState};
pub use reverb::{NativeReverbState, ReverbAudio, ReverbStyle, PredelaySync};
pub use scene::Scene;
pub use schedule::TripleBuffer;
pub use session::{
    fx_return_label, SessionState, FORMAT_VERSION, FX_RETURN_CHORUS, FX_RETURN_DELAY,
    FX_RETURN_DRIVE, FX_RETURN_OFF, FX_RETURN_REVERB,
};
pub use spsc::Spsc;
pub use track::{plugin_stem, PluginKind, PluginSlot, Track, TrackKind};

pub use meter_scale::{
    db_to_gain, db_to_norm, format_db_mark, gain_to_db, is_major_mark, norm_to_db,
    scale_marks_detailed, scale_marks_for_law, MeterScaleLaw, DB_MAX as METER_DB_MAX,
    DB_MIN as METER_DB_MIN, SCALE_MARKS_DETAILED as METER_SCALE_MARKS_DETAILED,
    SCALE_MARKS_PRIORITY as METER_SCALE_MARKS_PRIORITY,
};
pub use mixer_layout::{MixerLayout, MixerLayoutSpec, ALL_MIXER_LAYOUTS};

pub use toolbar_layout::{
    clamp_scale, effective_icon_size, extra_gap, fit, widths_for_groups, Entry as ToolbarEntry,
    Group as ToolbarGroup, IconSize as ToolbarIconSize, Layout as ToolbarLayout,
    ALL_GROUPS as TOOLBAR_GROUPS, GROUP_COUNT as TOOLBAR_GROUP_COUNT,
    UI_SCALES as TOOLBAR_UI_SCALES, WIDE_WINDOW_PX as TOOLBAR_WIDE_WINDOW_PX,
};

pub const MAX_TRACKS: usize = 32;
pub const MAX_SCENES: usize = 32;
pub const MAX_CLIPS_PER_TRACK: usize = MAX_SCENES; // columna = escena
pub const PPQ: u32 = 480; // mismos 480 PPQ que caja-core
pub const TICKS_PER_BAR: u64 = (PPQ as u64) * 4; // compás 4/4 (Fase 2: compases variables)
