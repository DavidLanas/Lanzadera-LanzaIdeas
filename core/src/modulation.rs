// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! Sistema de modulación (Fase M).
//!
//! Modelo serializable de fuentes y rutas de modulación. La intención es
//! reutilizar la identidad estable de `remote::ParamTarget` y extenderla con
//! macros, controles de mixer y FX de Groove. El estado persistente guarda
//! valores *base*; el motor calcula el valor efectivo (base + offset) sin
//! escribirlo de vuelta en el modelo.

use serde::{Deserialize, Serialize};

use crate::remote::{DeviceRef, ParamTarget};
use crate::{Track, MAX_TRACKS};

pub const MAX_MOD_SOURCES_PER_TRACK: usize = 8;
pub const MAX_MOD_ROUTINGS_PER_TRACK: usize = 32;

// ── Destinos POD (índices estables para el snapshot de audio) ──────────────
pub const MOD_TARGET_PARAM: u8 = 0;
pub const MOD_TARGET_MACRO: u8 = 1;
pub const MOD_TARGET_MIXER: u8 = 2;
pub const MOD_TARGET_GROOVE: u8 = 3;

pub const MOD_MIXER_VOLUME: u8 = 0;
pub const MOD_MIXER_PAN: u8 = 1;
pub const MOD_MIXER_SEND_BASE: u8 = 2; // 2..=5 => sends 1..4

pub const MOD_GROOVE_MASTER: u8 = 0;
pub const MOD_GROOVE_FX_PITCH: u8 = 1;
pub const MOD_GROOVE_FX_FILTER: u8 = 2;
pub const MOD_GROOVE_FX_PERFORM: u8 = 3;

fn def_one() -> f32 {
    1.0
}
fn def_half() -> f32 {
    0.5
}
fn def_true() -> bool {
    true
}
fn def_seed() -> u64 {
    0x9E37_79B9_7F4A_7C15
}
fn def_midi_cc() -> u8 {
    1
} // rueda de modulación: punto de partida universal

/// Familias de fuente disponibles en el evaluador RT.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum ModSourceKind {
    #[default]
    Lfo,
    RandomHold,
    /// Envolvente disparada por las notas de la pista.
    Adsr,
    /// Control change MIDI entrante (rueda, fader o encoder del controlador).
    Midi,
}

impl ModSourceKind {
    pub fn as_u8(self) -> u8 {
        match self {
            Self::Lfo => 0,
            Self::RandomHold => 1,
            Self::Adsr => 2,
            Self::Midi => 3,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Lfo => "LFO",
            Self::RandomHold => "Random",
            Self::Adsr => "ADSR",
            Self::Midi => "MIDI",
        }
    }
}

/// Forma de onda del LFO. `Random` también es útil como fuente hold.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum ModWave {
    #[default]
    Sine,
    Triangle,
    Saw,
    Square,
    Random,
}

impl ModWave {
    pub fn as_u8(self) -> u8 {
        match self {
            Self::Sine => 0,
            Self::Triangle => 1,
            Self::Saw => 2,
            Self::Square => 3,
            Self::Random => 4,
        }
    }
}

/// Curva aplicada a la señal de una ruta antes de sumarla al destino.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum ModCurve {
    #[default]
    Linear,
    Positive,
    Negative,
    Absolute,
    Exponential,
    Logarithmic,
}

impl ModCurve {
    pub fn as_u8(self) -> u8 {
        match self {
            Self::Linear => 0,
            Self::Positive => 1,
            Self::Negative => 2,
            Self::Absolute => 3,
            Self::Exponential => 4,
            Self::Logarithmic => 5,
        }
    }

    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Positive,
            2 => Self::Negative,
            3 => Self::Absolute,
            4 => Self::Exponential,
            5 => Self::Logarithmic,
            _ => Self::Linear,
        }
    }

    /// Aplica la curva a una señal en [-1, 1]. Sin alloc y segura en RT.
    #[inline]
    pub fn apply(self, v: f32) -> f32 {
        let v = v.clamp(-1.0, 1.0);
        match self {
            Self::Linear => v,
            Self::Positive => v.max(0.0),
            Self::Negative => v.min(0.0).abs(),
            Self::Absolute => v.abs(),
            Self::Exponential => v * v.abs(),
            Self::Logarithmic => v.signum() * v.abs().sqrt(),
        }
    }
}

/// Envolvente ADSR en segundos (A/D/R) y nivel de sustain (0..1).
/// Se dispara con las notas de la pista; cada note-on reinicia el ataque y
/// el último note-off inicia el release. No tiene nada que ver con el
/// `probability` legacy: aquí no hay azar.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct AdsrParams {
    #[serde(default = "def_attack")]
    pub attack: f32,
    #[serde(default = "def_decay")]
    pub decay: f32,
    #[serde(default = "def_sustain")]
    pub sustain: f32,
    #[serde(default = "def_release")]
    pub release: f32,
}

fn def_attack() -> f32 {
    0.01
}
fn def_decay() -> f32 {
    0.20
}
fn def_sustain() -> f32 {
    0.60
}
fn def_release() -> f32 {
    0.30
}

impl Default for AdsrParams {
    fn default() -> Self {
        Self {
            attack: def_attack(),
            decay: def_decay(),
            sustain: def_sustain(),
            release: def_release(),
        }
    }
}

impl AdsrParams {
    pub fn clamp_all(&mut self) {
        self.attack = self.attack.clamp(0.001, 10.0);
        self.decay = self.decay.clamp(0.001, 10.0);
        self.sustain = self.sustain.clamp(0.0, 1.0);
        self.release = self.release.clamp(0.001, 10.0);
    }
}

/// Parámetros comunes de una fuente. Se guarda todo en estado persistente;
/// el runtime mantiene aparte fase/contador.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct ModSourceParams {
    /// Frecuencia en Hz cuando `sync` es false.
    #[serde(default = "def_half")]
    pub rate: f32,
    /// Si el LFO se sincroniza al transporte (barras en vez de Hz).
    #[serde(default = "def_true")]
    pub sync: bool,
    /// Número de compases por ciclo cuando `sync` es true.
    #[serde(default = "def_one")]
    pub bars: f32,
    /// Desplazamiento 0..1 del ciclo.
    #[serde(default)]
    pub phase: f32,
    /// Profundidad 0..1 de la fuente.
    #[serde(default = "def_one")]
    pub depth: f32,
    /// bipolar = [-1, 1]; unipolar = [0, 1].
    #[serde(default = "def_true")]
    pub bipolar: bool,
    #[serde(default)]
    pub wave: ModWave,
    /// Semilla para RandomHold (determinista).
    #[serde(default = "def_seed")]
    pub seed: u64,
    /// Parámetros de ADSR; ignorados por LFO/Random pero persistidos juntos.
    #[serde(default)]
    pub adsr: AdsrParams,
    /// CC MIDI que alimenta una fuente `Midi` (0..127).
    #[serde(default = "def_midi_cc")]
    pub midi_cc: u8,
    /// Canal MIDI 0..15 de una fuente `Midi`.
    #[serde(default)]
    pub midi_channel: u8,
}

impl Default for ModSourceParams {
    fn default() -> Self {
        Self {
            rate: 0.5,
            sync: true,
            bars: 1.0,
            phase: 0.0,
            depth: 1.0,
            bipolar: true,
            wave: ModWave::Sine,
            seed: def_seed(),
            adsr: AdsrParams::default(),
            midi_cc: def_midi_cc(),
            midi_channel: 0,
        }
    }
}

impl ModSourceParams {
    pub fn clamp_all(&mut self) {
        self.rate = self.rate.clamp(0.01, 40.0);
        self.bars = self.bars.clamp(0.25, 16.0);
        self.phase = self.phase.clamp(0.0, 0.9999);
        self.depth = self.depth.clamp(0.0, 1.0);
        self.midi_cc = self.midi_cc.min(127);
        self.midi_channel = self.midi_channel.min(15);
        self.adsr.clamp_all();
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ModSource {
    #[serde(default)]
    pub id: u32,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub kind: ModSourceKind,
    #[serde(default = "def_true")]
    pub enabled: bool,
    #[serde(default)]
    pub params: ModSourceParams,
}

impl Default for ModSource {
    fn default() -> Self {
        Self {
            id: 0,
            name: String::new(),
            kind: ModSourceKind::Lfo,
            enabled: true,
            params: ModSourceParams::default(),
        }
    }
}

/// Control de mixer modulable.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum MixerModTarget {
    #[default]
    Volume,
    Pan,
    /// 0..3
    Send(u8),
}

/// FX globales de Groove expuestos en `SessionAudio`.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum GrooveModTarget {
    #[default]
    Master,
    FxPitch,
    FxFilter,
    FxPerform,
}

/// Destino estable de una ruta de modulación.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum ModTarget {
    /// Parámetro de plugin (misma identidad que los remote controls).
    Param(ParamTarget),
    /// Macro de una página de remote controls.
    Macro {
        track: usize,
        device: DeviceRef,
        page: usize,
        slot: usize,
    },
    /// Volumen/pan/send de una pista.
    Mixer {
        track: usize,
        control: MixerModTarget,
    },
    /// FX/master del bus Groove.
    Groove(GrooveModTarget),
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ModRouting {
    #[serde(default)]
    pub id: u32,
    #[serde(default)]
    pub source_id: u32,
    pub target: ModTarget,
    /// Cantidad con signo (-1..1). El signo invierte la modulación.
    #[serde(default = "def_one")]
    pub amount: f32,
    #[serde(default)]
    pub curve: ModCurve,
    /// Rango destino 0..1 (permite limitar el barrido).
    #[serde(default)]
    pub min: f32,
    #[serde(default = "def_one")]
    pub max: f32,
    #[serde(default = "def_true")]
    pub enabled: bool,
}

impl ModRouting {
    pub fn new(source_id: u32, target: ModTarget) -> Self {
        Self {
            id: 0,
            source_id,
            target,
            amount: 1.0,
            curve: ModCurve::Linear,
            min: 0.0,
            max: 1.0,
            enabled: true,
        }
    }

    pub fn clamp_all(&mut self) {
        self.amount = self.amount.clamp(-1.0, 1.0);
        self.min = self.min.clamp(0.0, 1.0);
        self.max = self.max.clamp(0.0, 1.0);
        if self.max < self.min {
            std::mem::swap(&mut self.min, &mut self.max);
        }
    }

    /// Convierte una señal de fuente en offset normalizado para el destino.
    #[inline]
    pub fn offset(&self, source_value: f32) -> f32 {
        if !self.enabled {
            return 0.0;
        }
        let shaped = self.curve.apply(source_value) * self.amount;
        // El rango min..max describe el barrido; el offset se centra en 0.
        let span = self.max - self.min;
        shaped * span
    }
}

/// Parche de modulación de una pista.
#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq)]
pub struct ModPatch {
    #[serde(default)]
    pub sources: Vec<ModSource>,
    #[serde(default)]
    pub routings: Vec<ModRouting>,
    #[serde(default)]
    pub next_id: u32,
}

impl ModPatch {
    pub fn alloc_id(&mut self) -> u32 {
        self.next_id = self.next_id.wrapping_add(1).max(1);
        while self.sources.iter().any(|s| s.id == self.next_id)
            || self.routings.iter().any(|r| r.id == self.next_id)
        {
            self.next_id = self.next_id.wrapping_add(1).max(1);
        }
        self.next_id
    }

    pub fn add_source(&mut self, kind: ModSourceKind) -> Option<u32> {
        if self.sources.len() >= MAX_MOD_SOURCES_PER_TRACK {
            return None;
        }
        let id = self.alloc_id();
        let name = format!("{} {}", kind.label(), self.sources.len() + 1);
        let mut params = ModSourceParams::default();
        // Un CC entrante empieza en su rango natural 0..1; el usuario puede
        // activar `Bipolar` desde la UI si quiere que el centro sea 0.
        if kind == ModSourceKind::Midi {
            params.bipolar = false;
        }
        self.sources.push(ModSource {
            id,
            name,
            kind,
            enabled: true,
            params,
        });
        Some(id)
    }

    pub fn remove_source(&mut self, id: u32) -> bool {
        let before = self.sources.len();
        self.sources.retain(|s| s.id != id);
        let removed = self.sources.len() != before;
        if removed {
            self.routings.retain(|r| r.source_id != id);
        }
        removed
    }

    pub fn add_or_update_routing(&mut self, mut routing: ModRouting) -> bool {
        if !self.sources.iter().any(|s| s.id == routing.source_id) {
            return false;
        }
        let exists = routing.id != 0 && self.routings.iter().any(|r| r.id == routing.id);
        if exists {
            if let Some(r) = self.routings.iter_mut().find(|r| r.id == routing.id) {
                *r = routing;
            }
            return true;
        }
        if self.routings.len() >= MAX_MOD_ROUTINGS_PER_TRACK {
            return false;
        }
        routing.id = self.alloc_id();
        routing.clamp_all();
        self.routings.push(routing);
        true
    }

    pub fn remove_routing(&mut self, id: u32) -> bool {
        let before = self.routings.len();
        self.routings.retain(|r| r.id != id);
        self.routings.len() != before
    }

    pub fn clear_source_routings(&mut self, source_id: u32) -> usize {
        let before = self.routings.len();
        self.routings.retain(|r| r.source_id != source_id);
        before - self.routings.len()
    }

    pub fn clamp_all(&mut self) {
        for s in &mut self.sources {
            s.params.clamp_all();
        }
        for r in &mut self.routings {
            r.clamp_all();
        }
    }
}

/// ── Snapshot POD para el hilo de audio ────────────────────────────────────
/// Sin String/Vec: se copia por valor en `SessionAudio` a través de TripleBuffer.

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ModSourceRt {
    pub id: u32,
    pub kind: u8,
    pub enabled: bool,
    pub rate: f32,
    pub bars: f32,
    pub phase: f32,
    pub depth: f32,
    pub bipolar: bool,
    pub wave: u8,
    pub seed: u64,
    pub sync: bool,
    /// Envolvente (solo cuando `kind == MOD_SOURCE_ADSR`).
    pub attack: f32,
    pub decay: f32,
    pub sustain: f32,
    pub release: f32,
    /// CC canal cuando `kind == MOD_SOURCE_MIDI`.
    pub midi_cc: u8,
    pub midi_channel: u8,
}

pub const MOD_SOURCE_ADSR: u8 = 2;
pub const MOD_SOURCE_MIDI: u8 = 3;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ModRoutingRt {
    pub id: u32,
    pub source_id: u32,
    pub target_kind: u8,
    pub target_track: u8,
    pub dev_kind: u8,
    pub slot: u8,
    pub target_sub: u8,
    pub param_idx: u16,
    pub _pad: u8,
    pub native_id: u32,
    pub slot_uid: u64,
    pub amount: f32,
    pub curve: u8,
    pub enabled: bool,
    pub min: f32,
    pub max: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ModPatchRt {
    pub sources: [ModSourceRt; MAX_MOD_SOURCES_PER_TRACK],
    pub routings: [ModRoutingRt; MAX_MOD_ROUTINGS_PER_TRACK],
    pub source_count: u8,
    pub routing_count: u8,
}

impl Default for ModPatchRt {
    fn default() -> Self {
        Self {
            sources: [ModSourceRt::default(); MAX_MOD_SOURCES_PER_TRACK],
            routings: [ModRoutingRt::default(); MAX_MOD_ROUTINGS_PER_TRACK],
            source_count: 0,
            routing_count: 0,
        }
    }
}

pub const MAX_MOD_PARAM_BASES: usize = 256;
pub const MAX_MOD_MACROS: usize = 256;

/// Valor base normalizado de un parámetro de plugin. El motor calcula
/// `base + offset` cada bloque; nunca escribe el resultado aquí.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ModParamBaseRt {
    pub track: u8,
    pub dev_kind: u8,
    pub slot: u8,
    pub _pad: u8,
    pub slot_uid: u64,
    pub native_id: u32,
    pub base: f32,
}

/// Un mapping de macro visto desde RT: permite transformar un offset de macro
/// en offset de parámetro sin leer `SessionState`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ModMacroRt {
    pub track: u8,
    pub dev_kind: u8,
    /// Macro slot dentro de la página.
    pub slot: u8,
    pub page: u8,
    /// Índice del plugin dentro de su cadena (para CLAP).
    pub dev_slot: u8,
    pub slot_uid: u64,
    pub native_id: u32,
    pub min: f32,
    pub max: f32,
    pub enabled: bool,
}

fn dev_kind(dev: DeviceRef) -> u8 {
    match dev {
        DeviceRef::Instrument => 0,
        DeviceRef::NoteFx { .. } => 1,
        DeviceRef::Fx { .. } => 2,
    }
}

fn slot_uid(dev: DeviceRef) -> u64 {
    match dev {
        DeviceRef::Instrument => 0,
        DeviceRef::NoteFx { slot_uid } | DeviceRef::Fx { slot_uid } => slot_uid,
    }
}

/// Compila un parche persistente a su forma POD. Resuelve el índice/native id
/// del parámetro desde el catálogo ya publicado por remote controls.
pub fn compile_patch_rt(patch: &ModPatch, params: &[(String, String, f32)]) -> ModPatchRt {
    let mut out = ModPatchRt::default();
    for (i, s) in patch
        .sources
        .iter()
        .take(MAX_MOD_SOURCES_PER_TRACK)
        .enumerate()
    {
        out.sources[i] = ModSourceRt {
            id: s.id,
            kind: s.kind.as_u8(),
            enabled: s.enabled,
            rate: s.params.rate,
            bars: s.params.bars,
            phase: s.params.phase,
            depth: s.params.depth,
            // ADSR es unipolar por naturaleza: mantener `bipolar = true`
            // evita que el evaluador le sume 0.5 en `eval_block`.
            bipolar: if s.kind == ModSourceKind::Adsr {
                true
            } else {
                s.params.bipolar
            },
            wave: s.params.wave.as_u8(),
            seed: s.params.seed,
            sync: s.params.sync,
            attack: s.params.adsr.attack,
            decay: s.params.adsr.decay,
            sustain: s.params.adsr.sustain,
            release: s.params.adsr.release,
            midi_cc: s.params.midi_cc.min(127),
            midi_channel: s.params.midi_channel.min(15),
        };
    }
    out.source_count = patch.sources.len().min(MAX_MOD_SOURCES_PER_TRACK) as u8;

    for (i, r) in patch
        .routings
        .iter()
        .take(MAX_MOD_ROUTINGS_PER_TRACK)
        .enumerate()
    {
        let mut rt = ModRoutingRt {
            id: r.id,
            source_id: r.source_id,
            target_track: 0,
            dev_kind: 0,
            slot: 0,
            target_sub: 0,
            param_idx: 0,
            _pad: 0,
            native_id: 0,
            slot_uid: 0,
            target_kind: MOD_TARGET_PARAM,
            amount: r.amount,
            curve: r.curve.as_u8(),
            enabled: r.enabled,
            min: r.min,
            max: r.max,
        };
        match &r.target {
            ModTarget::Param(t) => {
                rt.target_kind = MOD_TARGET_PARAM;
                rt.dev_kind = dev_kind(t.device);
                rt.slot_uid = slot_uid(t.device);
                if let Some((idx, _)) = params
                    .iter()
                    .enumerate()
                    .find(|(_, (id, _, _))| id == &t.param_id)
                {
                    rt.param_idx = idx.min(u16::MAX as usize) as u16;
                }
                rt.native_id = t.param_id.parse::<u32>().unwrap_or(0);
            }
            ModTarget::Macro {
                track,
                device,
                page,
                slot,
            } => {
                rt.target_kind = MOD_TARGET_MACRO;
                rt.target_track = (*track).min(255) as u8;
                rt.dev_kind = dev_kind(*device);
                rt.slot_uid = slot_uid(*device);
                rt.slot = (*slot).min(255) as u8;
                rt.target_sub = (*page).min(255) as u8;
            }
            ModTarget::Mixer { track, control } => {
                rt.target_kind = MOD_TARGET_MIXER;
                rt.target_track = (*track).min(255) as u8;
                rt.target_sub = match control {
                    MixerModTarget::Volume => MOD_MIXER_VOLUME,
                    MixerModTarget::Pan => MOD_MIXER_PAN,
                    MixerModTarget::Send(s) => MOD_MIXER_SEND_BASE + (*s).min(3),
                };
            }
            ModTarget::Groove(g) => {
                rt.target_kind = MOD_TARGET_GROOVE;
                rt.target_sub = match g {
                    GrooveModTarget::Master => MOD_GROOVE_MASTER,
                    GrooveModTarget::FxPitch => MOD_GROOVE_FX_PITCH,
                    GrooveModTarget::FxFilter => MOD_GROOVE_FX_FILTER,
                    GrooveModTarget::FxPerform => MOD_GROOVE_FX_PERFORM,
                };
            }
        }
        out.routings[i] = rt;
    }
    out.routing_count = patch.routings.len().min(MAX_MOD_ROUTINGS_PER_TRACK) as u8;
    out
}

#[derive(Clone, Copy)]
pub struct ModSnapshotRt {
    pub patches: [ModPatchRt; MAX_TRACKS],
    pub param_bases: [ModParamBaseRt; MAX_MOD_PARAM_BASES],
    pub param_base_count: usize,
    pub macros: [ModMacroRt; MAX_MOD_MACROS],
    pub macro_count: usize,
}

impl Default for ModSnapshotRt {
    fn default() -> Self {
        Self {
            patches: [ModPatchRt::default(); MAX_TRACKS],
            param_bases: [ModParamBaseRt::default(); MAX_MOD_PARAM_BASES],
            param_base_count: 0,
            macros: [ModMacroRt::default(); MAX_MOD_MACROS],
            macro_count: 0,
        }
    }
}

/// Compila un parche resolviendo cada parámero contra el catálogo de su
/// dispositivo (instrumento / note FX / FX), no contra el device activo.
pub fn compile_track_patch_rt(tr: &Track) -> ModPatchRt {
    let mut out = compile_patch_rt(&tr.modulation, &[]);
    for (i, r) in tr
        .modulation
        .routings
        .iter()
        .take(MAX_MOD_ROUTINGS_PER_TRACK)
        .enumerate()
    {
        let ModTarget::Param(t) = &r.target else {
            continue;
        };
        let container = tr.remote_controls.container_ref(t.device);
        let params = container
            .map(|c| c.params.as_slice())
            .filter(|p| !p.is_empty())
            .unwrap_or(if t.device == DeviceRef::Instrument {
                tr.plugin_params.as_slice()
            } else {
                &[]
            });
        if let Some((idx, _)) = params
            .iter()
            .enumerate()
            .find(|(_, (id, _, _))| id == &t.param_id)
        {
            out.routings[i].param_idx = idx.min(u16::MAX as usize) as u16;
        }
        out.routings[i].native_id = t.param_id.parse::<u32>().unwrap_or(0);
    }
    out
}

/// Compila todo lo que el evaluador RT necesita: parches, valores base de
/// parámetros y mappings de macros. Todo POD, sin locks ni asignaciones.
pub fn compile_mod_snapshot(tracks: &[Track]) -> ModSnapshotRt {
    let mut out = ModSnapshotRt::default();
    for (ti, tr) in tracks.iter().enumerate().take(MAX_TRACKS) {
        out.patches[ti] = compile_track_patch_rt(tr);

        let add_base = |dev: DeviceRef, param_id: &str, base: f32, out: &mut ModSnapshotRt| {
            let Ok(native_id) = param_id.parse::<u32>() else {
                return;
            };
            if native_id == 0 || out.param_base_count >= MAX_MOD_PARAM_BASES {
                return;
            }
            let k = dev_kind(dev);
            let uid = slot_uid(dev);
            if out.param_bases[..out.param_base_count].iter().any(|p| {
                p.track as usize == ti
                    && p.dev_kind == k
                    && p.slot_uid == uid
                    && p.native_id == native_id
            }) {
                return;
            }
            let slot = match dev {
                DeviceRef::Instrument => 0,
                DeviceRef::NoteFx { slot_uid } => tr
                    .note_fx_chain
                    .iter()
                    .position(|s| s.slot_uid == slot_uid)
                    .unwrap_or(0),
                DeviceRef::Fx { slot_uid } => tr
                    .fx_chain
                    .iter()
                    .position(|s| s.slot_uid == slot_uid)
                    .unwrap_or(0),
            };
            out.param_bases[out.param_base_count] = ModParamBaseRt {
                track: ti as u8,
                dev_kind: k,
                slot: slot.min(255) as u8,
                _pad: 0,
                slot_uid: uid,
                native_id,
                base: base.clamp(0.0, 1.0),
            };
            out.param_base_count += 1;
        };

        for c in &tr.remote_controls.containers {
            for (pid, _, value) in &c.params {
                add_base(c.device, pid, *value, &mut out);
            }
        }
        if !tr
            .remote_controls
            .containers
            .iter()
            .any(|c| c.device == DeviceRef::Instrument)
        {
            for (pid, _, value) in &tr.plugin_params {
                add_base(DeviceRef::Instrument, pid, *value, &mut out);
            }
        }

        for c in &tr.remote_controls.containers {
            for (page_idx, page) in c.pages.iter().enumerate() {
                for (slot_idx, slot) in page.slots.iter().enumerate() {
                    for m in &slot.mappings {
                        if !m.enabled || out.macro_count >= MAX_MOD_MACROS {
                            continue;
                        }
                        let native_id = match m.target.param_id.parse::<u32>() {
                            Ok(v) if v != 0 => v,
                            _ => continue,
                        };
                        out.macros[out.macro_count] = ModMacroRt {
                            track: ti as u8,
                            dev_kind: dev_kind(m.target.device),
                            slot: slot_idx.min(255) as u8,
                            page: page_idx.min(255) as u8,
                            dev_slot: match m.target.device {
                                DeviceRef::Instrument => 0,
                                DeviceRef::NoteFx { slot_uid } => tr
                                    .note_fx_chain
                                    .iter()
                                    .position(|s| s.slot_uid == slot_uid)
                                    .unwrap_or(0),
                                DeviceRef::Fx { slot_uid } => tr
                                    .fx_chain
                                    .iter()
                                    .position(|s| s.slot_uid == slot_uid)
                                    .unwrap_or(0),
                            }
                            .min(255) as u8,
                            slot_uid: slot_uid(m.target.device),
                            native_id,
                            min: m.min,
                            max: m.max,
                            enabled: true,
                        };
                        out.macro_count += 1;
                    }
                }
            }
        }
    }
    out
}

/// ── Comandos estructurales (hilo UI/control) ──────────────────────────────

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub enum ModCmd {
    AddSource {
        track: usize,
        kind: ModSourceKind,
    },
    RemoveSource {
        track: usize,
        id: u32,
    },
    SetSourceName {
        track: usize,
        id: u32,
        name: String,
    },
    SetSourceEnabled {
        track: usize,
        id: u32,
        enabled: bool,
    },
    SetSourceParams {
        track: usize,
        id: u32,
        params: ModSourceParams,
    },
    AddOrUpdateRouting {
        track: usize,
        routing: ModRouting,
    },
    RemoveRouting {
        track: usize,
        id: u32,
    },
    SetRoutingAmount {
        track: usize,
        id: u32,
        amount: f32,
    },
    SetRoutingCurve {
        track: usize,
        id: u32,
        curve: ModCurve,
    },
    SetRoutingEnabled {
        track: usize,
        id: u32,
        enabled: bool,
    },
    ClearSourceRoutings {
        track: usize,
        source_id: u32,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curvas_son_deterministas_y_acotadas() {
        assert_eq!(ModCurve::Linear.apply(0.5), 0.5);
        assert_eq!(ModCurve::Positive.apply(-0.5), 0.0);
        assert_eq!(ModCurve::Negative.apply(0.5), 0.0);
        assert_eq!(ModCurve::Absolute.apply(-0.5), 0.5);
        assert!((ModCurve::Exponential.apply(-0.5) + 0.25).abs() < 1e-6);
        assert!((ModCurve::Logarithmic.apply(0.25) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn patch_serde_roundtrip_con_valores_por_defecto() {
        let mut p = ModPatch::default();
        let id = p.add_source(ModSourceKind::Lfo).unwrap();
        p.routings.push(ModRouting::new(
            id,
            ModTarget::Groove(GrooveModTarget::FxPitch),
        ));
        let json = serde_json::to_string(&p).unwrap();
        let back: ModPatch = serde_json::from_str(&json).unwrap();
        assert_eq!(p, back);
    }

    #[test]
    fn fuente_adsr_sobrevive_serde_y_compila_sus_tiempos() {
        let mut p = ModPatch::default();
        let id = p.add_source(ModSourceKind::Adsr).unwrap();
        p.sources[0].params.adsr = AdsrParams {
            attack: 0.05,
            decay: 0.4,
            sustain: 0.25,
            release: 1.2,
        };
        let json = serde_json::to_string(&p).unwrap();
        let back: ModPatch = serde_json::from_str(&json).unwrap();
        assert_eq!(p, back);

        let rt = compile_patch_rt(&p, &[]);
        assert_eq!(rt.sources[0].kind, MOD_SOURCE_ADSR);
        assert!((rt.sources[0].attack - 0.05).abs() < 1e-6);
        assert!((rt.sources[0].decay - 0.4).abs() < 1e-6);
        assert!((rt.sources[0].sustain - 0.25).abs() < 1e-6);
        assert!((rt.sources[0].release - 1.2).abs() < 1e-6);
        assert!(rt.sources[0].bipolar);
        assert_eq!(id, rt.sources[0].id);
    }

    #[test]
    fn proyectos_antiguos_obtienen_adsr_por_defecto() {
        let p: ModPatch = serde_json::from_str(
            r#"{
            "sources": [{ "id": 1, "name": "LFO 1", "kind": "Lfo", "enabled": true,
                          "params": { "rate": 2.0 } }],
            "routings": [], "next_id": 1
        }"#,
        )
        .unwrap();
        assert_eq!(p.sources[0].params.adsr, AdsrParams::default());
        assert_eq!(p.sources[0].params.depth, 1.0);
    }

    #[test]
    fn fuente_midi_sobrevive_serde_y_compila_cc() {
        let mut p = ModPatch::default();
        let id = p.add_source(ModSourceKind::Midi).unwrap();
        p.sources[0].params.midi_cc = 74;
        p.sources[0].params.midi_channel = 3;
        let json = serde_json::to_string(&p).unwrap();
        let back: ModPatch = serde_json::from_str(&json).unwrap();
        assert_eq!(p, back);

        let rt = compile_patch_rt(&p, &[]);
        assert_eq!(rt.sources[0].kind, MOD_SOURCE_MIDI);
        assert_eq!(rt.sources[0].midi_cc, 74);
        assert_eq!(rt.sources[0].midi_channel, 3);
        assert_eq!(id, rt.sources[0].id);
    }

    #[test]
    fn proyectos_antiguos_obtienen_cc_por_defecto() {
        let p: ModPatch = serde_json::from_str(
            r#"{
            "sources": [{ "id": 1, "name": "LFO 1", "kind": "Lfo", "enabled": true,
                          "params": { "rate": 2.0 } }],
            "routings": [], "next_id": 1
        }"#,
        )
        .unwrap();
        assert_eq!(p.sources[0].params.midi_cc, 1);
        assert_eq!(p.sources[0].params.midi_channel, 0);
    }

    #[test]
    fn quitar_fuente_quita_sus_rutas() {
        let mut p = ModPatch::default();
        let id = p.add_source(ModSourceKind::RandomHold).unwrap();
        p.routings.push(ModRouting::new(
            id,
            ModTarget::Mixer {
                track: 0,
                control: MixerModTarget::Volume,
            },
        ));
        assert_eq!(p.routings.len(), 1);
        assert!(p.remove_source(id));
        assert!(p.routings.is_empty());
        assert_eq!(p.sources.len(), 0);
    }

    #[test]
    fn session_apply_mod_cmd_actualiza_patch() {
        use crate::SessionState;

        let mut st = SessionState::default();
        st.apply_mod_cmd(ModCmd::AddSource {
            track: 0,
            kind: ModSourceKind::Lfo,
        });
        assert_eq!(st.tracks[0].modulation.sources.len(), 1);
        let id = st.tracks[0].modulation.sources[0].id;
        st.apply_mod_cmd(ModCmd::SetSourceEnabled {
            track: 0,
            id,
            enabled: false,
        });
        assert!(!st.tracks[0].modulation.sources[0].enabled);
        st.apply_mod_cmd(ModCmd::AddOrUpdateRouting {
            track: 0,
            routing: ModRouting::new(id, ModTarget::Groove(GrooveModTarget::FxPitch)),
        });
        assert_eq!(st.tracks[0].modulation.routings.len(), 1);
        st.apply_mod_cmd(ModCmd::RemoveSource { track: 0, id });
        assert!(st.tracks[0].modulation.sources.is_empty());
        assert!(st.tracks[0].modulation.routings.is_empty());
    }

    #[test]
    fn compila_objetivos_pod() {
        let mut p = ModPatch::default();
        let id = p.add_source(ModSourceKind::Lfo).unwrap();
        p.routings.push(ModRouting::new(
            id,
            ModTarget::Param(ParamTarget {
                device: DeviceRef::Instrument,
                param_id: "42".into(),
                slot: 0,
            }),
        ));
        let params = vec![("42".to_string(), "Cutoff".to_string(), 0.5f32)];
        let rt = compile_patch_rt(&p, &params);
        assert_eq!(rt.source_count, 1);
        assert_eq!(rt.routing_count, 1);
        assert_eq!(rt.routings[0].target_kind, MOD_TARGET_PARAM);
        assert_eq!(rt.routings[0].param_idx, 0);
        assert_eq!(rt.routings[0].native_id, 42);
    }
}
