// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! Pista del launcher: clips + canal de mezcla (estilo consola Vibez).
use crate::modulation::ModPatch;
use crate::remote::DeviceRemoteControls;
use crate::{Clip, MAX_SCENES};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrackKind {
    Instrument,
    Audio,
    Group,
    Return,
    Master,
}

/// Nombre corto de un plugin a partir de su ruta: el archivo sin extensión o,
/// para LV2 (`lv2:<URI>`), el último tramo de la URI.
pub fn plugin_stem(path: &str) -> &str {
    if let Some(uri) = path.strip_prefix("lv2:") {
        let uri = uri.trim_end_matches(['/', '#']);
        return uri.rsplit(['/', '#', ':']).next().unwrap_or(uri);
    }
    std::path::Path::new(path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(path)
}

/// Rol de un plugin según lo que declara (CLAP `features`, VST3 `sub_categories`).
/// `Unknown` = no se pudo saber sin cargarlo; el browser lo muestra en todas las listas.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PluginKind {
    Instrument,
    NoteFx,
    Fx,
    #[default]
    Unknown,
}

impl PluginKind {
    pub fn label(self) -> &'static str {
        match self {
            PluginKind::Instrument => "Instrumento",
            PluginKind::NoteFx => "Note FX",
            PluginKind::Fx => "FX",
            PluginKind::Unknown => "?",
        }
    }
}

fn default_slot_uid() -> u64 {
    0
}

/// Plugin dentro de una cadena de pista (Note FX o FX). Orden de inserción = orden de señal.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PluginSlot {
    /// Identidad estable del slot dentro del proyecto (para remote controls/macros).
    #[serde(default = "default_slot_uid")]
    pub slot_uid: u64,
    pub path: String,
    #[serde(default)]
    pub id: Option<String>,
    /// Estado del plugin (base64). None = parámetros por defecto.
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub bypass: bool,
    /// Fuente de sidechain (índice de pista). None = sin sidechain.
    #[serde(default)]
    pub sidechain_source: Option<u8>,
}

impl PluginSlot {
    pub fn new(slot_uid: u64, path: String) -> Self {
        Self {
            slot_uid,
            path,
            id: None,
            state: None,
            bypass: false,
            sidechain_source: None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Track {
    pub kind: TrackKind,
    pub name: String,
    pub color: [u8; 3],
    // serde soporta arrays hasta 32 elementos: MAX_SCENES = 32 (si sube, migrar a Vec).
    pub clips: [Option<Clip>; MAX_SCENES],
    pub volume: f32, // 0.0–1.0 lineal
    pub pan: f32,    // -1.0..+1.0
    pub mute: bool,
    pub solo: bool,
    pub arm: bool,
    pub eq_low: f32, // -15..+15 dB
    pub eq_mid: f32,
    pub eq_high: f32,
    /// Frecuencia central del mid (Hz). serde(default) = proyectos viejos.
    #[serde(default = "def_eq_mid_f")]
    pub eq_mid_f: f32,
    /// Q de la campana del mid (ProQ-style). Más alto = más estrecho.
    #[serde(default = "def_eq_mid_q")]
    pub eq_mid_q: f32,
    #[serde(default)]
    pub eq_pro: crate::eq_pro::ProEq,
    pub hpf_on: bool,
    pub lpf_on: bool,
    /// Cortes del EQ gráfico (Fase 3). serde(default) = proyectos viejos siguen cargando.
    #[serde(default = "def_hpf_hz")]
    pub hpf_hz: f32,
    #[serde(default = "def_lpf_hz")]
    pub lpf_hz: f32,
    pub sends: [f32; 4],
    /// Nombre del dispositivo de entrada de audio (None = default del sistema).
    /// Usado al armar la pista para grabar loops de instrumentos analógicos.
    #[serde(default)]
    pub input_device: Option<String>,
    /// Ruta del plugin CLAP de la pista (Fase 3B). None = pista sin instrumento.
    #[serde(default)]
    pub plugin_path: Option<String>,
    /// ID concreto del plugin dentro del bundle .clap (Fase 3E).
    #[serde(default)]
    pub plugin_id: Option<String>,
    /// Parámetros del plugin CLAP: (id, nombre, valor 0.0-1.0).
    /// Se actualizan al cargar el plugin y al cambiar valores desde el KeyLab.
    #[serde(default)]
    pub plugin_params: Vec<(String, String, f32)>,
    /// Estado del sampler nativo Rhodes (carpeta + parámetros). Solo se usa
    /// cuando `plugin_path == Some(NATIVE_SAMPLER_PATH)`.
    #[serde(default)]
    pub sampler: crate::sampler::RhodesSamplerState,
    /// Note FX de la pista (plugin que transforma notas antes del instrumento).
    /// Paso 1: se elige y se guarda en el proyecto; el procesado llega en el paso 2.
    #[serde(default)]
    pub note_fx_path: Option<String>,
    #[serde(default)]
    pub note_fx_id: Option<String>,
    /// FX de audio de la pista (insert después del instrumento / entrada).
    #[serde(default)]
    pub fx_path: Option<String>,
    #[serde(default)]
    pub fx_id: Option<String>,
    /// Estado interno de cada plugin (base64): parámetros, presets, lo que el plugin guarde.
    /// Se captura al guardar el proyecto y antes de reiniciar el audio.
    #[serde(default)]
    pub plugin_state: Option<String>,
    #[serde(default)]
    pub note_fx_state: Option<String>,
    #[serde(default)]
    pub fx_state: Option<String>,
    /// Cadena Note FX (antes del instrumento) y cadena FX (después de todo).
    #[serde(default)]
    pub note_fx_chain: Vec<PluginSlot>,
    #[serde(default)]
    pub fx_chain: Vec<PluginSlot>,
    /// Remote controls / macro pages por dispositivo de esta pista.
    #[serde(default)]
    pub remote_controls: DeviceRemoteControls,
    /// Parche de modulación de esta pista (fuentes + rutas).
    #[serde(default)]
    pub modulation: ModPatch,
    /// Suma L+R en ambos lados (para una entrada mono grabada en un solo canal).
    #[serde(default)]
    pub mono: bool,
    /// Canal de entrada (0-based) que alimenta esta pista: 0 = Entrada 1.
    #[serde(default)]
    pub input_channel: u8,

    // FX nativos por pista (inspector)
    #[serde(default)]
    pub delay_on: bool,
    #[serde(default = "def_delay_mix")]
    pub delay_mix: f32,
    #[serde(default = "def_delay_time_ms")]
    pub delay_time_ms: f32,
    #[serde(default = "def_delay_feedback")]
    pub delay_feedback: f32,

    /// Delay nativo Echo (completo). Fuente de verdad para el nuevo delay.
    #[serde(default)]
    pub echo_delay: crate::echo_delay::EchoDelayState,
    #[serde(default)]
    pub reverb_on: bool,
    #[serde(default = "def_reverb_mix")]
    pub reverb_mix: f32,
    #[serde(default = "def_reverb_size")]
    pub reverb_size: f32,
    #[serde(default = "def_reverb_damp")]
    pub reverb_damp: f32,

    /// Reverb nativa (nueva). Fuente de verdad.
    #[serde(default)]
    pub reverb: crate::reverb::NativeReverbState,
    // ── Arranger (formato v4; serde default = proyectos antiguos) ──
    /// Identidad estable de pista para clips de arranger/routing, independiente del índice.
    #[serde(default)]
    pub id: u64,
    /// Altura de la pista en el arranger (px). 0 = usar global.
    #[serde(default)]
    pub height: f32,
    /// Pista plegada en el arranger.
    #[serde(default)]
    pub folded: bool,
    /// Grupo al que pertenece (carpeta) o bus `TrackKind::Group` destino. None = sin grupo.
    #[serde(default)]
    pub group_id: Option<u64>,
    /// Quién manda en esta pista: launcher o arranger.
    #[serde(default)]
    pub source_mode: crate::arrangement::TrackSourceMode,
    /// Automatización de timeline por pista.
    #[serde(default)]
    pub automation: Vec<crate::arrangement::AutomationLane>,
    /// Configuración de grabación en arranger por pista.
    #[serde(default)]
    pub record: crate::arrangement::TrackRecordSettings,
    /// Offset de latencia de entrada en samples (compensación; negativo = mover antes).
    #[serde(default)]
    pub latency_offset_samples: i32,
    /// Routing de salida a pista `Group` (None = master/return por defecto). Implementación M7.
    #[serde(default)]
    pub output: Option<u64>,
}


fn def_delay_mix() -> f32 { 0.25 }
fn def_delay_time_ms() -> f32 { 380.0 }
fn def_delay_feedback() -> f32 { 0.35 }
fn def_reverb_mix() -> f32 { 0.20 }
fn def_reverb_size() -> f32 { 0.70 }
fn def_reverb_damp() -> f32 { 0.35 }
fn def_hpf_hz() -> f32 {
    20.0
}
fn def_lpf_hz() -> f32 {
    20000.0
}
fn def_eq_mid_f() -> f32 {
    1000.0
}
fn def_eq_mid_q() -> f32 {
    0.7
}

impl Default for Track {
    fn default() -> Self {
        Track {
            kind: TrackKind::Instrument,
            name: String::new(),
            color: [90, 160, 220],
            clips: std::array::from_fn(|_| None),
            volume: 0.8,
            pan: 0.0,
            mute: false,
            solo: false,
            arm: false,
            eq_low: 0.0,
            eq_mid: 0.0,
            eq_high: 0.0,
            eq_mid_f: 1000.0,
            eq_mid_q: 0.7,
            eq_pro: Default::default(),
            hpf_on: false,
            lpf_on: false,
            hpf_hz: 20.0,
            lpf_hz: 20000.0,
            sends: [0.0; 4],
            input_device: None,
            plugin_path: None,
            plugin_id: None,
            plugin_params: Vec::new(),
            sampler: crate::sampler::RhodesSamplerState::default(),
            note_fx_path: None,
            note_fx_id: None,
            fx_path: None,
            fx_id: None,
            plugin_state: None,
            note_fx_state: None,
            fx_state: None,
            note_fx_chain: Vec::new(),
            fx_chain: Vec::new(),
            remote_controls: DeviceRemoteControls::default(),
            modulation: ModPatch::default(),
            mono: false,
            input_channel: 0,
            delay_on: false,
            delay_mix: 0.25,
            delay_time_ms: 380.0,
            delay_feedback: 0.35,
            echo_delay: crate::echo_delay::EchoDelayState::default(),
            reverb_on: false,
            reverb_mix: 0.20,
            reverb_size: 0.70,
            reverb_damp: 0.35,
            reverb: crate::reverb::NativeReverbState::default(),
            id: 0,
            height: 0.0,
            folded: false,
            group_id: None,
            source_mode: crate::arrangement::TrackSourceMode::Launcher,
            automation: Vec::new(),
            record: crate::arrangement::TrackRecordSettings::default(),
            latency_offset_samples: 0,
            output: None,
        }
    }
}

impl Track {
    /// Sincroniza contenedores de remote controls con la cadena actual de dispositivos.
    pub fn next_plugin_slot_uid(&mut self) -> u64 {
        let mut max_uid = 0u64;
        for s in self.note_fx_chain.iter().chain(self.fx_chain.iter()) {
            max_uid = max_uid.max(s.slot_uid);
        }
        max_uid.saturating_add(1).max(1)
    }

    pub fn ensure_plugin_slot_uids(&mut self) {
        let mut used: Vec<u64> = self
            .note_fx_chain
            .iter()
            .chain(self.fx_chain.iter())
            .map(|s| s.slot_uid)
            .filter(|&u| u != 0)
            .collect();
        let mut next = used
            .iter()
            .copied()
            .max()
            .unwrap_or(0)
            .saturating_add(1)
            .max(1);
        for s in self
            .note_fx_chain
            .iter_mut()
            .chain(self.fx_chain.iter_mut())
        {
            if s.slot_uid == 0 || used.iter().filter(|&&u| u == s.slot_uid).count() > 1 {
                while used.contains(&next) {
                    next = next.saturating_add(1);
                }
                s.slot_uid = next;
                used.push(next);
                next = next.saturating_add(1);
            }
        }
    }

    pub fn sync_remote_controls(&mut self) {
        self.ensure_plugin_slot_uids();
        let has_instrument = self.kind == TrackKind::Instrument;
        let note_uids: Vec<u64> = self.note_fx_chain.iter().map(|s| s.slot_uid).collect();
        let fx_uids: Vec<u64> = self.fx_chain.iter().map(|s| s.slot_uid).collect();
        self.remote_controls
            .sync_devices(has_instrument, &note_uids, &fx_uids);
    }
}

/// Groove Machine lives on a normal `Instrument` track named `Groove`; no `TrackKind::Groove`.
pub fn is_groove_track(track: &Track) -> bool {
    track.name.eq_ignore_ascii_case("Groove")
}
