// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! Estado del delay nativo "Echo" (port del plugin Echo CLAP).
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EchoChannelMode { Stereo, PingPong, MidSide }
impl Default for EchoChannelMode { fn default() -> Self { Self::Stereo } }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EchoSyncMode { Notes, Triplet, Dotted, Sixteenth }
impl Default for EchoSyncMode { fn default() -> Self { Self::Notes } }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EchoLfoWave { Sine, Triangle, SawUp, SawDown, Square, Noise }
impl Default for EchoLfoWave { fn default() -> Self { Self::Sine } }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EchoReverbLocation { Pre, Post, Feedback }
impl Default for EchoReverbLocation { fn default() -> Self { Self::Feedback } }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EchoDelayState {
    pub on: bool,
    pub input_gain_db: f32,
    pub clip: bool,
    pub channel_mode: EchoChannelMode,
    pub sync: bool,
    pub sync_mode: EchoSyncMode,
    pub delay_l_ms: f32,
    pub delay_r_ms: f32,
    pub offset_l_pct: f32,
    pub offset_r_pct: f32,
    pub stereo_link: bool,
    pub feedback_pct: f32,
    pub feedback_invert: bool,
    pub hp_freq: f32,
    pub hp_res: f32,
    pub lp_freq: f32,
    pub lp_res: f32,
    pub lfo_wave: EchoLfoWave,
    pub lfo_sync: bool,
    pub lfo_freq_hz: f32,
    pub lfo_phase_deg: f32,
    pub mod_delay: f32,
    pub mod_delay_x4: bool,
    pub mod_filter: f32,
    pub env_mix: f32,
    pub noise: f32,
    pub noise_morph: f32,
    pub wobble: f32,
    pub wobble_morph: f32,
    pub gate_on: bool,
    pub gate_thresh_db: f32,
    pub gate_release_s: f32,
    pub duck_on: bool,
    pub duck_thresh_db: f32,
    pub duck_release_s: f32,
    pub reverb_amount: f32,
    pub reverb_decay: f32,
    pub reverb_location: EchoReverbLocation,
    pub stereo_width: f32,
    pub dry_wet: f32,
    pub output_gain_db: f32,
}

impl Default for EchoDelayState {
    fn default() -> Self {
        Self {
            on: false,
            input_gain_db: 0.0,
            clip: false,
            channel_mode: EchoChannelMode::Stereo,
            sync: false, // keep simple default for old/simple use
            sync_mode: EchoSyncMode::Notes,
            delay_l_ms: 380.0,
            delay_r_ms: 380.0,
            offset_l_pct: 0.0,
            offset_r_pct: 0.0,
            stereo_link: true,
            feedback_pct: 35.0,
            feedback_invert: false,
            hp_freq: 20.0,
            hp_res: 0.1,
            lp_freq: 20000.0,
            lp_res: 0.1,
            lfo_wave: EchoLfoWave::Sine,
            lfo_sync: true,
            lfo_freq_hz: 1.0,
            lfo_phase_deg: 0.0,
            mod_delay: 0.0,
            mod_delay_x4: false,
            mod_filter: 0.0,
            env_mix: 0.0,
            noise: 0.0,
            noise_morph: 0.0,
            wobble: 0.0,
            wobble_morph: 0.0,
            gate_on: false,
            gate_thresh_db: -60.0,
            gate_release_s: 0.2,
            duck_on: false,
            duck_thresh_db: -60.0,
            duck_release_s: 0.2,
            reverb_amount: 0.0,
            reverb_decay: 0.5,
            reverb_location: EchoReverbLocation::Feedback,
            stereo_width: 1.0,
            dry_wet: 0.25,
            output_gain_db: 0.0,
        }
    }
}

impl EchoDelayState {
    pub fn sanitize(&mut self) {
        self.input_gain_db = self.input_gain_db.clamp(-40.0, 40.0);
        self.delay_l_ms = self.delay_l_ms.clamp(0.0, 2000.0);
        self.delay_r_ms = self.delay_r_ms.clamp(0.0, 2000.0);
        self.offset_l_pct = self.offset_l_pct.clamp(-50.0, 50.0);
        self.offset_r_pct = self.offset_r_pct.clamp(-50.0, 50.0);
        self.feedback_pct = self.feedback_pct.clamp(0.0, 150.0);
        self.hp_freq = self.hp_freq.clamp(20.0, 2000.0);
        self.hp_res = self.hp_res.clamp(0.0, 1.0);
        self.lp_freq = self.lp_freq.clamp(200.0, 20000.0);
        self.lp_res = self.lp_res.clamp(0.0, 1.0);
        self.lfo_freq_hz = self.lfo_freq_hz.clamp(0.01, 40.0);
        self.lfo_phase_deg = self.lfo_phase_deg.clamp(0.0, 180.0);
        self.mod_delay = self.mod_delay.clamp(0.0, 1.0);
        self.mod_filter = self.mod_filter.clamp(0.0, 1.0);
        self.env_mix = self.env_mix.clamp(0.0, 1.0);
        self.noise = self.noise.clamp(0.0, 1.0);
        self.noise_morph = self.noise_morph.clamp(0.0, 1.0);
        self.wobble = self.wobble.clamp(0.0, 1.0);
        self.wobble_morph = self.wobble_morph.clamp(0.0, 1.0);
        self.gate_thresh_db = self.gate_thresh_db.clamp(-80.0, 0.0);
        self.gate_release_s = self.gate_release_s.clamp(0.01, 5.0);
        self.duck_thresh_db = self.duck_thresh_db.clamp(-80.0, 0.0);
        self.duck_release_s = self.duck_release_s.clamp(0.01, 5.0);
        self.reverb_amount = self.reverb_amount.clamp(0.0, 1.0);
        self.reverb_decay = self.reverb_decay.clamp(0.0, 1.0);
        self.stereo_width = self.stereo_width.clamp(0.0, 2.0);
        self.dry_wet = self.dry_wet.clamp(0.0, 1.0);
        self.output_gain_db = self.output_gain_db.clamp(-40.0, 40.0);
    }

    /// Migra desde los campos simples antiguos del delay de pista.
    pub fn from_legacy(on: bool, mix: f32, time_ms: f32, feedback: f32) -> Self {
        let mut s = Self::default();
        s.on = on;
        s.dry_wet = mix.clamp(0.0, 1.0);
        s.delay_l_ms = time_ms.clamp(0.0, 2000.0);
        s.delay_r_ms = time_ms.clamp(0.0, 2000.0);
        s.feedback_pct = (feedback.clamp(0.0, 1.5) * 100.0).clamp(0.0, 150.0);
        s.sync = false;
        s
    }
}

/// Snapshot POD para el hilo de audio.
#[derive(Clone, Copy, Debug)]
pub struct EchoDelayAudio {
    pub on: bool,
    pub input_gain_db: f32,
    pub clip: bool,
    pub channel_mode: u8,
    pub sync: bool,
    pub sync_mode: u8,
    pub delay_l_ms: f32,
    pub delay_r_ms: f32,
    pub offset_l_pct: f32,
    pub offset_r_pct: f32,
    pub stereo_link: bool,
    pub feedback_pct: f32,
    pub feedback_invert: bool,
    pub hp_freq: f32,
    pub hp_res: f32,
    pub lp_freq: f32,
    pub lp_res: f32,
    pub lfo_wave: u8,
    pub lfo_sync: bool,
    pub lfo_freq_hz: f32,
    pub lfo_phase_deg: f32,
    pub mod_delay: f32,
    pub mod_delay_x4: bool,
    pub mod_filter: f32,
    pub env_mix: f32,
    pub noise: f32,
    pub noise_morph: f32,
    pub wobble: f32,
    pub wobble_morph: f32,
    pub gate_on: bool,
    pub gate_thresh_db: f32,
    pub gate_release_s: f32,
    pub duck_on: bool,
    pub duck_thresh_db: f32,
    pub duck_release_s: f32,
    pub reverb_amount: f32,
    pub reverb_decay: f32,
    pub reverb_location: u8,
    pub stereo_width: f32,
    pub dry_wet: f32,
    pub output_gain_db: f32,
}

impl EchoDelayAudio {
    pub const OFF: Self = Self {
        on: false, input_gain_db: 0.0, clip: false, channel_mode: 0, sync: false, sync_mode: 0,
        delay_l_ms: 380.0, delay_r_ms: 380.0, offset_l_pct: 0.0, offset_r_pct: 0.0, stereo_link: true,
        feedback_pct: 35.0, feedback_invert: false, hp_freq: 20.0, hp_res: 0.1, lp_freq: 20000.0, lp_res: 0.1,
        lfo_wave: 0, lfo_sync: true, lfo_freq_hz: 1.0, lfo_phase_deg: 0.0, mod_delay: 0.0, mod_delay_x4: false, mod_filter: 0.0,
        env_mix: 0.0, noise: 0.0, noise_morph: 0.0, wobble: 0.0, wobble_morph: 0.0,
        gate_on: false, gate_thresh_db: -60.0, gate_release_s: 0.2, duck_on: false, duck_thresh_db: -60.0, duck_release_s: 0.2,
        reverb_amount: 0.0, reverb_decay: 0.5, reverb_location: 2, stereo_width: 1.0, dry_wet: 0.25, output_gain_db: 0.0,
    };

    pub fn from_state(s: &EchoDelayState) -> Self {
        let mut s = s.clone(); s.sanitize();
        Self {
            on: s.on, input_gain_db: s.input_gain_db, clip: s.clip,
            channel_mode: s.channel_mode as u8, sync: s.sync, sync_mode: s.sync_mode as u8,
            delay_l_ms: s.delay_l_ms, delay_r_ms: s.delay_r_ms, offset_l_pct: s.offset_l_pct, offset_r_pct: s.offset_r_pct,
            stereo_link: s.stereo_link, feedback_pct: s.feedback_pct, feedback_invert: s.feedback_invert,
            hp_freq: s.hp_freq, hp_res: s.hp_res, lp_freq: s.lp_freq, lp_res: s.lp_res,
            lfo_wave: s.lfo_wave as u8, lfo_sync: s.lfo_sync, lfo_freq_hz: s.lfo_freq_hz, lfo_phase_deg: s.lfo_phase_deg,
            mod_delay: s.mod_delay, mod_delay_x4: s.mod_delay_x4, mod_filter: s.mod_filter,
            env_mix: s.env_mix, noise: s.noise, noise_morph: s.noise_morph, wobble: s.wobble, wobble_morph: s.wobble_morph,
            gate_on: s.gate_on, gate_thresh_db: s.gate_thresh_db, gate_release_s: s.gate_release_s,
            duck_on: s.duck_on, duck_thresh_db: s.duck_thresh_db, duck_release_s: s.duck_release_s,
            reverb_amount: s.reverb_amount, reverb_decay: s.reverb_decay, reverb_location: s.reverb_location as u8,
            stereo_width: s.stereo_width, dry_wet: s.dry_wet, output_gain_db: s.output_gain_db,
        }
    }
}

impl Default for EchoDelayAudio { fn default() -> Self { Self::OFF } }
