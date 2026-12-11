// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! Clip y su máquina de estados (Session View de Bitwig).
use crate::{PPQ, TICKS_PER_BAR};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClipState {
    Empty,
    Triggered, // esperando al siguiente punto de quantize para arrancar
    Playing,
    Stopping,    // fade-out o wait-to-end antes de detenerse
    Recording,   // grabando audio o MIDI en slot vacío
    Overdubbing, // grabando sobre clip existente
    RecQueued,   // armado: espera la frontera de cuantización para grabar
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LaunchMode {
    Trigger,
    Toggle,
    Gate,
    Legato,
    Repeat,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FollowAction {
    None,
    Next,
    Previous,
    First,
    Last,
    Stop,
    Random,
    Again,
    JumpTo(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Quantize {
    Immediate,
    Eighth,
    Quarter,
    Half,
    One,
    Two,
    Four,
    Eight, // en barras
    /// Subdivisiones finas: 1/16 y 1/32 de negra.
    Sixteenth,
    ThirtySecond,
}

impl Quantize {
    /// Rejilla en ticks (480 PPQ). Immediate = 0 (sin espera).
    pub fn ticks(self) -> u64 {
        match self {
            Quantize::Immediate => 0,
            Quantize::ThirtySecond => (PPQ / 8) as u64,
            Quantize::Sixteenth => (PPQ / 4) as u64,
            Quantize::Eighth => (PPQ / 2) as u64,
            Quantize::Quarter => PPQ as u64,
            Quantize::Half => (PPQ * 2) as u64,
            Quantize::One => TICKS_PER_BAR,
            Quantize::Two => TICKS_PER_BAR * 2,
            Quantize::Four => TICKS_PER_BAR * 4,
            Quantize::Eight => TICKS_PER_BAR * 8,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Clip {
    pub state: ClipState,
    pub launch_mode: LaunchMode,
    pub follow_action: FollowAction,
    pub follow_bars: u8, // después de N barras → follow_action (0 = usar loop_count)
    pub quantize: Quantize,
    pub loop_bars: u8,  // longitud del loop
    pub loop_count: u8, // veces a repetir (0 = infinito)
    pub name: String,
    pub color: [u8; 3],
    pub audio_path: Option<String>,
    pub midi_notes: Vec<MidiNote>, // Fase 2: reproducción real
    /// LEGACY: probabilidad a nivel clip. Se mantiene por compatibilidad serde;
    /// el motor ya no la usa. Al migrar, se aplica a las notas.
    #[serde(default = "default_probability")]
    pub probability: f32,
    /// Offset (segundos) donde empieza el loop dentro del archivo. 0 = principio.
    #[serde(default)]
    pub loop_start_sec: f32,
    /// Mute de clip (lanzadera): el clip existe pero no suena al lanzarse.
    #[serde(default)]
    pub muted: bool,
    /// Semilla para randomness reproducible de notas/operadores.
    #[serde(default)]
    pub seed: u64,
    /// Groove Machine only: slot contient `PatternSequenceClip`; other tracks ignore.
    #[serde(default)]
    pub groove_sequence: Option<crate::groove::PatternSequenceClip>,
    /// Automatización de clip (Lote 2): viaja al arranger al capturar/pasar escena.
    #[serde(default)]
    pub automation: Vec<crate::arrangement::AutomationLane>,
    /// Velocidad de reproducción de audio (1.0 = normal). Base para warp/stretch.
    #[serde(default = "default_playback_rate")]
    pub playback_rate: f32,
    /// Conservar tono al cambiar velocidad (futuro time-stretch real).
    #[serde(default = "default_true")]
    pub preserve_pitch: bool,
    /// Warp markers básicos (source_tick, local_tick).
    #[serde(default)]
    pub warp_markers: Vec<crate::arrangement::WarpMarker>,
    /// Patrón de repetición por pasadas de loop (1..=8). Default = loop constante.
    #[serde(default)]
    pub loop_steps: crate::loop_steps::LoopSteps,
}

impl Clip {
    /// Pone (o reemplaza) un punto de automatización en el lane de `target`, creando el lane
    /// si no existe. Mantiene los puntos ordenados por tick.
    pub fn set_automation_point(
        &mut self,
        target: crate::arrangement::AutomationTarget,
        tick: u64,
        value: f32,
        curve: crate::arrangement::Curve,
    ) {
        let idx = match self.automation.iter().position(|l| l.target == target) {
            Some(i) => i,
            None => {
                self.automation
                    .push(crate::arrangement::AutomationLane::new(target));
                self.automation.len() - 1
            }
        };
        let lane = &mut self.automation[idx];
        let point = crate::arrangement::AutomationPoint { tick, value, curve };
        match lane.points.iter().position(|p| p.tick == tick) {
            Some(i) => lane.points[i] = point,
            None => {
                lane.points.push(point);
                lane.points.sort_by_key(|p| p.tick);
            }
        }
    }

    /// Longitud efectiva del clip: `groove_sequence`, no `loop_bars`, si existe.
    pub fn groove_loop_ticks(&self) -> u32 {
        self.groove_sequence
            .as_ref()
            .map(|g| g.length_ticks.max(1).min(u32::MAX as u64) as u32)
            .unwrap_or(0)
    }

    /// Longitud efectiva para ClipLaunch/Arranger (compás MIDI/audio o Groove).
    pub fn effective_loop_ticks(&self) -> u64 {
        if let Some(g) = &self.groove_sequence {
            g.length_ticks.max(1)
        } else {
            self.loop_bars.max(1) as u64 * TICKS_PER_BAR
        }
    }

    /// Cuantiza el inicio del clip de audio al grid (snap de loop_start_sec).
    pub fn quantize_audio_start_to_grid(&mut self, tempo_bpm: f64, grid: crate::clip::Quantize) {
        let grid_ticks = grid.ticks();
        if grid_ticks == 0 {
            self.loop_start_sec = 0.0;
            return;
        }
        let ticks_per_sec = (tempo_bpm.max(20.0) / 60.0) * (crate::PPQ as f64);
        if ticks_per_sec <= 0.0 { return; }
        let start_ticks = (self.loop_start_sec as f64 * ticks_per_sec).max(0.0);
        let snapped = ((start_ticks / grid_ticks as f64).round() * grid_ticks as f64).max(0.0);
        self.loop_start_sec = (snapped / ticks_per_sec) as f32;
    }
}

fn default_probability() -> f32 {
    1.0
}
fn default_playback_rate() -> f32 {
    1.0
}
fn default_true() -> bool {
    true
}
fn default_release_vel() -> u8 {
    64
}
fn default_gain() -> f32 {
    1.0
}

impl Default for Clip {
    fn default() -> Self {
        Clip {
            state: ClipState::Empty,
            launch_mode: LaunchMode::Trigger,
            follow_action: FollowAction::None,
            follow_bars: 0,
            quantize: Quantize::One,
            loop_bars: 1,
            loop_count: 0,
            name: String::new(),
            color: [120, 120, 120],
            audio_path: None,
            midi_notes: Vec::new(),
            probability: 1.0,
            loop_start_sec: 0.0,
            muted: false,
            seed: 0,
            groove_sequence: None,
            automation: Vec::new(),
            playback_rate: 1.0,
            preserve_pitch: true,
            warp_markers: Vec::new(),
            loop_steps: crate::loop_steps::LoopSteps::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct MidiNote {
    pub tick_start: u32,
    pub tick_dur: u32,
    pub note: u8,
    pub vel: u8,
    pub channel: u8,
    /// 0 = siempre; N = suena en la repetición N del ciclo de 4 (recurrence simple).
    #[serde(default)]
    pub occurrence: u8,
    /// Chance/Probability de nota (0.0–1.0). Semántica estilo Bitwig.
    #[serde(default = "default_probability")]
    pub probability: f32,
    /// Mute de nota: se conserva en el editor pero no suena en reproducción.
    #[serde(default)]
    pub muted: bool,
    /// Velocidad de release (0-127). 64 = neutro/estándar.
    #[serde(default = "default_release_vel")]
    pub release_vel: u8,
    /// Ganancia por nota (1.0 = neutro). Reservado para expresión/lane futura.
    #[serde(default = "default_gain")]
    pub gain: f32,
    /// Paneo por nota (-1.0 izq, 0 centro, 1.0 der). Reservado para expresión/lane futura.
    #[serde(default)]
    pub pan: f32,
    /// Pitch fino en cents (-4800..4800). Reservado para expresión/lane futura.
    #[serde(default)]
    pub pitch_cents: f32,
    /// Timbre/MPE (-1.0..1.0). Reservado para expresión/lane futura.
    #[serde(default)]
    pub timbre: f32,
    /// Pressure/MPE (0.0..1.0). Reservado para expresión/lane futura.
    #[serde(default)]
    pub pressure: f32,
}

#[cfg(test)]
mod quantize_fino_tests {
    use super::*;

    #[test]
    fn la_rejilla_fina_es_mas_corta_que_la_octava() {
        assert_eq!(Quantize::ThirtySecond.ticks(), (PPQ / 8) as u64);
        assert_eq!(Quantize::Sixteenth.ticks(), (PPQ / 4) as u64);
        assert!(Quantize::ThirtySecond.ticks() < Quantize::Sixteenth.ticks());
        assert!(Quantize::Sixteenth.ticks() < Quantize::Eighth.ticks());
    }

    #[test]
    fn immediate_sigue_sin_espera() {
        assert_eq!(Quantize::Immediate.ticks(), 0);
    }

    #[test]
    fn las_rejillas_de_compas_no_cambian() {
        assert_eq!(Quantize::One.ticks(), TICKS_PER_BAR);
        assert_eq!(Quantize::Eight.ticks(), TICKS_PER_BAR * 8);
    }
}

#[cfg(test)]
mod follow_jump_tests {
    use super::*;

    #[test]
    fn jump_to_conserva_la_escena_destino() {
        assert_eq!(FollowAction::JumpTo(7), FollowAction::JumpTo(7));
        assert_ne!(FollowAction::JumpTo(7), FollowAction::JumpTo(8));
        assert_ne!(FollowAction::JumpTo(7), FollowAction::Next);
    }

    #[test]
    fn jump_to_serializa_y_vuelve() {
        let c = Clip {
            follow_action: FollowAction::JumpTo(12),
            ..Default::default()
        };
        let j = serde_json::to_string(&c).unwrap();
        let back: Clip = serde_json::from_str(&j).unwrap();
        assert_eq!(back.follow_action, FollowAction::JumpTo(12));
    }

    #[test]
    fn los_proyectos_antiguos_siguen_cargando() {
        // Los FollowAction sin dato se serializan por nombre: añadir JumpTo
        // no cambia ese formato.
        let c = Clip {
            follow_action: FollowAction::Next,
            ..Default::default()
        };
        let j = serde_json::to_string(&c).unwrap();
        assert!(j.contains("\"Next\""));
        let back: Clip = serde_json::from_str(&j).unwrap();
        assert_eq!(back.follow_action, FollowAction::Next);
    }
}
