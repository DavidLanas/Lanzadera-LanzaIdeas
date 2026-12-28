// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! Estado persistente y snapshot POD del sampler nativo Rhodes.
//!
//! El sampler vive dentro de Lanzadera (no requiere cargar un CLAP externo).
//! Se identifica por la ruta centinela [`NATIVE_SAMPLER_PATH`] en
//! `Track::plugin_path`, de modo que los proyectos existentes y el resto del
//! motor siguen funcionando sin cambiar el formato del proyecto.
//!
//! Además de los parámetros originales del plugin (envolvente, tono, capas,
//! tremolo, chorus y delay), se añaden tres ajustes pensados para adaptar
//! librerías de piano distintas sin editar los archivos:
//! - `tuning_cents`: desafinado global fino (±100 cents).
//! - `start_trim_ms`: recorte del silencio/ataque inicial de cada muestra.
//! - `stereo_width`: anchura estéreo (0 = mono, 1 = original, 2 = más ancho).
use serde::{Deserialize, Serialize};

/// Ruta centinela que marca una pista con el sampler nativo activo.
pub const NATIVE_SAMPLER_PATH: &str = "native:rhodes";

/// `true` si la ruta corresponde al sampler nativo (y no a un plugin externo).
pub fn is_native_sampler_path(path: Option<&str>) -> bool {
    matches!(path, Some(p) if p == NATIVE_SAMPLER_PATH)
}

/// Cómo se eligen las muestras cuando una tecla tiene varias capas.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayerMode {
    /// Las muestras se ordenan de suave a fuerte y la velocity elige la capa.
    Velocity,
    /// Se van alternando las muestras de la tecla en cada golpe.
    RoundRobin,
}

impl Default for LayerMode {
    fn default() -> Self {
        Self::Velocity
    }
}

impl LayerMode {
    pub const ALL: [LayerMode; 2] = [LayerMode::Velocity, LayerMode::RoundRobin];

    pub fn label(self) -> &'static str {
        match self {
            LayerMode::Velocity => "Velocity",
            LayerMode::RoundRobin => "Round Robin",
        }
    }

    pub fn from_u8(v: u8) -> Self {
        if v == 1 {
            Self::RoundRobin
        } else {
            Self::Velocity
        }
    }

    pub fn to_u8(self) -> u8 {
        match self {
            Self::Velocity => 0,
            Self::RoundRobin => 1,
        }
    }
}

/// Sincronización del delay con el tempo de la sesión.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DelaySync {
    Free,
    Half,
    Quarter,
    Eighth,
    EighthDotted,
    Sixteenth,
    QuarterTriplet,
    EighthTriplet,
}

impl Default for DelaySync {
    fn default() -> Self {
        Self::EighthDotted
    }
}

impl DelaySync {
    pub const ALL: [DelaySync; 8] = [
        DelaySync::Free,
        DelaySync::Half,
        DelaySync::Quarter,
        DelaySync::Eighth,
        DelaySync::EighthDotted,
        DelaySync::Sixteenth,
        DelaySync::QuarterTriplet,
        DelaySync::EighthTriplet,
    ];

    /// Duración en negras (beats). `None` = tiempo libre en ms.
    pub fn beats(self) -> Option<f32> {
        match self {
            DelaySync::Free => None,
            DelaySync::Half => Some(2.0),
            DelaySync::Quarter => Some(1.0),
            DelaySync::Eighth => Some(0.5),
            DelaySync::EighthDotted => Some(0.75),
            DelaySync::Sixteenth => Some(0.25),
            DelaySync::QuarterTriplet => Some(2.0 / 3.0),
            DelaySync::EighthTriplet => Some(1.0 / 3.0),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            DelaySync::Free => "Free",
            DelaySync::Half => "1/2",
            DelaySync::Quarter => "1/4",
            DelaySync::Eighth => "1/8",
            DelaySync::EighthDotted => "1/8 dotted",
            DelaySync::Sixteenth => "1/16",
            DelaySync::QuarterTriplet => "1/4 triplet",
            DelaySync::EighthTriplet => "1/8 triplet",
        }
    }

    pub fn from_index(i: usize) -> Self {
        Self::ALL.get(i.min(Self::ALL.len() - 1)).copied().unwrap_or(DelaySync::Free)
    }

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|&d| d == self).unwrap_or(0)
    }
}

/// Parámetros persistidos del sampler nativo (uno por pista).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RhodesSamplerState {
    /// Carpeta de muestras (se escanea recursivamente hasta 3 niveles).
    pub folder: String,
    /// Tamaño de la interfaz (1.0 = 100 %).
    pub ui_scale: f32,

    // ── Envolvente / salida ──
    pub attack_ms: f32,
    pub release_ms: f32,
    pub gain_db: f32,
    pub lowpass_hz: f32,
    pub max_voices: u8,

    // ── Mapeo / capas ──
    pub octave_shift: i8,
    pub layer_mode: LayerMode,
    pub vel_sens: f32,

    // ── Tremolo (auto-pan estilo Suitcase) ──
    pub trem_rate_hz: f32,
    pub trem_depth: f32,

    // ── Chorus ──
    pub chorus_rate_hz: f32,
    pub chorus_depth: f32,
    pub chorus_mix: f32,

    // ── Delay ──
    pub delay_sync: DelaySync,
    pub delay_time_ms: f32,
    pub delay_feedback: f32,
    pub delay_tone_hz: f32,
    pub delay_pingpong: bool,
    pub delay_mix: f32,

    // ── Adaptación de librerías de piano ──
    /// Desafinado global en cents (-100..+100).
    pub tuning_cents: f32,
    /// Recorte del inicio de cada muestra en ms (0..250) para saltar silencios.
    pub start_trim_ms: f32,
    /// Anchura estéreo: 0 = mono, 1 = original, 2 = doble.
    pub stereo_width: f32,
}

impl Default for RhodesSamplerState {
    fn default() -> Self {
        Self {
            folder: String::new(),
            ui_scale: 1.0,

            attack_ms: 1.0,
            release_ms: 300.0,
            gain_db: 0.0,
            lowpass_hz: 20_000.0,
            max_voices: 24,

            octave_shift: 0,
            layer_mode: LayerMode::Velocity,
            vel_sens: 0.4,

            trem_rate_hz: 4.5,
            trem_depth: 0.0,

            chorus_rate_hz: 0.8,
            chorus_depth: 0.5,
            chorus_mix: 0.35,

            delay_sync: DelaySync::EighthDotted,
            delay_time_ms: 350.0,
            delay_feedback: 0.35,
            delay_tone_hz: 6000.0,
            delay_pingpong: true,
            delay_mix: 0.15,

            tuning_cents: 0.0,
            start_trim_ms: 0.0,
            stereo_width: 1.0,
        }
    }
}

impl RhodesSamplerState {
    /// Sanea valores para que un proyecto editado a mano no rompa el motor.
    pub fn sanitize(&mut self) {
        self.ui_scale = self.ui_scale.clamp(0.5, 2.0);
        self.attack_ms = self.attack_ms.clamp(0.0, 500.0);
        self.release_ms = self.release_ms.clamp(30.0, 5000.0);
        self.gain_db = self.gain_db.clamp(-24.0, 6.0);
        self.lowpass_hz = self.lowpass_hz.clamp(200.0, 20_000.0);
        self.max_voices = self.max_voices.clamp(1, 32);
        self.octave_shift = self.octave_shift.clamp(-2, 2);
        self.vel_sens = self.vel_sens.clamp(0.0, 1.0);
        self.trem_rate_hz = self.trem_rate_hz.clamp(0.5, 12.0);
        self.trem_depth = self.trem_depth.clamp(0.0, 1.0);
        self.chorus_rate_hz = self.chorus_rate_hz.clamp(0.05, 6.0);
        self.chorus_depth = self.chorus_depth.clamp(0.0, 1.0);
        self.chorus_mix = self.chorus_mix.clamp(0.0, 1.0);
        self.delay_time_ms = self.delay_time_ms.clamp(20.0, 2000.0);
        self.delay_feedback = self.delay_feedback.clamp(0.0, 0.9);
        self.delay_tone_hz = self.delay_tone_hz.clamp(800.0, 16_000.0);
        self.delay_mix = self.delay_mix.clamp(0.0, 1.0);
        self.tuning_cents = self.tuning_cents.clamp(-100.0, 100.0);
        self.start_trim_ms = self.start_trim_ms.clamp(0.0, 250.0);
        self.stereo_width = self.stereo_width.clamp(0.0, 2.0);
    }
}

/// Snapshot POD (sin String/Vec) para el hilo de audio.
#[derive(Clone, Copy, Debug)]
pub struct SamplerAudio {
    pub active: bool,
    pub attack_ms: f32,
    pub release_ms: f32,
    pub gain_db: f32,
    pub lowpass_hz: f32,
    pub max_voices: u8,
    pub octave_shift: i8,
    pub layer_mode: LayerMode,
    pub vel_sens: f32,
    pub trem_rate_hz: f32,
    pub trem_depth: f32,
    pub chorus_rate_hz: f32,
    pub chorus_depth: f32,
    pub chorus_mix: f32,
    pub delay_sync: DelaySync,
    pub delay_time_ms: f32,
    pub delay_feedback: f32,
    pub delay_tone_hz: f32,
    pub delay_pingpong: bool,
    pub delay_mix: f32,
    pub tuning_cents: f32,
    pub start_trim_ms: f32,
    pub stereo_width: f32,
}

impl SamplerAudio {
    pub const OFF: Self = Self {
        active: false,
        attack_ms: 1.0,
        release_ms: 300.0,
        gain_db: 0.0,
        lowpass_hz: 20_000.0,
        max_voices: 24,
        octave_shift: 0,
        layer_mode: LayerMode::Velocity,
        vel_sens: 0.4,
        trem_rate_hz: 4.5,
        trem_depth: 0.0,
        chorus_rate_hz: 0.8,
        chorus_depth: 0.5,
        chorus_mix: 0.35,
        delay_sync: DelaySync::EighthDotted,
        delay_time_ms: 350.0,
        delay_feedback: 0.35,
        delay_tone_hz: 6000.0,
        delay_pingpong: true,
        delay_mix: 0.15,
        tuning_cents: 0.0,
        start_trim_ms: 0.0,
        stereo_width: 1.0,
    };

    pub fn from_state(s: &RhodesSamplerState, active: bool) -> Self {
        let mut s = s.clone();
        s.sanitize();
        Self {
            active,
            attack_ms: s.attack_ms,
            release_ms: s.release_ms,
            gain_db: s.gain_db,
            lowpass_hz: s.lowpass_hz,
            max_voices: s.max_voices,
            octave_shift: s.octave_shift,
            layer_mode: s.layer_mode,
            vel_sens: s.vel_sens,
            trem_rate_hz: s.trem_rate_hz,
            trem_depth: s.trem_depth,
            chorus_rate_hz: s.chorus_rate_hz,
            chorus_depth: s.chorus_depth,
            chorus_mix: s.chorus_mix,
            delay_sync: s.delay_sync,
            delay_time_ms: s.delay_time_ms,
            delay_feedback: s.delay_feedback,
            delay_tone_hz: s.delay_tone_hz,
            delay_pingpong: s.delay_pingpong,
            delay_mix: s.delay_mix,
            tuning_cents: s.tuning_cents,
            start_trim_ms: s.start_trim_ms,
            stereo_width: s.stereo_width,
        }
    }
}

impl Default for SamplerAudio {
    fn default() -> Self {
        Self::OFF
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_original_plugin() {
        let s = RhodesSamplerState::default();
        assert_eq!(s.attack_ms, 1.0);
        assert_eq!(s.release_ms, 300.0);
        assert_eq!(s.delay_sync, DelaySync::EighthDotted);
        assert!(s.delay_pingpong);
        assert_eq!(s.max_voices, 24);
        assert_eq!(s.layer_mode, LayerMode::Velocity);
    }

    #[test]
    fn serde_missing_fields_use_defaults() {
        let s: RhodesSamplerState = serde_json::from_str(r#"{"folder":"/tmp/piano"}"#).unwrap();
        assert_eq!(s.folder, "/tmp/piano");
        assert_eq!(s.release_ms, 300.0);
        assert_eq!(s.stereo_width, 1.0);
        let round = serde_json::to_string(&s).unwrap();
        let back: RhodesSamplerState = serde_json::from_str(&round).unwrap();
        assert_eq!(s, back);
    }

    #[test]
    fn delay_sync_beats() {
        assert_eq!(DelaySync::Half.beats(), Some(2.0));
        assert_eq!(DelaySync::EighthDotted.beats(), Some(0.75));
        assert_eq!(DelaySync::Free.beats(), None);
        assert_eq!(DelaySync::from_index(DelaySync::Sixteenth.index()), DelaySync::Sixteenth);
    }

    #[test]
    fn marker_helper() {
        assert!(is_native_sampler_path(Some(NATIVE_SAMPLER_PATH)));
        assert!(!is_native_sampler_path(Some("/x/plugin.clap")));
        assert!(!is_native_sampler_path(None));
    }
}
