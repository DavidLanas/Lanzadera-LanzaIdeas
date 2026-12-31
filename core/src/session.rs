// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! SessionState — estado completo de la sesión + reductor de ControlCmd.
//! El hilo de UI aplica comandos aquí; el ClipEngine del audio es la autoridad
//! de timing en tiempo real (Fase 2 reconcilia vía resync).
use crate::control::{ControlCmd, SCENE_CURSOR, TRACK_CURSOR};
use crate::modulation::ModCmd;
use crate::remote::{macro_param_updates, DeviceRef, RemoteCmd, RemoteParamUpdate};
use crate::{
    Clip, ClipState, LaunchMode, Quantize, Scene, Track, TrackKind, MAX_SCENES, MAX_TRACKS,
    TICKS_PER_BAR,
};
use serde::{Deserialize, Serialize};

fn default_follow_playhead() -> bool {
    true
}
/// Mismos parámetros que el EQ de una pista, para el bus Groove.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct GrooveEq {
    pub low: f32,
    pub mid: f32,
    pub high: f32,
    pub mid_f: f32,
    pub mid_q: f32,
    pub hpf_on: bool,
    pub lpf_on: bool,
    pub hpf_hz: f32,
    pub lpf_hz: f32,
}

impl Default for GrooveEq {
    fn default() -> Self {
        Self {
            low: 0.0,
            mid: 0.0,
            high: 0.0,
            mid_f: 1000.0,
            mid_q: 0.7,
            hpf_on: false,
            lpf_on: false,
            hpf_hz: 20.0,
            lpf_hz: 20000.0,
        }
    }
}

fn default_groove_master() -> f32 {
    1.0
}
fn default_groove_fx_pitch() -> f32 {
    0.5
}
fn default_groove_fx_filter() -> f32 {
    0.5
}
fn default_groove_fx_perform() -> f32 {
    0.0
}
fn default_metro_mode() -> u8 {
    0
} // 0=Always, 1=RecordCountIn, 2=Off
fn default_metro_subdiv() -> u8 {
    1
} // 0=1/4,1=1/8,2=1/16,3=1/32

/// Modos del bus de retorno compartido. Los cuatro sends de cada pista alimentan
/// este único retorno; el modo elige el efecto procedural que lo procesa.
pub const FX_RETURN_OFF: u8 = 0;
pub const FX_RETURN_REVERB: u8 = 1;
pub const FX_RETURN_DELAY: u8 = 2;
pub const FX_RETURN_CHORUS: u8 = 3;
pub const FX_RETURN_DRIVE: u8 = 4;

/// Etiqueta corta para la UI y los tooltips.
pub fn fx_return_label(mode: u8) -> &'static str {
    match mode {
        FX_RETURN_OFF => "Off",
        FX_RETURN_REVERB => "Reverb",
        FX_RETURN_DELAY => "Delay",
        FX_RETURN_CHORUS => "Chorus",
        FX_RETURN_DRIVE => "Drive",
        _ => "Off",
    }
}

fn default_fx_return_mode() -> u8 {
    FX_RETURN_REVERB
}
fn default_fx_return_level() -> f32 {
    0.6
}
fn default_fx_return_time() -> f32 {
    0.5
}
fn default_fx_return_tone() -> f32 {
    0.5
}

/// Versión del formato del archivo de proyecto. Súbela cuando cambie la estructura de
/// forma incompatible y añade el paso de migración en `SessionState::migrate`.
pub const FORMAT_VERSION: u32 = 5;

/// Estado por pad guardado junto a un preset/slot de Groove (misma carpeta).
/// Permite restaurar la muestra fijada y la semilla/variación por pad.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Default)]
pub struct GroovePadSlotState {
    /// Muestra fijada (ruta relativa a la carpeta de samples). None = sin pin.
    #[serde(default)]
    pub pin: Option<String>,
    /// Semilla activa del pad (variación/dado).
    #[serde(default)]
    pub seed: u32,
    /// Slot de banco activo (0..7).
    #[serde(default)]
    pub slot: u8,
    /// Bits de modo (locks).
    #[serde(default)]
    pub mode: u8,
}

/// Muestras puestas a mano en un pad (arrastrar, menú del Browser, pegar, editar).
/// Se guardan en el proyecto y el cargador las reaplica sobre la carpeta activa.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Default)]
pub struct GroovePadSamples {
    pub pad: usize,
    /// true = el banco son solo `paths`; false = se suman al banco de la carpeta.
    #[serde(default)]
    pub replace: bool,
    #[serde(default)]
    pub paths: Vec<String>,
    /// `(original, editada)`: muestras modificadas en el editor del pad.
    #[serde(default)]
    pub edits: Vec<(String, String)>,
    /// Muestra fijada propia del proyecto (para rutas fuera de la carpeta).
    #[serde(default)]
    pub pin: Option<String>,
}

/// Preset de Groove Machine guardado dentro del proyecto (.lanzadera).
/// `json` es el estado completo serializado por GrooveModel::to_json().
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GroovePreset {
    pub name: String,
    pub json: String,
    /// Selección de muestra y semilla por pad. None = preset viejo (no tocar).
    #[serde(default)]
    pub pad_state: Option<Vec<GroovePadSlotState>>,
}

/// Layout de ventanas flotantes guardado en el proyecto.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct WindowLayoutState {
    #[serde(default = "default_true")]
    pub clip_launch: bool,
    #[serde(default)]
    pub groove_machine: bool,
    #[serde(default = "default_true")]
    pub inspector: bool,
    #[serde(default)]
    pub browser: bool,
    #[serde(default)]
    pub mixer: bool,
    #[serde(default)]
    pub clip_launch_pos: Option<[f32; 2]>,
    #[serde(default)]
    pub groove_pos: Option<[f32; 2]>,
    #[serde(default)]
    pub inspector_pos: Option<[f32; 2]>,
    #[serde(default)]
    pub browser_pos: Option<[f32; 2]>,
    #[serde(default)]
    pub mixer_pos: Option<[f32; 2]>,
    #[serde(default)]
    pub clip_launch_size: Option<[f32; 2]>,
    #[serde(default)]
    pub groove_size: Option<[f32; 2]>,
    #[serde(default)]
    pub inspector_size: Option<[f32; 2]>,
    #[serde(default)]
    pub browser_size: Option<[f32; 2]>,
    #[serde(default)]
    pub mixer_size: Option<[f32; 2]>,
    /// Ruta anclada del Browser de archivos; se restaura al abrir proyecto.
    #[serde(default)]
    pub browser_pinned_path: Option<String>,
}

impl Default for WindowLayoutState {
    /// Disposición por defecto (basada en plantilla.inicio.lanzadera).
    fn default() -> Self {
        WindowLayoutState {
            clip_launch: true,
            groove_machine: false,
            inspector: true,
            browser: true,
            mixer: true,
            clip_launch_pos: Some([392.0, 68.0]),
            groove_pos: Some([388.0, 68.0]),
            inspector_pos: Some([9.0, 68.0]),
            browser_pos: Some([1320.0, 132.0]),
            mixer_pos: Some([388.0, 578.0]),
            clip_launch_size: Some([1527.0, 508.43066]),
            groove_size: Some([1532.0, 961.3303]),
            inspector_size: Some([280.0, 700.0]),
            browser_size: Some([300.0, 700.0]),
            mixer_size: Some([900.0, 320.0]),
            browser_pinned_path: None,
        }
    }
}
fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SessionState {
    pub tracks: Vec<Track>,
    pub scenes: Vec<Scene>,
    pub master_volume: f32,
    pub tempo: f64,
    pub quantize: Quantize, // quantize global por defecto
    pub playing: bool,
    pub recording: bool,
    pub metronome: bool,
    /// 0 = Siempre, 1 = Solo en count-in de grabación, 2 = Apagado.
    #[serde(default = "default_metro_mode")]
    pub metronome_mode: u8,
    /// Subdivisión del metrónomo: 0=1/4, 1=1/8, 2=1/16, 3=1/32.
    #[serde(default = "default_metro_subdiv")]
    pub metronome_subdiv: u8,
    pub selected_track: usize,
    pub selected_scene: usize,
    pub selected_clip: Option<(usize, usize)>,
    // Extensiones de Fase 1 (hooks para KeyLab/Caja):
    pub fill_mode: bool,         // Occurrence operator (Fase 4)
    pub groove_enabled: bool,    // groove global (Fase 2)
    pub ctrl_mode: u8,           // modo actual del controlador (0=Device 1=Mixer 2=Sends 3=Drum)
    pub device_params: [f32; 8], // sombra de macros hasta que exista el host de plugins (Fase 3)

    // Estado de Groove Machine guardado dentro del proyecto .lanzadera.
    // Los defaults permiten seguir cargando proyectos creados antes de estos campos.
    #[serde(default)]
    pub groove_json: String,
    /// Inserciones y ediciones manuales de muestras por pad.
    #[serde(default)]
    pub groove_pad_samples: Vec<GroovePadSamples>,
    #[serde(default)]
    pub groove_view: u8,
    #[serde(default)]
    pub groove_bar: usize,
    #[serde(default)]
    pub groove_page: usize,
    #[serde(default = "default_follow_playhead")]
    pub groove_follow_playhead: bool,
    #[serde(default)]
    pub groove_event_mode: bool,
    #[serde(default)]
    pub groove_sel_pad: u8,
    /// Presets de Groove guardados dentro del proyecto.
    #[serde(default)]
    pub groove_presets: Vec<GroovePreset>,
    /// Nombre del preset asignado a cada uno de los ocho slots rápidos.
    #[serde(default)]
    pub groove_preset_slots: [Option<String>; 8],
    /// Último slot de preset cargado o guardado.
    #[serde(default)]
    pub groove_preset_active: usize,
    #[serde(default)]
    pub groove_bank_name: String,
    /// Rutas de bancos Groove marcados como favoritos.
    #[serde(default)]
    pub groove_bank_favorites: Vec<String>,
    /// Bancos Groove importados recientemente, el más nuevo primero.
    #[serde(default)]
    pub groove_bank_recent: Vec<String>,
    /// Formato del archivo (0 = proyectos anteriores a que existiera este campo).
    #[serde(default)]
    pub format_version: u32,
    /// Volumen master SOLO del Groove Machine. El master general (`master_volume`) afecta
    /// a todo: pistas y Groove.
    #[serde(default = "default_groove_master")]
    pub groove_master: f32,
    /// Mute / Solo y ecualizador del bus Groove (no es una pista del motor).
    #[serde(default)]
    pub groove_mute: bool,
    #[serde(default)]
    pub groove_solo: bool,
    #[serde(default)]
    pub groove_eq: GrooveEq,
    #[serde(default)]
    pub groove_eq_pro: crate::eq_pro::ProEq,
    /// FX globales del bus Groove: PITCH (tape/varispeed), MOD (filtro), PERFORM (delay/stutter).
    #[serde(default = "default_groove_fx_pitch")]
    pub groove_fx_pitch: f32,
    #[serde(default = "default_groove_fx_filter")]
    pub groove_fx_filter: f32,
    #[serde(default = "default_groove_fx_perform")]
    pub groove_fx_perform: f32,
    /// Bus de retorno compartido por los sends del mixer (0=Off, 1=Reverb, 2=Delay, 3=Chorus, 4=Drive).
    #[serde(default = "default_fx_return_mode")]
    pub fx_return_mode: u8,
    /// Nivel del retorno en el master (0.0..1.0).
    #[serde(default = "default_fx_return_level")]
    pub fx_return_level: f32,
    /// Tiempo/decay/depth del efecto (0.0..1.0).
    #[serde(default = "default_fx_return_time")]
    pub fx_return_time: f32,
    /// Tone / amortiguación del efecto (0.0..1.0, más alto = más brillante).
    #[serde(default = "default_fx_return_tone")]
    pub fx_return_tone: f32,
    /// Cadena de FX del bus Master. Se procesa sobre la mezcla antes del
    /// volumen master; admite los mismos plugins CLAP/VST3 que una pista.
    #[serde(default)]
    pub master_fx_chain: Vec<crate::track::PluginSlot>,
    /// Cadena de FX del bus Groove (solo la batería), antes de su master.
    #[serde(default)]
    pub groove_fx_chain: Vec<crate::track::PluginSlot>,
    /// Layout de ventanas emergentes (posición/tamaño/visibilidad).
    #[serde(default)]
    pub window_layout: WindowLayoutState,
    /// Overdub en grabación de Clip Launch. OFF (default): grabación libre, el largo lo decide el músico.
    /// ON: graba en loop fijo (overdub/sobreescritura sobre el largo del clip).
    #[serde(default)]
    pub overdub: bool,
    /// Contador de grabaciones iniciadas (runtime, no se guarda). El audio lo usa para
    /// detectar «grabación nueva sin haber parado la anterior».
    #[serde(skip)]
    pub rec_seq: u32,
    /// Clip que el motor de audio debe lanzar tras el último comando (overdub sobre un clip
    /// parado). Runtime: lo consume `SessionShared::apply_control`.
    #[serde(skip)]
    pub pending_engine_launch: Option<(usize, usize)>,
    // ── Arranger (formato v4; serde default = proyectos antiguos) ──
    /// Arranger / timeline completo (clips, sources, marcadores, automatización, vista).
    /// Groove Machine global `PatternId` bank (format v5). Existing `groove_json` Caja state still migrates.
    #[serde(default)]
    pub groove_pattern_bank: crate::groove::GroovePatternBank,
    #[serde(default)]
    pub arrangement: crate::arrangement::Arrangement,
    /// Versiones del arrange al estilo FL Studio (Arrange 1, 2, 3…). La versión
    /// activa vive en `arrangement`; su slot se sincroniza al cambiar de versión
    /// y al cargar/migrar el proyecto (`ensure_arrangement_slots`).
    #[serde(default)]
    pub arrangements: Vec<crate::arrange_versions::ArrangementSlot>,
    /// Índice de la versión activa dentro de `arrangements`.
    #[serde(default)]
    pub active_arrangement: usize,
    /// Siguiente id estable para pistas.
    #[serde(default = "default_next_track_id")]
    pub next_track_id: u64,
    /// Ruta de samples de Groove Machine asociada a este proyecto (C).
    #[serde(default)]
    pub groove_samples_root: String,
    /// Tono/Punch del synth interno de Groove Machine por pad (0..1).
    #[serde(default = "default_groove_pad_tone")]
    pub groove_pad_tone: [f32; 25],
    #[serde(default = "default_groove_pad_punch")]
    pub groove_pad_punch: [f32; 25],
}


fn default_groove_pad_tone() -> [f32; 25] {
    // Defaults por pieza en orden PAD_ORDER (kick,snare,ch,oh,kick2,sn2,ch2,oh2,shaker,clap,rim,ride,egg,tom1,tom2,tom3,crash,cowbell,conga_h,conga_l,clave,timbal_h,timbal_l,guiro,pandereta)
    [0.55,0.55,0.60,0.65,0.55,0.55,0.60,0.65,0.55,0.50,0.60,0.65,0.55,0.50,0.48,0.45,0.70,0.60,0.50,0.45,0.65,0.55,0.50,0.55,0.65]
}
fn default_groove_pad_punch() -> [f32; 25] {
    [0.65,0.60,0.55,0.45,0.65,0.60,0.55,0.45,0.35,0.70,0.70,0.40,0.35,0.55,0.55,0.55,0.45,0.55,0.55,0.55,0.70,0.55,0.55,0.45,0.45]
}
fn default_next_track_id() -> u64 {
    1
}

impl Default for SessionState {
    fn default() -> Self {
        const PALETTE: [[u8; 3]; 8] = [
            [231, 76, 60],
            [230, 126, 34],
            [241, 196, 15],
            [46, 204, 113],
            [26, 188, 156],
            [52, 152, 219],
            [155, 89, 182],
            [236, 100, 170],
        ];
        let mut st = SessionState {
            tracks: (0..8)
                .map(|i| Track {
                    name: format!("Pista {}", i + 1),
                    color: PALETTE[i % 8],
                    kind: TrackKind::Instrument,
                    id: i as u64 + 1,
                    ..Default::default()
                })
                .collect(),
            scenes: (0..8)
                .map(|i| Scene {
                    name: format!("Escena {}", i + 1),
                    ..Default::default()
                })
                .collect(),
            master_volume: 0.8,
            tempo: 120.0,
            quantize: Quantize::One,
            playing: false,
            recording: false,
            metronome: false,
            metronome_mode: 0,
            metronome_subdiv: 1,
            selected_track: 0,
            selected_scene: 0,
            selected_clip: None,
            fill_mode: false,
            groove_enabled: true,
            ctrl_mode: 0,
            device_params: [0.5; 8],
            groove_pad_samples: Vec::new(),
            groove_json: String::new(),
            groove_view: 0,
            groove_bar: 0,
            groove_page: 0,
            groove_follow_playhead: true,
            groove_event_mode: false,
            groove_sel_pad: 0,
            groove_presets: Vec::new(),
            groove_preset_slots: [None, None, None, None, None, None, None, None],
            groove_preset_active: 0,
            groove_bank_name: String::new(),
            groove_bank_favorites: Vec::new(),
            groove_bank_recent: Vec::new(),
            format_version: FORMAT_VERSION,
            groove_master: 1.0,
            groove_mute: false,
            groove_solo: false,
            groove_eq: GrooveEq::default(),
            groove_eq_pro: Default::default(),
            groove_fx_pitch: 0.5,
            groove_fx_filter: 0.5,
            groove_fx_perform: 0.0,
            fx_return_mode: default_fx_return_mode(),
            fx_return_level: default_fx_return_level(),
            fx_return_time: default_fx_return_time(),
            fx_return_tone: default_fx_return_tone(),
            master_fx_chain: Vec::new(),
            groove_fx_chain: Vec::new(),
            window_layout: WindowLayoutState::default(),
            overdub: false,
            rec_seq: 0,
            pending_engine_launch: None,
            groove_pattern_bank: crate::groove::GroovePatternBank::default(),
            arrangement: crate::arrangement::Arrangement::default(),
            arrangements: vec![crate::arrange_versions::ArrangementSlot {
                name: "Arrange 1".into(),
                arrangement: crate::arrangement::Arrangement::default(),
            }],
            active_arrangement: 0,
            next_track_id: 9,
            groove_samples_root: String::new(),
            groove_pad_tone: default_groove_pad_tone(),
            groove_pad_punch: default_groove_pad_punch(),
        };
        st.sync_remote_controls();
        st
    }
}

fn clamp_idx(v: i32, len: usize) -> usize {
    v.clamp(0, len.saturating_sub(1) as i32) as usize
}

impl SessionState {
    /// Sincroniza contenedores de remote controls con la cadena actual de cada pista.
    pub fn sync_remote_controls(&mut self) {
        for tr in &mut self.tracks {
            tr.sync_remote_controls();
        }
    }

    /// Resuelve el sentinela TRACK_CURSOR a la pista seleccionada.
    pub fn resolve_track(&self, t: u8) -> usize {
        let idx = if t == TRACK_CURSOR {
            self.selected_track
        } else {
            t as usize
        };
        idx.min(self.tracks.len().saturating_sub(1))
    }

    /// Pista que recibe las notas en vivo (teclado, pads MIDI, audición del
    /// piano roll): la armada. Si hay varias, la primera. El foco del ratón
    /// sobre las pistas no influye.
    pub fn armed_track(&self) -> Option<usize> {
        self.tracks.iter().position(|t| t.arm)
    }

    pub fn resolve_scene(&self, s: u8) -> usize {
        let idx = if s == SCENE_CURSOR {
            self.selected_scene
        } else {
            s as usize
        };
        idx.min(self.scenes.len().saturating_sub(1).max(MAX_SCENES - 1))
    }

    /// Sustituye sentinelas por índices concretos (el motor no conoce el cursor).
    pub fn resolve_cmd(&self, cmd: ControlCmd) -> ControlCmd {
        let t = |x: u8| self.resolve_track(x) as u8;
        let s = |x: u8| self.resolve_scene(x) as u8;
        // Las notas en vivo van SIEMPRE a la pista armada, no al foco del
        // Inspector: mover el ratón por las pistas no debe cambiar qué suena
        // al tocar el piano. Sin pista armada, 0xFF hace que el motor ignore
        // la nota (no cae en la última pista).
        let live = self.armed_track().map(|x| x as u8).unwrap_or(u8::MAX);
        match cmd {
            ControlCmd::LaunchClip { track, scene } => ControlCmd::LaunchClip {
                track: t(track),
                scene: s(scene),
            },
            ControlCmd::CreateClip { track, scene, bars } => ControlCmd::CreateClip {
                track: t(track),
                scene: s(scene),
                bars,
            },
            ControlCmd::StopClip { track } => ControlCmd::StopClip { track: t(track) },
            ControlCmd::LaunchScene { scene } => ControlCmd::LaunchScene { scene: s(scene) },
            ControlCmd::SelectClip { track, scene } => ControlCmd::SelectClip {
                track: t(track),
                scene: s(scene),
            },
            ControlCmd::SetVolume { track, value } => ControlCmd::SetVolume {
                track: t(track),
                value,
            },
            ControlCmd::SetPan { track, value } => ControlCmd::SetPan {
                track: t(track),
                value,
            },
            ControlCmd::ToggleMute { track } => ControlCmd::ToggleMute { track: t(track) },
            ControlCmd::ToggleSolo { track } => ControlCmd::ToggleSolo { track: t(track) },
            ControlCmd::ToggleArm { track } => ControlCmd::ToggleArm { track: t(track) },
            ControlCmd::SetSend { track, send, value } => ControlCmd::SetSend {
                track: t(track),
                send,
                value,
            },
            ControlCmd::LiveNoteOn {
                track: _,
                note,
                vel,
            } => ControlCmd::LiveNoteOn {
                track: live,
                note,
                vel,
            },
            ControlCmd::LiveNoteOff { track: _, note } => {
                ControlCmd::LiveNoteOff { track: live, note }
            }
            ControlCmd::LivePitchBend { track: _, value } => {
                ControlCmd::LivePitchBend { track: live, value }
            }
            ControlCmd::LiveModWheel { track: _, value } => {
                ControlCmd::LiveModWheel { track: live, value }
            }
            ControlCmd::LiveSustain { track: _, value } => {
                ControlCmd::LiveSustain { track: live, value }
            }
            ControlCmd::SetPluginParam {
                track,
                param_idx,
                value,
            } => ControlCmd::SetPluginParam {
                track: t(track),
                param_idx,
                value,
            },
            ControlCmd::SelectPluginParam { track, param_idx } => ControlCmd::SelectPluginParam {
                track: t(track),
                param_idx,
            },
            other => other,
        }
    }

    /// Destino de grabación: (pista, escena, longitud del loop en ticks).
    /// Usa el clip seleccionado, o el cursor si no hay selección.
    pub fn record_target(&self) -> (usize, usize, u32) {
        let (t, s) = self
            .selected_clip
            .unwrap_or((self.selected_track, self.selected_scene));
        let t = t.min(self.tracks.len().saturating_sub(1));
        let s = s.min(MAX_SCENES - 1);
        let bars = self
            .tracks
            .get(t)
            .and_then(|tr| tr.clips.get(s))
            .and_then(|c| c.as_ref())
            .map(|c| c.loop_bars.max(1))
            .unwrap_or(2);
        (t, s, bars as u32 * TICKS_PER_BAR as u32)
    }

    /// Lanza un clip existente: Immediate → Playing, si no → Triggered.
    pub fn launch_clip(&mut self, t: usize, s: usize) {
        // Bitwig: el Launcher toma el control de la pista en cuanto se lanza un clip en ella;
        // el Arranger solo lo recupera con «Switch playback to Arranger».
        if let Some(tr) = self.tracks.get_mut(t) {
            tr.source_mode = crate::arrangement::TrackSourceMode::Launcher;
        }
        let q_global = self.quantize;
        // Una sola ranura sonando por pista (lógica Bitwig/Ableton): al lanzar
        // un clip, los demás de ESA pista se detienen. Las otras pistas no se
        // tocan, así que una escena puede seguir corriendo mientras cambias
        // una pista suelta.
        // Si en esta pista había un clip grabando/encolado, lanzar otro clip
        // debe desarmar el transporte de grabación: una pista, una voz.
        let had_recording_on_track = self
            .tracks
            .get(t)
            .map(|tr| {
                tr.clips.iter().flatten().any(|c| {
                    matches!(
                        c.state,
                        ClipState::Recording | ClipState::RecQueued | ClipState::Overdubbing
                    )
                })
            })
            .unwrap_or(false);
        if had_recording_on_track {
            self.recording = false;
        }

        let target_has_clip = self
            .tracks
            .get(t)
            .and_then(|tr| tr.clips.get(s))
            .map(|c| c.is_some())
            .unwrap_or(false);
        if target_has_clip {
            if let Some(tr) = self.tracks.get_mut(t) {
                for (i, slot) in tr.clips.iter_mut().enumerate() {
                    if i == s {
                        continue;
                    }
                    if let Some(c) = slot {
                        if matches!(
                            c.state,
                            ClipState::Playing
                                | ClipState::Triggered
                                | ClipState::Recording
                                | ClipState::Overdubbing
                                | ClipState::RecQueued
                                | ClipState::Stopping
                        ) {
                            c.state = if q_global == Quantize::Immediate {
                                ClipState::Empty
                            } else {
                                ClipState::Stopping
                            };
                        }
                    }
                }
            }
        }
        if let Some(tr) = self.tracks.get_mut(t) {
            if let Some(clip) = tr.clips.get_mut(s).and_then(|c| c.as_mut()) {
                if clip.muted {
                    return;
                }
                // Toggle: relanzar el clip activo lo detiene.
                if clip.launch_mode == LaunchMode::Toggle
                    && matches!(clip.state, ClipState::Playing | ClipState::Triggered)
                {
                    clip.state = if q_global == Quantize::Immediate {
                        ClipState::Empty
                    } else {
                        ClipState::Stopping
                    };
                    return;
                }
                clip.state = if clip.quantize == Quantize::Immediate {
                    ClipState::Playing
                } else {
                    ClipState::Triggered
                };
                self.playing = true;
                self.selected_clip = Some((t, s));
            }
        }
    }

    /// Lanzar una escena también inicia la grabación en la pista armada cuya ranura de esa
    /// escena está vacía. Si ya hay un clip, la escena solo lo reproduce.
    fn record_on_armed_empty_slot(&mut self, s: usize) {
        if self.recording {
            return;
        }
        let empty_armed = |st: &SessionState, t: usize| {
            st.tracks
                .get(t)
                .map(|tr| tr.arm && tr.clips.get(s).map(|c| c.is_none()).unwrap_or(false))
                .unwrap_or(false)
        };
        let sel = self.selected_track;
        let pick = if empty_armed(self, sel) {
            Some(sel)
        } else {
            (0..self.tracks.len()).find(|&t| empty_armed(self, t))
        };
        if let Some(t) = pick {
            self.selected_track = t;
            self.selected_scene = s;
            self.selected_clip = Some((t, s));
            self.apply_control(ControlCmd::Record);
        }
    }

    pub fn stop_track(&mut self, t: usize) {
        let q = self.quantize;
        if let Some(tr) = self.tracks.get_mut(t) {
            for c in tr.clips.iter_mut().flatten() {
                // Stopping también cuenta: un stop Immediate debe poder cancelar
                // un stop ya encolado (consistente con ClipEngine::queue_stop).
                if matches!(
                    c.state,
                    ClipState::Playing
                        | ClipState::Triggered
                        | ClipState::Recording
                        | ClipState::Overdubbing
                        | ClipState::Stopping
                        | ClipState::RecQueued
                ) {
                    c.state = if q == Quantize::Immediate {
                        ClipState::Empty
                    } else {
                        ClipState::Stopping
                    };
                }
            }
        }
    }

    /// Detiene de inmediato todos los clips activos de una pista.
    ///
    /// Se usa al armar grabación para imponer la regla de Session View:
    /// una pista, una voz. Inspirado en la semántica de hybrid tracks y
    /// clip launching de MAGDA (GPL-3); no se copia código, solo la regla
    /// de comportamiento.
    fn stop_track_now(&mut self, t: usize) {
        if let Some(tr) = self.tracks.get_mut(t) {
            for c in tr.clips.iter_mut().flatten() {
                if matches!(
                    c.state,
                    ClipState::Playing
                        | ClipState::Triggered
                        | ClipState::Recording
                        | ClipState::Overdubbing
                        | ClipState::Stopping
                        | ClipState::RecQueued
                ) {
                    c.state = ClipState::Empty;
                }
            }
        }
    }

    pub fn launch_scene(&mut self, s: usize) {
        // Bitwig: lanzar una escena entrega TODAS las pistas al Launcher.
        for tr in self.tracks.iter_mut() {
            tr.source_mode = crate::arrangement::TrackSourceMode::Launcher;
        }
        // Cambiar de escena detiene TODA la escena anterior, incluidas las
        // pistas cuyo slot en la escena nueva está vacío. Sin esto, esas
        // pistas seguían sonando y la escena se mezclaba con la anterior.
        let q = self.quantize;
        let mut stopped_recording = false;
        for tr in &mut self.tracks {
            for (i, slot) in tr.clips.iter_mut().enumerate() {
                if i == s {
                    continue;
                }
                let Some(c) = slot.as_mut() else {
                    continue;
                };
                if matches!(
                    c.state,
                    ClipState::Playing
                        | ClipState::Triggered
                        | ClipState::Recording
                        | ClipState::Overdubbing
                        | ClipState::RecQueued
                        | ClipState::Stopping
                ) {
                    if matches!(
                        c.state,
                        ClipState::Recording | ClipState::RecQueued | ClipState::Overdubbing
                    ) {
                        stopped_recording = true;
                    }
                    c.state = if q == Quantize::Immediate {
                        ClipState::Empty
                    } else {
                        ClipState::Stopping
                    };
                }
            }
        }
        if stopped_recording {
            self.recording = false;
        }

        for t in 0..self.tracks.len() {
            self.launch_clip(t, s);
        }
        self.selected_scene = s;
    }

    pub fn stop_all(&mut self) {
        for t in 0..self.tracks.len() {
            self.stop_track(t);
        }
        // Stop All también detiene el transporte. El siguiente Play
        // arranca limpio en 1.1 (el motor pone global_ticks = 0).
        self.playing = false;
        self.recording = false;
    }

    /// Reductor central: cualquier ControlCmd (ya resuelto) muta el estado.
    pub fn apply_control(&mut self, cmd: ControlCmd) {
        match cmd {
            ControlCmd::LaunchClip { track, scene } => {
                let t = self.resolve_track(track);
                let s = self.resolve_scene(scene);
                self.launch_clip(t, s);
            }
            ControlCmd::StopClip { track } => {
                let t = self.resolve_track(track);
                // Bitwig: «Stop Clips» de una pista también entrega la pista al Launcher.
                if let Some(tr) = self.tracks.get_mut(t) {
                    tr.source_mode = crate::arrangement::TrackSourceMode::Launcher;
                }
                self.stop_track(t);
            }
            ControlCmd::CreateClip { track, scene, bars } => {
                let t = self.resolve_track(track);
                let s = self.resolve_scene(scene);
                let q = self.quantize;
                let mut empezar_a_grabar = false;
                if let Some(tr) = self.tracks.get_mut(t) {
                    if let Some(slot) = tr.clips.get_mut(s) {
                        // Nunca pisar un clip existente: el pad solo crea en vacío.
                        if slot.is_none() {
                            // Pista ya armada + pad en ranura vacía = arma la
                            // grabación (RecQueued → cuenta atrás en la frontera).
                            empezar_a_grabar = tr.arm;
                            *slot = Some(Clip {
                                name: format!("Clip {}", s + 1),
                                loop_bars: bars.clamp(1, 64),
                                quantize: q,
                                ..Default::default()
                            });
                            if crate::prefs::get(&crate::prefs::ARM_ON_CREATE) {
                                tr.arm = true;
                            }
                        }
                    }
                }
                self.selected_track = t;
                self.selected_scene = s;
                self.selected_clip = Some((t, s));
                if empezar_a_grabar {
                    if self.recording {
                        // Ya se estaba grabando otro clip: se cierra SIN reproducirlo (queda
                        // parado) y la grabación pasa al clip nuevo, con su propia espera.
                        for tr in self.tracks.iter_mut() {
                            for c in tr.clips.iter_mut().flatten() {
                                if matches!(
                                    c.state,
                                    ClipState::Recording
                                        | ClipState::RecQueued
                                        | ClipState::Overdubbing
                                ) {
                                    c.state = ClipState::Empty;
                                }
                            }
                        }
                        self.recording = false; // Record lo vuelve a activar y sube rec_seq
                    }
                    self.apply_control(ControlCmd::Record);
                }
            }
            ControlCmd::LaunchScene { scene } => {
                let s = self.resolve_scene(scene);
                self.launch_scene(s);
                if crate::prefs::get(&crate::prefs::RECORD_ON_SCENE) {
                    self.record_on_armed_empty_slot(s);
                }
            }
            ControlCmd::StopAll => self.stop_all(),
            ControlCmd::Play => self.playing = true,
            ControlCmd::Stop => self.playing = false,
            ControlCmd::Record => {
                // ── M6 grabación en arranger ──
                let arranger_armed = self.tracks.iter().any(|t| {
                    t.arm && t.source_mode == crate::arrangement::TrackSourceMode::Arranger
                });
                if arranger_armed || self.arrangement.record_state.active {
                    self.recording = !self.recording;
                    self.arrangement.record_state.active = self.recording;
                    if self.recording {
                        self.playing = true;
                        self.rec_seq = self.rec_seq.wrapping_add(1);
                        let at = self.arrangement.view.cursor_tick;
                        self.arrangement.record_state.start_tick = at;
                        self.arrangement.record_state.count_in_remaining_bars =
                            self.arrangement.record.count_in_bars;
                        if self.arrangement.record.metronome {
                            self.metronome = true;
                        }
                        if self.arrangement.record.punch_enabled {
                            let lr = self.arrangement.loop_region;
                            self.arrangement.record_state.punch_in_tick = Some(lr.start_tick);
                            self.arrangement.record_state.punch_out_tick = Some(lr.end_tick);
                        } else {
                            self.arrangement.record_state.punch_in_tick = None;
                            self.arrangement.record_state.punch_out_tick = None;
                        }
                        if self.arrangement.record.loop_takes {
                            self.arrangement.record_state.next_take =
                                self.arrangement.record_state.next_take.saturating_add(1);
                        }
                    } else {
                        self.arrangement.record_state.count_in_remaining_bars = 0;
                    }
                    // No caemos al launcher si manda el arranger.
                    if self
                        .tracks
                        .iter()
                        .filter(|t| {
                            t.arm && t.source_mode == crate::arrangement::TrackSourceMode::Arranger
                        })
                        .count()
                        > 0
                        && !self.tracks.iter().any(|t| {
                            t.arm && t.source_mode == crate::arrangement::TrackSourceMode::Launcher
                        })
                    {
                        return;
                    }
                }
                // Arm obligatorio para ARMAR la grabacion; desarmar siempre se
                // permite. Conducta de Session View: Rec solo actua si la pista
                // destino esta armada. Referencia de comportamiento: SceneStack
                // ("Record only enabled when the selected track is armed");
                // concepto reimplementado, no codigo copiado.
                let (rt, _, _) = self.record_target();
                let armed = self.tracks.get(rt).map(|tr| tr.arm).unwrap_or(false);
                if armed || self.recording {
                    self.recording = !self.recording;
                }
                let (t, s, _) = self.record_target();
                if self.recording {
                    // Al armar: crea el clip si el slot está vacío y arranca el
                    // transporte (como el launcher de Bitwig).
                    let q = self.quantize;

                    // Una pista, una voz: si ya había un clip sonando/grabando
                    // en esta pista, se detiene de inmediato antes de armar el
                    // nuevo destino. Regla de Session View inspirada en MAGDA
                    // (GPL-3): hybrid tracks + clip launching.
                    // Overdub sobre un clip que ya tiene contenido (MIDI o audio), estilo
                    // Bitwig: el clip sigue sonando y lo nuevo se suma encima, con el largo del
                    // loop intacto. Si estaba parado, se lanza y la grabación entra con él.
                    let existing = self
                        .tracks
                        .get(t)
                        .filter(|tr| !crate::track::is_groove_track(tr))
                        .and_then(|tr| tr.clips.get(s))
                        .and_then(|c| c.as_ref())
                        .map(|c| {
                            (
                                !c.midi_notes.is_empty() || c.audio_path.is_some(),
                                c.state == ClipState::Playing,
                            )
                        });
                    let overdub_existing = matches!(existing, Some((true, _)));
                    if overdub_existing {
                        if !existing.map(|e| e.1).unwrap_or(false) {
                            self.launch_clip(t, s);
                            self.recording = true; // launch_clip desarma si había toma en la pista
                            self.pending_engine_launch = Some((t, s));
                        }
                    } else {
                        self.stop_track_now(t);
                    }

                    if let Some(tr) = self.tracks.get_mut(t) {
                        if let Some(slot) = tr.clips.get_mut(s) {
                            if slot.is_none() {
                                *slot = Some(Clip {
                                    name: format!("Rec {}", s + 1),
                                    loop_bars: 8,
                                    quantize: q,
                                    ..Default::default()
                                });
                            }
                            // Con quantize ≠ Immediate la captura espera la
                            // frontera: el audio abre la puerta en ese tick.
                            if let Some(c) = slot.as_mut() {
                                c.state = if overdub_existing {
                                    ClipState::Overdubbing
                                } else if q == Quantize::Immediate {
                                    ClipState::Recording
                                } else {
                                    ClipState::RecQueued
                                };
                            }
                        }
                    }
                    self.playing = true;
                    self.selected_clip = Some((t, s));
                    self.rec_seq = self.rec_seq.wrapping_add(1);
                } else if let Some(tr) = self.tracks.get_mut(t) {
                    // Al desarmar, el clip grabado pasa a reproducirse.
                    if let Some(Some(c)) = tr.clips.get_mut(s) {
                        if matches!(
                            c.state,
                            ClipState::Recording | ClipState::RecQueued | ClipState::Overdubbing
                        ) {
                            c.state = ClipState::Playing;
                        }
                    }
                }
            }
            ControlCmd::TapTempo => {} // los timestamps se miden en el hilo de UI (Fase 2)
            ControlCmd::SetTempo { bpm } => self.tempo = (bpm as f64).clamp(20.0, 666.0),
            ControlCmd::SetVolume { track, value } => {
                let t = self.resolve_track(track);
                if let Some(tr) = self.tracks.get_mut(t) {
                    tr.volume = value.clamp(0.0, 1.0);
                }
            }
            ControlCmd::SetPan { track, value } => {
                let t = self.resolve_track(track);
                if let Some(tr) = self.tracks.get_mut(t) {
                    tr.pan = value.clamp(-1.0, 1.0);
                }
            }
            ControlCmd::SetMasterVol { value } => self.master_volume = value.clamp(0.0, 1.0),
            ControlCmd::SetGrooveMasterVol { value } => self.groove_master = value.clamp(0.0, 1.0),
            ControlCmd::SetGrooveFxPitch { value } => self.groove_fx_pitch = value.clamp(0.0, 1.0),
            ControlCmd::SetGrooveFxFilter { value } => {
                self.groove_fx_filter = value.clamp(0.0, 1.0)
            }
            ControlCmd::SetGrooveFxPerform { value } => {
                self.groove_fx_perform = value.clamp(0.0, 1.0)
            }
            ControlCmd::SetFxReturnMode { mode } => self.fx_return_mode = mode.min(FX_RETURN_DRIVE),
            ControlCmd::SetFxReturnLevel { value } => self.fx_return_level = value.clamp(0.0, 1.0),
            ControlCmd::SetFxReturnTime { value } => self.fx_return_time = value.clamp(0.0, 1.0),
            ControlCmd::SetFxReturnTone { value } => self.fx_return_tone = value.clamp(0.0, 1.0),
            ControlCmd::ToggleMute { track } => {
                let t = self.resolve_track(track);
                if let Some(tr) = self.tracks.get_mut(t) {
                    tr.mute = !tr.mute;
                }
            }
            ControlCmd::ToggleSolo { track } => {
                let t = self.resolve_track(track);
                if let Some(tr) = self.tracks.get_mut(t) {
                    tr.solo = !tr.solo;
                }
            }
            ControlCmd::ToggleArm { track } => {
                let t = self.resolve_track(track);
                if let Some(tr) = self.tracks.get_mut(t) {
                    tr.arm = !tr.arm;
                }
            }
            ControlCmd::SelectTrack { delta } => {
                self.selected_track =
                    clamp_idx(self.selected_track as i32 + delta as i32, self.tracks.len())
            }
            ControlCmd::SelectScene { delta } => {
                self.selected_scene =
                    clamp_idx(self.selected_scene as i32 + delta as i32, self.scenes.len())
            }
            ControlCmd::SelectClip { track, scene } => {
                let t = self.resolve_track(track);
                let s = self.resolve_scene(scene);
                self.selected_track = t;
                self.selected_scene = s;
                self.selected_clip = Some((t, s));
            }
            ControlCmd::DeviceParam { param, value } => {
                if (param as usize) < 8 {
                    self.device_params[param as usize] = value.clamp(0.0, 1.0);
                }
            }
            ControlCmd::SetMode { mode } => self.ctrl_mode = mode,
            ControlCmd::SetSend { track, send, value } => {
                let t = self.resolve_track(track);
                if let Some(tr) = self.tracks.get_mut(t) {
                    if (send as usize) < 4 {
                        tr.sends[send as usize] = value.clamp(0.0, 1.0);
                    }
                }
            }
            ControlCmd::FillToggle => self.fill_mode = !self.fill_mode,
            ControlCmd::GrooveToggle => self.groove_enabled = !self.groove_enabled,
            // Las notas en vivo no mutan el estado: van directas al audio.
            ControlCmd::LiveNoteOn { .. }
            | ControlCmd::LiveNoteOff { .. }
            | ControlCmd::LivePitchBend { .. }
            | ControlCmd::LiveModWheel { .. }
            | ControlCmd::LiveSustain { .. }
            | ControlCmd::SelectPluginParam { .. } => {} // solo feedback visual
            // Fase 3G: setear valor de parámetro del plugin.
            ControlCmd::SetPluginParam {
                track,
                param_idx,
                value,
            } => {
                if let Some(tr) = self.tracks.get_mut(track as usize) {
                    if let Some((_, _, v)) = tr.plugin_params.get_mut(param_idx as usize) {
                        *v = value.clamp(0.0, 1.0);
                    }
                }
            }
            ControlCmd::LivePadOn { .. } | ControlCmd::LivePadOff { .. } => {}
            ControlCmd::ToggleMetronome => {
                self.metronome = !self.metronome;
                self.metronome_mode = if self.metronome { 0 } else { 2 };
            }
            // Fase 4: el motor de Caja consume estos comandos.
            ControlCmd::CajaPattern { .. }
            | ControlCmd::CajaStep { .. }
            | ControlCmd::CajaBpm { .. } => {}
            // Remote page cycling se resuelve en SessionShared con acceso a remote controls.
            ControlCmd::RemotePageDelta { .. } => {}
            // ── M8 Arranger / controladores ──
            ControlCmd::ToggleArranger => {} // app_mode vive en UI; shared.view_mode refleja en SessionShared
            ControlCmd::ToggleGrooveMachine => {}
            ControlCmd::ToggleLoop => {
                let l = &mut self.arrangement.loop_region;
                l.enabled = !l.enabled;
            }
            ControlCmd::MarkerPrev => move_cursor_to_marker(self, -1),
            ControlCmd::MarkerNext => move_cursor_to_marker(self, 1),
            ControlCmd::JumpToMarker { index } => {
                if let Some(m) = self.arrangement.markers.get(index as usize) {
                    self.arrangement.view.cursor_tick = m.tick;
                }
            }
            ControlCmd::AddMarker => {
                let id = self.arrangement.alloc_id();
                let tick = self.arrangement.view.cursor_tick;
                self.arrangement.markers.push(crate::arrangement::Marker {
                    id,
                    tick,
                    name: format!("Marcador {}", id),
                    color: [200, 160, 60],
                });
                self.arrangement.markers.sort_by_key(|m| m.tick);
            }
            ControlCmd::RemoveMarker { index } => {
                if index as usize >= self.arrangement.markers.len() {
                } else {
                    self.arrangement.markers.remove(index as usize);
                }
            }
            ControlCmd::CursorLeft => cursor_nudge(self, -1),
            ControlCmd::CursorRight => cursor_nudge(self, 1),
            ControlCmd::CursorLeftBar => {
                let step = crate::TICKS_PER_BAR as i64;
                self.arrangement.view.cursor_tick =
                    (self.arrangement.view.cursor_tick as i64 - step).max(0) as u64;
            }
            ControlCmd::CursorRightBar => {
                self.arrangement.view.cursor_tick = self
                    .arrangement
                    .view
                    .cursor_tick
                    .saturating_add(crate::TICKS_PER_BAR);
            }
            ControlCmd::CursorHome => {
                self.arrangement.view.cursor_tick = 0;
            }
            ControlCmd::SetSnap { snap } => {
                self.arrangement.view.grid.snap = snap_from_u8(snap);
            }
            ControlCmd::SetArrangerTool { tool } => {
                self.arrangement.view.tool = tool_from_u8(tool);
            }
            ControlCmd::SetSourceMode { track, mode } => {
                let t = self.resolve_track(track);
                if let Some(tr) = self.tracks.get_mut(t) {
                    tr.source_mode = if mode == 1 {
                        crate::arrangement::TrackSourceMode::Arranger
                    } else {
                        crate::arrangement::TrackSourceMode::Launcher
                    };
                }
            }
            ControlCmd::PassScene { scene, repeats } => {
                let s = self.resolve_scene(scene);
                let _ = s;
                let _ = repeats;
            } // aplicado en SessionShared::apply_control (necesita arrange_engine)
            ControlCmd::ArrangerDuplicate
            | ControlCmd::ArrangerSplit
            | ControlCmd::ArrangerJoin
            | ControlCmd::ArrangerMute => {} // edición arranger en UI; comando disponible para controlador
            ControlCmd::Undo | ControlCmd::Redo => {} // historial global en UI
            ControlCmd::ZoomIn => {
                self.arrangement.view.zoom_x = (self.arrangement.view.zoom_x * 1.25).min(0.5);
            }
            ControlCmd::ZoomOut => {
                self.arrangement.view.zoom_x = (self.arrangement.view.zoom_x * 0.8).max(0.002);
            }
            ControlCmd::AutomationTouchEnd => {}
        }
    }
}

// Límite duro del modelo (el banco POD del audio es de tamaño fijo).
impl SessionState {
    pub fn push_track(&mut self, mut t: Track) -> bool {
        if self.tracks.len() >= MAX_TRACKS {
            return false;
        }
        if t.id == 0 {
            t.id = self.next_track_id.max(1);
        }
        if t.id >= self.next_track_id {
            self.next_track_id = t.id.saturating_add(1);
        }
        self.tracks.push(t);
        true
    }
    pub fn push_scene(&mut self, s: Scene) -> bool {
        if self.scenes.len() >= MAX_SCENES {
            return false;
        }
        self.scenes.push(s);
        true
    }
    /// Elimina una escena y desplaza a la izquierda los clips de todas las
    /// pistas (clips es un array indexado por escena). false si es la ultima.
    pub fn remove_scene(&mut self, idx: usize) -> bool {
        if self.scenes.len() <= 1 || idx >= self.scenes.len() {
            return false;
        }
        self.scenes.remove(idx);
        for tr in self.tracks.iter_mut() {
            for s in idx..MAX_SCENES - 1 {
                tr.clips[s] = tr.clips[s + 1].take();
            }
            tr.clips[MAX_SCENES - 1] = None;
        }
        if self.selected_scene >= self.scenes.len() {
            self.selected_scene = self.scenes.len() - 1;
        }
        self.selected_clip = match self.selected_clip {
            Some((_t, s)) if s == idx => None,
            Some((t, s)) if s > idx => Some((t, s - 1)),
            other => other,
        };
        true
    }

    /// Insertar tiempo en el arranger: desplaza clips, marcadores, loop y automatización de timeline.
    /// No toca el launcher (clips en escenas).
    pub fn insert_time(&mut self, at_tick: u64, len_tick: u64) {
        self.arrangement.insert_time(at_tick, len_tick);
        for tr in &mut self.tracks {
            for lane in &mut tr.automation {
                for p in &mut lane.points {
                    if p.tick >= at_tick {
                        p.tick = p.tick.saturating_add(len_tick);
                    }
                }
            }
        }
    }

    pub fn delete_time(&mut self, at_tick: u64, len_tick: u64) {
        self.arrangement.delete_time(at_tick, len_tick);
        let end = at_tick.saturating_add(len_tick);
        for tr in &mut self.tracks {
            for lane in &mut tr.automation {
                lane.points.retain(|p| !(p.tick >= at_tick && p.tick < end));
                for p in &mut lane.points {
                    if p.tick >= end {
                        p.tick -= len_tick;
                    }
                }
            }
        }
    }

    pub fn set_clip(&mut self, t: usize, s: usize, c: Clip) {
        if let Some(tr) = self.tracks.get_mut(t) {
            if let Some(slot) = tr.clips.get_mut(s) {
                *slot = Some(c);
            }
        }
    }

    /// Actualiza el catálogo de parámetros asignables para un dispositivo.
    /// Preserva valores ya conocidos por param_id para no pisar ediciones en vivo.
    pub fn set_remote_device_params(
        &mut self,
        track: usize,
        device: DeviceRef,
        params: Vec<(String, String, f32)>,
    ) {
        let Some(tr) = self.tracks.get_mut(track) else {
            return;
        };
        tr.sync_remote_controls();
        let Some(c) = tr.remote_controls.container_mut(device) else {
            return;
        };
        let mut merged = Vec::with_capacity(params.len());
        for (id, name, mut value) in params {
            if let Some((_, _, old)) = c.params.iter().find(|(pid, _, _)| pid == &id) {
                value = *old;
            }
            merged.push((id, name, value));
        }
        c.params = merged;
    }

    /// Aplica un comando estructural de remote controls. Devuelve updates de parámetros.
    pub fn apply_remote_cmd(&mut self, cmd: RemoteCmd) -> Vec<RemoteParamUpdate> {
        match cmd {
            RemoteCmd::SetMacroValue {
                track,
                device,
                page,
                slot,
                value,
            } => {
                let Some(tr) = self.tracks.get_mut(track) else {
                    return Vec::new();
                };
                tr.sync_remote_controls();
                let Some(container) = tr.remote_controls.container_mut(device) else {
                    return Vec::new();
                };
                let Some(p) = container.pages.get_mut(page) else {
                    return Vec::new();
                };
                let Some(slt) = p.slots.get_mut(slot) else {
                    return Vec::new();
                };
                slt.value = value.clamp(0.0, 1.0);
                macro_param_updates(track, slt)
            }
            RemoteCmd::AddPage { track, device } => {
                if let Some(tr) = self.tracks.get_mut(track) {
                    tr.sync_remote_controls();
                    let pid = tr.remote_controls.alloc_id();
                    if let Some(c) = tr.remote_controls.container_mut(device) {
                        let name = format!("Page {}", c.pages.len() + 1);
                        c.pages
                            .push(crate::remote::RemoteControlPage::new(pid, name));
                        c.active_page = c.pages.len().saturating_sub(1);
                    }
                }
                Vec::new()
            }
            RemoteCmd::RemovePage {
                track,
                device,
                page,
            } => {
                if let Some(tr) = self.tracks.get_mut(track) {
                    tr.sync_remote_controls();
                    if let Some(c) = tr.remote_controls.container_mut(device) {
                        if c.pages.len() > 1 && page < c.pages.len() {
                            c.pages.remove(page);
                            c.active_page = c.active_page.min(c.pages.len().saturating_sub(1));
                        }
                    }
                }
                Vec::new()
            }
            RemoteCmd::RenamePage {
                track,
                device,
                page,
                name,
            } => {
                if let Some(tr) = self.tracks.get_mut(track) {
                    if let Some(c) = tr.remote_controls.container_mut(device) {
                        if let Some(p) = c.pages.get_mut(page) {
                            p.name = name;
                        }
                    }
                }
                Vec::new()
            }
            RemoteCmd::SetMacroName {
                track,
                device,
                page,
                slot,
                name,
            } => {
                if let Some(tr) = self.tracks.get_mut(track) {
                    if let Some(c) = tr.remote_controls.container_mut(device) {
                        if let Some(p) = c.pages.get_mut(page) {
                            if let Some(s) = p.slots.get_mut(slot) {
                                s.name = name;
                            }
                        }
                    }
                }
                Vec::new()
            }
            RemoteCmd::AddOrUpdateMapping {
                track,
                device,
                page,
                slot,
                mapping,
            } => {
                if let Some(tr) = self.tracks.get_mut(track) {
                    if let Some(c) = tr.remote_controls.container_mut(device) {
                        if let Some(p) = c.pages.get_mut(page) {
                            if let Some(s) = p.slots.get_mut(slot) {
                                let mut m = mapping;
                                m.min = m.min.clamp(0.0, 1.0);
                                m.max = m.max.clamp(0.0, 1.0);
                                s.add_or_update_mapping(m);
                                return macro_param_updates(track, s);
                            }
                        }
                    }
                }
                Vec::new()
            }
            RemoteCmd::RemoveMapping {
                track,
                device,
                page,
                slot,
                target,
            } => {
                if let Some(tr) = self.tracks.get_mut(track) {
                    if let Some(c) = tr.remote_controls.container_mut(device) {
                        if let Some(p) = c.pages.get_mut(page) {
                            if let Some(s) = p.slots.get_mut(slot) {
                                s.remove_mapping(&target);
                            }
                        }
                    }
                }
                Vec::new()
            }
            RemoteCmd::ClearMappings {
                track,
                device,
                page,
                slot,
            } => {
                if let Some(tr) = self.tracks.get_mut(track) {
                    if let Some(c) = tr.remote_controls.container_mut(device) {
                        if let Some(p) = c.pages.get_mut(page) {
                            if let Some(s) = p.slots.get_mut(slot) {
                                s.mappings.clear();
                            }
                        }
                    }
                }
                Vec::new()
            }
            RemoteCmd::SetMidiBinding {
                track,
                device,
                page,
                slot,
                binding,
            } => {
                if let Some(tr) = self.tracks.get_mut(track) {
                    if let Some(c) = tr.remote_controls.container_mut(device) {
                        if let Some(p) = c.pages.get_mut(page) {
                            if let Some(s) = p.slots.get_mut(slot) {
                                s.midi_binding = binding;
                            }
                        }
                    }
                }
                Vec::new()
            }
            RemoteCmd::SetActiveDevice { track, device } => {
                if let Some(tr) = self.tracks.get_mut(track) {
                    tr.sync_remote_controls();
                    if tr.remote_controls.container_ref(device).is_some() {
                        tr.remote_controls.active_device = Some(device);
                    }
                }
                Vec::new()
            }
            RemoteCmd::SetActivePage {
                track,
                device,
                page,
            } => {
                if let Some(tr) = self.tracks.get_mut(track) {
                    if let Some(c) = tr.remote_controls.container_mut(device) {
                        if page < c.pages.len() {
                            c.active_page = page;
                        }
                    }
                }
                Vec::new()
            }
        }
    }

    /// Aplica un comando estructural de modulación (UI/control thread).
    /// No devuelve updates: el valor efectivo se calcula en el motor cada bloque.
    pub fn apply_mod_cmd(&mut self, cmd: ModCmd) {
        use crate::modulation::ModCmd as C;
        let Some(tr) = self.tracks.get_mut(match &cmd {
            C::AddSource { track, .. }
            | C::RemoveSource { track, .. }
            | C::SetSourceName { track, .. }
            | C::SetSourceEnabled { track, .. }
            | C::SetSourceParams { track, .. }
            | C::AddOrUpdateRouting { track, .. }
            | C::RemoveRouting { track, .. }
            | C::SetRoutingAmount { track, .. }
            | C::SetRoutingCurve { track, .. }
            | C::SetRoutingEnabled { track, .. }
            | C::ClearSourceRoutings { track, .. } => *track,
        }) else {
            return;
        };
        let patch = &mut tr.modulation;
        match cmd {
            C::AddSource { kind, .. } => {
                patch.add_source(kind);
            }
            C::RemoveSource { id, .. } => {
                patch.remove_source(id);
            }
            C::SetSourceName { id, name, .. } => {
                if let Some(s) = patch.sources.iter_mut().find(|s| s.id == id) {
                    s.name = name;
                }
            }
            C::SetSourceEnabled { id, enabled, .. } => {
                if let Some(s) = patch.sources.iter_mut().find(|s| s.id == id) {
                    s.enabled = enabled;
                }
            }
            C::SetSourceParams { id, mut params, .. } => {
                params.clamp_all();
                if let Some(s) = patch.sources.iter_mut().find(|s| s.id == id) {
                    s.params = params;
                }
            }
            C::AddOrUpdateRouting { routing, .. } => {
                patch.add_or_update_routing(routing);
            }
            C::RemoveRouting { id, .. } => {
                patch.remove_routing(id);
            }
            C::SetRoutingAmount { id, amount, .. } => {
                if let Some(r) = patch.routings.iter_mut().find(|r| r.id == id) {
                    r.amount = amount.clamp(-1.0, 1.0);
                }
            }
            C::SetRoutingCurve { id, curve, .. } => {
                if let Some(r) = patch.routings.iter_mut().find(|r| r.id == id) {
                    r.curve = curve;
                }
            }
            C::SetRoutingEnabled { id, enabled, .. } => {
                if let Some(r) = patch.routings.iter_mut().find(|r| r.id == id) {
                    r.enabled = enabled;
                }
            }
            C::ClearSourceRoutings { source_id, .. } => {
                patch.clear_source_routings(source_id);
            }
        }
    }
}

#[cfg(test)]
mod create_clip_state_tests {
    use super::*;

    #[test]
    fn crear_en_slot_vacio_selecciona_y_arma() {
        let mut st = SessionState::default();
        assert!(st.tracks[2].clips[3].is_none());
        st.apply_control(ControlCmd::CreateClip {
            track: 2,
            scene: 3,
            bars: 4,
        });
        let c = st.tracks[2].clips[3].as_ref().expect("clip creado");
        assert_eq!(c.loop_bars, 4);
        assert!(st.tracks[2].arm);
        assert_eq!(st.selected_clip, Some((2, 3)));
        // Crear no arranca el transporte: solo prepara el slot.
        assert!(!st.playing);
    }

    #[test]
    fn crear_no_pisa_un_clip_existente() {
        let mut st = SessionState::default();
        st.set_clip(
            1,
            1,
            Clip {
                name: "Mío".into(),
                loop_bars: 8,
                ..Default::default()
            },
        );
        st.apply_control(ControlCmd::CreateClip {
            track: 1,
            scene: 1,
            bars: 2,
        });
        let c = st.tracks[1].clips[1].as_ref().unwrap();
        assert_eq!(c.name, "Mío");
        assert_eq!(c.loop_bars, 8);
    }

    #[test]
    fn crear_resuelve_los_cursores() {
        let mut st = SessionState::default();
        st.selected_track = 4;
        st.selected_scene = 6;
        st.apply_control(ControlCmd::CreateClip {
            track: TRACK_CURSOR,
            scene: SCENE_CURSOR,
            bars: 2,
        });
        assert!(st.tracks[4].clips[6].is_some());
    }
}

#[cfg(test)]
mod una_ranura_por_pista_tests {
    use super::*;

    fn clip(name: &str) -> Clip {
        Clip {
            name: name.into(),
            quantize: Quantize::Immediate,
            ..Default::default()
        }
    }

    #[test]
    fn lanzar_otro_clip_de_la_misma_pista_detiene_el_anterior() {
        let mut st = SessionState::default();
        st.quantize = Quantize::Immediate;
        st.set_clip(0, 0, clip("A"));
        st.set_clip(0, 1, clip("B"));
        st.launch_clip(0, 0);
        assert_eq!(
            st.tracks[0].clips[0].as_ref().unwrap().state,
            ClipState::Playing
        );
        st.launch_clip(0, 1);
        assert_eq!(
            st.tracks[0].clips[1].as_ref().unwrap().state,
            ClipState::Playing
        );
        assert_eq!(
            st.tracks[0].clips[0].as_ref().unwrap().state,
            ClipState::Empty
        );
    }

    #[test]
    fn cambiar_una_pista_no_toca_las_demas_de_la_escena() {
        let mut st = SessionState::default();
        st.quantize = Quantize::Immediate;
        for t in 0..3 {
            st.set_clip(t, 1, clip("escena2"));
            st.set_clip(t, 2, clip("escena3"));
        }
        st.launch_scene(1);
        st.launch_clip(0, 2);
        assert_eq!(
            st.tracks[0].clips[2].as_ref().unwrap().state,
            ClipState::Playing
        );
        assert_eq!(
            st.tracks[0].clips[1].as_ref().unwrap().state,
            ClipState::Empty
        );
        for t in 1..3 {
            assert_eq!(
                st.tracks[t].clips[1].as_ref().unwrap().state,
                ClipState::Playing
            );
        }
    }

    #[test]
    fn con_quantize_el_anterior_queda_stopping() {
        let mut st = SessionState::default();
        st.quantize = Quantize::One;
        st.set_clip(0, 0, clip("A"));
        st.set_clip(0, 1, clip("B"));
        st.launch_clip(0, 0);
        st.launch_clip(0, 1);
        assert_eq!(
            st.tracks[0].clips[0].as_ref().unwrap().state,
            ClipState::Stopping
        );
    }

    #[test]
    fn lanzar_un_slot_vacio_no_detiene_lo_que_suena() {
        let mut st = SessionState::default();
        st.quantize = Quantize::Immediate;
        st.set_clip(0, 0, clip("A"));
        st.launch_clip(0, 0);
        st.launch_clip(0, 5);
        assert_eq!(
            st.tracks[0].clips[0].as_ref().unwrap().state,
            ClipState::Playing
        );
    }

    #[test]
    fn lanzar_escena_detiene_la_anterior_aunque_el_slot_este_vacio() {
        let mut st = SessionState::default();
        st.quantize = Quantize::Immediate;
        // Escena 0: clips en las pistas 0 y 2.
        st.set_clip(0, 0, clip("A0"));
        st.set_clip(2, 0, clip("A2"));
        st.launch_scene(0);
        assert_eq!(
            st.tracks[0].clips[0].as_ref().unwrap().state,
            ClipState::Playing
        );
        assert_eq!(
            st.tracks[2].clips[0].as_ref().unwrap().state,
            ClipState::Playing
        );

        // Escena 1: solo pista 0; la pista 2 queda vacía.
        st.set_clip(0, 1, clip("B0"));
        st.launch_scene(1);

        assert_eq!(
            st.tracks[0].clips[0].as_ref().unwrap().state,
            ClipState::Empty
        );
        assert_eq!(
            st.tracks[0].clips[1].as_ref().unwrap().state,
            ClipState::Playing
        );
        assert_eq!(
            st.tracks[2].clips[0].as_ref().unwrap().state,
            ClipState::Empty,
            "la escena anterior debe pararse aunque el slot destino esté vacío"
        );
    }

    #[test]
    fn cambio_de_escena_cuantizado_deja_stopping_resoluble() {
        let mut st = SessionState::default();
        st.quantize = Quantize::Immediate;
        st.set_clip(0, 0, clip("A0"));
        st.set_clip(1, 0, clip("A1"));
        st.launch_scene(0);

        st.set_clip(0, 1, clip("B0")); // pista 1 vacía en la escena nueva
        st.quantize = Quantize::One;
        st.launch_scene(1);

        assert_eq!(
            st.tracks[1].clips[0].as_ref().unwrap().state,
            ClipState::Stopping
        );

        st.quantize = Quantize::Immediate;
        st.stop_track(1);
        assert_eq!(
            st.tracks[1].clips[0].as_ref().unwrap().state,
            ClipState::Empty
        );
    }
}

#[cfg(test)]
mod rec_queued_tests {
    use super::*;

    #[test]
    fn record_con_quantize_queda_en_cola() {
        let mut st = SessionState::default();
        // Record solo actúa si la pista destino está armada (regla de Session View).
        let sel = st.selected_track;
        st.tracks[sel].arm = true;
        st.quantize = Quantize::One;
        st.apply_control(ControlCmd::Record);
        let (t, s, _) = st.record_target();
        let c = st.tracks[t].clips[s].as_ref().unwrap();
        assert_eq!(c.state, ClipState::RecQueued);
        assert!(st.recording, "queda armado aunque aún no capture");
        assert!(st.playing);
    }

    #[test]
    fn record_inmediato_graba_ya() {
        let mut st = SessionState::default();
        // Record solo actúa si la pista destino está armada (regla de Session View).
        let sel = st.selected_track;
        st.tracks[sel].arm = true;
        st.quantize = Quantize::Immediate;
        st.apply_control(ControlCmd::Record);
        let (t, s, _) = st.record_target();
        assert_eq!(
            st.tracks[t].clips[s].as_ref().unwrap().state,
            ClipState::Recording
        );
    }

    #[test]
    fn desarmar_pasa_el_clip_a_playing() {
        let mut st = SessionState::default();
        // Record solo actúa si la pista destino está armada (regla de Session View).
        let sel = st.selected_track;
        st.tracks[sel].arm = true;
        st.quantize = Quantize::One;
        st.apply_control(ControlCmd::Record);
        st.apply_control(ControlCmd::Record);
        let (t, s, _) = st.record_target();
        assert_eq!(
            st.tracks[t].clips[s].as_ref().unwrap().state,
            ClipState::Playing
        );
        assert!(!st.recording);
    }

    #[test]
    fn stop_cancela_la_grabacion_en_cola() {
        let mut st = SessionState::default();
        // Record solo actúa si la pista destino está armada (regla de Session View).
        let sel = st.selected_track;
        st.tracks[sel].arm = true;
        st.quantize = Quantize::One;
        st.apply_control(ControlCmd::Record);
        let (t, s, _) = st.record_target();
        st.stop_track(t);
        assert_eq!(
            st.tracks[t].clips[s].as_ref().unwrap().state,
            ClipState::Stopping
        );
    }
}

#[cfg(test)]
mod live_routing_tests {
    use super::*;

    #[test]
    fn las_notas_en_vivo_van_a_la_pista_armada_y_no_al_foco() {
        let mut st = SessionState::default();
        st.selected_track = 1;
        st.tracks[4].arm = true;
        let resolved = st.resolve_cmd(ControlCmd::LiveNoteOn {
            track: TRACK_CURSOR,
            note: 60,
            vel: 100,
        });
        match resolved {
            ControlCmd::LiveNoteOn { track, .. } => assert_eq!(track, 4),
            other => panic!("comando inesperado: {other:?}"),
        }
        // Aunque el foco del Inspector cambie, la nota sigue yendo a la armada.
        st.selected_track = 2;
        match st.resolve_cmd(ControlCmd::LiveNoteOff {
            track: TRACK_CURSOR,
            note: 60,
        }) {
            ControlCmd::LiveNoteOff { track, .. } => assert_eq!(track, 4),
            other => panic!("comando inesperado: {other:?}"),
        }
    }

    #[test]
    fn sin_pista_armada_la_nota_no_cae_en_la_ultima_pista() {
        let mut st = SessionState::default();
        for tr in &mut st.tracks {
            tr.arm = false;
        }
        match st.resolve_cmd(ControlCmd::LiveNoteOn {
            track: TRACK_CURSOR,
            note: 60,
            vel: 100,
        }) {
            ControlCmd::LiveNoteOn { track, .. } => assert_eq!(track, u8::MAX),
            other => panic!("comando inesperado: {other:?}"),
        }
    }
}

fn snap_from_u8(v: u8) -> crate::arrangement::Snap {
    match v {
        0 => crate::arrangement::Snap::Bar,
        1 => crate::arrangement::Snap::Beat,
        2 => crate::arrangement::Snap::Half,
        3 => crate::arrangement::Snap::Quarter,
        4 => crate::arrangement::Snap::Eighth,
        5 => crate::arrangement::Snap::Sixteenth,
        6 => crate::arrangement::Snap::ThirtySecond,
        7 => crate::arrangement::Snap::Triplet,
        _ => crate::arrangement::Snap::Off,
    }
}

fn tool_from_u8(v: u8) -> crate::arrangement::ArrangerTool {
    match v {
        1 => crate::arrangement::ArrangerTool::Pencil,
        2 => crate::arrangement::ArrangerTool::Blade,
        3 => crate::arrangement::ArrangerTool::Eraser,
        4 => crate::arrangement::ArrangerTool::Mute,
        _ => crate::arrangement::ArrangerTool::Pointer,
    }
}

fn cursor_nudge(st: &mut SessionState, dir: i64) {
    let step = if st.arrangement.view.grid.off {
        1
    } else {
        st.arrangement.view.grid.snap.ticks().max(1)
    } as i64;
    st.arrangement.view.cursor_tick =
        (st.arrangement.view.cursor_tick as i64 + dir * step).max(0) as u64;
}

fn move_cursor_to_marker(st: &mut SessionState, dir: i64) {
    let cur = st.arrangement.view.cursor_tick;
    let next = if dir < 0 {
        st.arrangement
            .markers
            .iter()
            .rev()
            .find(|m| m.tick < cur)
            .map(|m| m.tick)
    } else {
        st.arrangement
            .markers
            .iter()
            .find(|m| m.tick > cur)
            .map(|m| m.tick)
    };
    if let Some(t) = next {
        st.arrangement.view.cursor_tick = t;
    }
}
