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
    /// Compás del material original donde empieza el loop (0 = el primero).
    #[serde(default)]
    pub loop_start_bar: i32,
    /// Notas y puntos que quedaron antes del inicio del loop. No suenan, pero
    /// vuelven si el loop se extiende hacia la izquierda.
    #[serde(default)]
    pub hidden_notes: Vec<HiddenNote>,
    #[serde(default)]
    pub hidden_points: Vec<HiddenPoint>,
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

/// Nota anterior al inicio del loop; `offset` (negativo) es relativo a ese inicio.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HiddenNote {
    pub offset: i64,
    pub note: MidiNote,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HiddenPoint {
    pub target: crate::arrangement::AutomationTarget,
    pub offset: i64,
    pub value: f32,
    pub curve: crate::arrangement::Curve,
}

impl Clip {
    /// Mueve los bordes del loop en compases enteros (positivo = a la derecha).
    /// `d_start == d_end` desplaza el loop sin cambiar su largo. No borra nada.
    /// `tempo_bpm` sirve para correr también el inicio del audio del clip.
    /// Devuelve `false` si no hubo cambios.
    pub fn move_loop_edges(&mut self, d_start: i32, d_end: i32, tempo_bpm: f64) -> bool {
        let old_len = self.loop_bars.max(1) as i32;
        let mut d_start = d_start.min(old_len + d_end - 1);
        let bar_sec = 4.0 * 60.0 / tempo_bpm.max(1.0);
        if self.audio_path.is_some() {
            // El audio no tiene material antes de su primer sample.
            let room = (self.loop_start_sec as f64 / bar_sec + 1e-3).floor() as i32;
            d_start = d_start.max(-room);
        }
        let new_len = (old_len - d_start + d_end).clamp(1, 255);
        if d_start == 0 && new_len == old_len {
            return false;
        }
        self.loop_bars = new_len as u8;
        if d_start == 0 {
            return true;
        }
        self.loop_start_bar += d_start;
        if self.audio_path.is_some() {
            self.loop_start_sec = (self.loop_start_sec as f64 + d_start as f64 * bar_sec).max(0.0) as f32;
        }
        let shift = d_start as i64 * TICKS_PER_BAR as i64;

        let notes: Vec<(i64, MidiNote)> = std::mem::take(&mut self.midi_notes)
            .into_iter()
            .map(|n| (n.tick_start as i64 - shift, n))
            .chain(
                std::mem::take(&mut self.hidden_notes)
                    .into_iter()
                    .map(|h| (h.offset - shift, h.note)),
            )
            .collect();
        for (pos, mut note) in notes {
            if pos >= 0 {
                note.tick_start = pos as u32;
                self.midi_notes.push(note);
            } else {
                self.hidden_notes.push(HiddenNote { offset: pos, note });
            }
        }
        self.midi_notes.sort_by_key(|n| n.tick_start);

        let mut hidden = std::mem::take(&mut self.hidden_points);
        for h in &mut hidden {
            h.offset -= shift;
        }
        for lane in &mut self.automation {
            let target = lane.target.clone();
            let mut keep = Vec::new();
            for mut p in std::mem::take(&mut lane.points) {
                let pos = p.tick as i64 - shift;
                if pos >= 0 {
                    p.tick = pos as u64;
                    keep.push(p);
                } else {
                    hidden.push(HiddenPoint { target: target.clone(), offset: pos, value: p.value, curve: p.curve });
                }
            }
            let mut i = 0;
            while i < hidden.len() {
                if hidden[i].target == target && hidden[i].offset >= 0 {
                    let h = hidden.remove(i);
                    keep.push(crate::arrangement::AutomationPoint {
                        tick: h.offset as u64,
                        value: h.value,
                        curve: h.curve,
                    });
                } else {
                    i += 1;
                }
            }
            keep.sort_by_key(|p| p.tick);
            lane.points = keep;
        }
        self.hidden_points = hidden;
        true
    }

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
            loop_start_bar: 0,
            hidden_notes: Vec::new(),
            hidden_points: Vec::new(),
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

#[cfg(test)]
mod loop_edge_tests {
    use super::*;

    fn clip(bars: u8) -> Clip {
        let mut c = Clip::default();
        c.loop_bars = bars;
        for b in 0..bars as u32 {
            let n: MidiNote = serde_json::from_value(serde_json::json!({
                "tick_start": b * TICKS_PER_BAR as u32, "tick_dur": 120, "note": 60 + b, "vel": 100, "channel": 0
            }))
            .unwrap();
            c.midi_notes.push(n);
        }
        c
    }

    #[test]
    fn de_nueve_compases_quedan_del_2_al_9_y_se_recupera() {
        let mut c = clip(9);
        assert!(c.move_loop_edges(1, 0, 120.0));
        assert_eq!((c.loop_bars, c.loop_start_bar), (8, 1));
        assert_eq!((c.midi_notes[0].note, c.midi_notes[0].tick_start), (61, 0));
        assert_eq!(c.hidden_notes.len(), 1);
        c.move_loop_edges(-1, 0, 120.0);
        assert_eq!((c.loop_bars, c.loop_start_bar), (9, 0));
        assert_eq!(c.midi_notes.len(), 9);
        assert!(c.hidden_notes.is_empty());
    }

    #[test]
    fn extender_antes_del_primero_y_desplazar() {
        let mut c = clip(4);
        c.move_loop_edges(-2, 0, 120.0);
        assert_eq!((c.loop_bars, c.loop_start_bar), (6, -2));
        assert_eq!(c.midi_notes[0].tick_start, 2 * TICKS_PER_BAR as u32);
        c.move_loop_edges(3, 3, 120.0);
        assert_eq!((c.loop_bars, c.loop_start_bar), (6, 1));
        assert_eq!(c.midi_notes[0].note, 61);
    }

    #[test]
    fn nunca_baja_de_un_compas() {
        let mut c = clip(2);
        c.move_loop_edges(10, 0, 120.0);
        assert_eq!(c.loop_bars, 1);
        c.move_loop_edges(0, -10, 120.0);
        assert_eq!(c.loop_bars, 1);
    }
}
