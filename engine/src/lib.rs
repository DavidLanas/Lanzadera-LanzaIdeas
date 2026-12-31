// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! lanzadera-engine — estado compartido, motor de clips, audio I/O, loader,
//! MIDI, sinte interno y EQ (Fase 3A).
pub mod pad_samples;
pub mod arrange_engine;
pub mod arrange_rec;
pub mod audio_input;
pub mod audio_io;
pub mod audio_record;
pub mod capture;
pub mod clap_gui;
#[cfg(feature = "clap")]
pub mod clap_host;
#[cfg(feature = "clap")]
pub mod clap_params;
#[cfg(feature = "clap")]
pub mod clap_services;
pub mod clip_engine;
pub mod echo_delay;
pub mod eq;
pub mod linear_eq;
pub mod fx_return;
pub mod groove_compile;
pub mod loader;
#[cfg(feature = "lv2")]
pub mod lv2_host;
#[cfg(feature = "lv2")]
pub mod lv2_gui;
pub mod midi;
pub mod midi_ctl;
pub mod midi_file;
pub mod modulation_rt;
pub mod native_reverb;
pub mod native_sampler;
pub mod offline;
pub mod param_queue;
pub mod plugin_events;
pub mod plugin_presets;
pub mod plugin_scan;
pub mod rec;
pub mod rt;
pub mod shared;
pub mod state_ctl;
pub mod synth;
pub mod time_stretch;
#[cfg(feature = "clap")]
pub mod xwin;

/// true si el binario se compiló con hosting CLAP (--features clap).
pub const CLAP_ENABLED: bool = cfg!(feature = "clap");
/// true si el binario se compiló con hosting VST3 (--features vst3).
pub const VST3_ENABLED: bool = cfg!(feature = "vst3");
/// true si el binario se compiló con hosting LV2 (--features lv2).
pub const LV2_ENABLED: bool = cfg!(feature = "lv2");
/// Plugins LV2 instalados: (("lv2:<URI>", URI, nombre), rol).
#[cfg(feature = "lv2")]
pub fn lv2_scan_kinds() -> Vec<((String, String, String), lanzadera_core::PluginKind)> {
    lv2_host::scan()
}
#[cfg(not(feature = "lv2"))]
pub fn lv2_scan_kinds() -> Vec<((String, String, String), lanzadera_core::PluginKind)> {
    Vec::new()
}
#[cfg(feature = "vst3")]
pub mod vst3_slot;
#[cfg(feature = "vst3")]
pub fn vst3_scan() -> Vec<vst3_slot::Vst3Ref> {
    vst3_slot::scan()
}
#[cfg(not(feature = "vst3"))]
pub fn vst3_scan() -> Vec<(String, String)> {
    Vec::new()
}
/// Igual que `vst3_scan`, con el rol de cada plugin (Instrumento / Note FX / FX).
#[cfg(feature = "vst3")]
pub fn vst3_scan_kinds() -> Vec<(vst3_slot::Vst3Ref, lanzadera_core::PluginKind)> {
    let snap = plugin_scan::global_snapshot();
    plugin_scan::start_global_scan();
    if !snap.vst3.is_empty() || snap.scanning {
        return snap.vst3;
    }
    // primera vez sin caché: escaneo síncrono (se cachea)
    let fresh = plugin_scan::scan_all_incremental();
    let vst3 = fresh.vst3.clone();
    if let Ok(mut g) = plugin_scan::global_scan().lock() {
        *g = fresh;
    }
    vst3
}
#[cfg(not(feature = "vst3"))]
pub fn vst3_scan_kinds() -> Vec<((String, String), lanzadera_core::PluginKind)> {
    Vec::new()
}

/// Escaneo de plugins CLAP accesible desde la GUI sin importar la feature.
/// Devuelve (ruta, id, nombre). Vacío si el binario no tiene --features clap.
#[cfg(feature = "clap")]
pub fn clap_scan() -> Vec<clap_host::ClapRef> {
    clap_host::scan()
}
#[cfg(not(feature = "clap"))]
pub fn clap_scan() -> Vec<(String, String, String)> {
    Vec::new()
}
/// Carpetas estándar donde se buscan plugins (Preferencias las muestra).
#[cfg(feature = "clap")]
pub fn clap_standard_dirs() -> Vec<std::path::PathBuf> {
    clap_host::standard_dirs()
}
#[cfg(not(feature = "clap"))]
pub fn clap_standard_dirs() -> Vec<std::path::PathBuf> {
    Vec::new()
}
#[cfg(feature = "vst3")]
pub fn vst3_standard_dirs() -> Vec<std::path::PathBuf> {
    vst3_slot::standard_dirs()
}
#[cfg(not(feature = "vst3"))]
pub fn vst3_standard_dirs() -> Vec<std::path::PathBuf> {
    Vec::new()
}

/// Igual que `clap_scan`, con el rol de cada plugin (Instrumento / Note FX / FX).
#[cfg(feature = "clap")]
pub fn clap_scan_kinds() -> Vec<(clap_host::ClapRef, lanzadera_core::PluginKind)> {
    let snap = plugin_scan::global_snapshot();
    plugin_scan::start_global_scan();
    if !snap.clap.is_empty() || snap.scanning {
        return snap.clap;
    }
    let fresh = plugin_scan::scan_all_incremental();
    let clap = fresh.clap.clone();
    if let Ok(mut g) = plugin_scan::global_scan().lock() {
        *g = fresh;
    }
    clap
}
#[cfg(not(feature = "clap"))]
pub fn clap_scan_kinds() -> Vec<((String, String, String), lanzadera_core::PluginKind)> {
    Vec::new()
}

pub use clip_engine::{ClipEngine, ClipEvent};
pub use rt::RtStore;
pub use shared::SessionShared;

pub mod caja_drums;
pub mod groove;
pub mod groove_kit;
pub mod sample_edit;

pub fn plugin_scan_snapshot() -> plugin_scan::ScanSnapshot {
    plugin_scan::global_snapshot()
}
pub fn plugin_scan_start() {
    plugin_scan::start_global_scan();
}
pub fn plugin_scan_blacklist(path: &str, id: &str, reason: &str) {
    plugin_scan::mark_blacklisted(path, id, reason);
}
pub fn plugin_scan_blacklist_items() -> Vec<(String, plugin_scan::BlacklistItem)> {
    plugin_scan::blacklist_items()
}
pub fn plugin_scan_clear_blacklist() {
    plugin_scan::clear_blacklist();
}
pub fn plugin_scan_clear_cache() {
    plugin_scan::clear_cache();
}

pub fn plugin_preset_save(
    format: &str,
    plugin_id: &str,
    name: &str,
    state_b64: &str,
) -> Result<std::path::PathBuf, String> {
    plugin_presets::save_preset(format, plugin_id, name, state_b64)
}
pub fn plugin_preset_list(format: &str, plugin_id: &str) -> Vec<plugin_presets::PluginPreset> {
    plugin_presets::list_presets(format, plugin_id)
}
pub fn plugin_preset_queue_apply(track: usize, kind: u8, slot_index: usize, state_b64: String) {
    plugin_presets::queue_apply(plugin_presets::PendingApply {
        track,
        kind,
        slot_index,
        state_b64,
    });
}
pub fn plugin_preset_take_pending_applies() -> Vec<plugin_presets::PendingApply> {
    plugin_presets::take_pending_applies()
}

pub fn plugin_param_preset_save(
    format: &str,
    plugin_id: &str,
    name: &str,
    params: &[(String, f32)],
) -> Result<std::path::PathBuf, String> {
    plugin_presets::save_param_preset(format, plugin_id, name, params)
}
pub fn plugin_param_preset_list(
    format: &str,
    plugin_id: &str,
) -> Vec<plugin_presets::ParamPreset> {
    plugin_presets::list_param_presets(format, plugin_id)
}
pub fn plugin_param_preset_load(
    path: &std::path::Path,
) -> Result<plugin_presets::ParamPreset, String> {
    plugin_presets::load_param_preset(path)
}

