// SPDX-License-Identifier: AGPL-3.0-or-later
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReverbStyle { Modern, Vintage, Plate }
impl Default for ReverbStyle { fn default() -> Self { Self::Modern } }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PredelaySync { Off, Q1_4, Q1_8, Q1_16, Q1_32 }
impl Default for PredelaySync { fn default() -> Self { Self::Off } }
impl PredelaySync {
    pub fn beats(self) -> Option<f32> {
        match self { Self::Off=>None, Self::Q1_4=>Some(1.0), Self::Q1_8=>Some(0.5), Self::Q1_16=>Some(0.25), Self::Q1_32=>Some(0.125) }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all="snake_case")]
pub enum EqShape { Bell, LowShelf, HighShelf, Notch, LowCut, HighCut }
impl Default for EqShape { fn default() -> Self { Self::Bell } }

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EqBand {
    pub enabled: bool,
    pub shape: EqShape,
    pub freq_hz: f32,
    pub gain_db: f32,   // Post EQ
    pub rate_pct: f32,  // Decay Rate EQ (25..400)
    pub q: f32,
}
impl Default for EqBand {
    fn default() -> Self { Self { enabled:false, shape:EqShape::Bell, freq_hz:1000.0, gain_db:0.0, rate_pct:100.0, q:1.0 } }
}
impl EqBand { pub fn sanitize(&mut self){ self.freq_hz=self.freq_hz.clamp(20.0,20000.0); self.gain_db=self.gain_db.clamp(-30.0,30.0); self.rate_pct=self.rate_pct.clamp(25.0,400.0); self.q=self.q.clamp(0.1,40.0);} }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NativeReverbState {
    pub on: bool,
    pub style: ReverbStyle,
    pub space_s: f32,       // 0.2..10.0
    pub decay_rate_pct: f32, // 25..400
    pub predelay_ms: f32,   // 0..500
    pub predelay_sync: PredelaySync,
    pub predelay_offset_pct: f32, // 50..200
    pub character_pct: f32, // 0..100
    pub thickness_pct: f32, // 0..100
    pub distance_pct: f32,  // 0..100
    pub brightness_pct: f32, // 0..100
    pub stereo_width_pct: f32, // 0..120
    pub ducking_pct: f32,   // 0..100
    pub auto_gate: bool,
    pub gate_hold_ms: f32,  // 10..2000
    pub freeze: bool,
    pub mix_pct: f32,       // 0..100
    pub output_gain_db: f32, // -24..12
    pub decay_eq: [EqBand; 6],
    pub post_eq: [EqBand; 6],
}

impl Default for NativeReverbState {
    fn default() -> Self {
        Self {
            on: false,
            style: ReverbStyle::Modern,
            space_s: 1.8,
            decay_rate_pct: 100.0,
            predelay_ms: 10.0,
            predelay_sync: PredelaySync::Off,
            predelay_offset_pct: 100.0,
            character_pct: 25.0,
            thickness_pct: 50.0,
            distance_pct: 40.0,
            brightness_pct: 50.0,
            stereo_width_pct: 100.0,
            ducking_pct: 0.0,
            auto_gate: false,
            gate_hold_ms: 250.0,
            freeze: false,
            mix_pct: 30.0,
            output_gain_db: 0.0,
            decay_eq: [
                EqBand{enabled:true, shape:EqShape::LowShelf, freq_hz:120.0, gain_db:0.0, rate_pct:100.0, q:0.7},
                EqBand{enabled:false, shape:EqShape::Bell, freq_hz:500.0, gain_db:0.0, rate_pct:100.0, q:1.0},
                EqBand{enabled:false, shape:EqShape::Bell, freq_hz:1000.0, gain_db:0.0, rate_pct:100.0, q:1.0},
                EqBand{enabled:false, shape:EqShape::Bell, freq_hz:2500.0, gain_db:0.0, rate_pct:100.0, q:1.0},
                EqBand{enabled:false, shape:EqShape::Bell, freq_hz:6000.0, gain_db:0.0, rate_pct:100.0, q:1.0},
                EqBand{enabled:true, shape:EqShape::HighShelf, freq_hz:8000.0, gain_db:0.0, rate_pct:100.0, q:0.7},
            ],
            post_eq: [
                EqBand{enabled:false, shape:EqShape::LowCut, freq_hz:30.0, gain_db:0.0, rate_pct:100.0, q:0.7},
                EqBand{enabled:false, shape:EqShape::Bell, freq_hz:250.0, gain_db:0.0, rate_pct:100.0, q:1.0},
                EqBand{enabled:false, shape:EqShape::Bell, freq_hz:1000.0, gain_db:0.0, rate_pct:100.0, q:1.0},
                EqBand{enabled:false, shape:EqShape::Bell, freq_hz:4000.0, gain_db:0.0, rate_pct:100.0, q:1.0},
                EqBand{enabled:false, shape:EqShape::HighShelf, freq_hz:8000.0, gain_db:0.0, rate_pct:100.0, q:0.7},
                EqBand{enabled:false, shape:EqShape::HighCut, freq_hz:16000.0, gain_db:0.0, rate_pct:100.0, q:0.7},
            ],
        }
    }
}

impl NativeReverbState {
    pub fn sanitize(&mut self) {
        self.space_s = self.space_s.clamp(0.2, 10.0);
        self.decay_rate_pct = self.decay_rate_pct.clamp(25.0, 400.0);
        self.predelay_ms = self.predelay_ms.clamp(0.0, 500.0);
        self.predelay_offset_pct = self.predelay_offset_pct.clamp(50.0, 200.0);
        self.character_pct = self.character_pct.clamp(0.0, 100.0);
        self.thickness_pct = self.thickness_pct.clamp(0.0, 100.0);
        self.distance_pct = self.distance_pct.clamp(0.0, 100.0);
        self.brightness_pct = self.brightness_pct.clamp(0.0, 100.0);
        self.stereo_width_pct = self.stereo_width_pct.clamp(0.0, 120.0);
        self.ducking_pct = self.ducking_pct.clamp(0.0, 100.0);
        self.gate_hold_ms = self.gate_hold_ms.clamp(10.0, 2000.0);
        self.mix_pct = self.mix_pct.clamp(0.0, 100.0);
        self.output_gain_db = self.output_gain_db.clamp(-24.0, 12.0);
        for b in &mut self.decay_eq { b.sanitize(); b.rate_pct=b.rate_pct.clamp(25.0,400.0); }
        for b in &mut self.post_eq { b.sanitize(); }
    }
    pub fn from_legacy(on: bool, mix: f32, size: f32, damp: f32) -> Self {
        let mut s = Self::default();
        s.on = on;
        s.mix_pct = (mix.clamp(0.0,1.0) * 100.0).clamp(0.0,100.0);
        s.space_s = (0.3 + size.clamp(0.0,1.0) * 5.7).clamp(0.2,10.0); // 0.3..6.0s
        s.brightness_pct = ((1.0 - damp.clamp(0.0,1.0)) * 100.0).clamp(0.0,100.0);
        s
    }
    pub fn effective_decay_s(&self) -> f32 {
        (self.space_s * self.decay_rate_pct / 100.0).clamp(0.2, 40.0)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ReverbAudio {
    pub on: bool,
    pub style: ReverbStyle,
    pub space_s: f32,
    pub decay_rate_pct: f32,
    pub predelay_ms: f32,
    pub predelay_sync: PredelaySync,
    pub predelay_offset_pct: f32,
    pub character_pct: f32,
    pub thickness_pct: f32,
    pub distance_pct: f32,
    pub brightness_pct: f32,
    pub stereo_width_pct: f32,
    pub ducking_pct: f32,
    pub auto_gate: bool,
    pub gate_hold_ms: f32,
    pub freeze: bool,
    pub mix_pct: f32,
    pub output_gain_db: f32,
    pub decay_eq: [EqBand; 6],
    pub post_eq: [EqBand; 6],
}
impl ReverbAudio {
    pub const OFF: Self = Self {
        on:false, style:ReverbStyle::Modern, space_s:1.8, decay_rate_pct:100.0, predelay_ms:10.0, predelay_sync:PredelaySync::Off, predelay_offset_pct:100.0,
        character_pct:25.0, thickness_pct:50.0, distance_pct:40.0, brightness_pct:50.0, stereo_width_pct:100.0, ducking_pct:0.0, auto_gate:false, gate_hold_ms:250.0,
        freeze:false, mix_pct:30.0, output_gain_db:0.0,
        decay_eq: [EqBand{enabled:false,shape:EqShape::Bell,freq_hz:1000.0,gain_db:0.0,rate_pct:100.0,q:1.0};6],
        post_eq: [EqBand{enabled:false,shape:EqShape::Bell,freq_hz:1000.0,gain_db:0.0,rate_pct:100.0,q:1.0};6],
    };
    pub fn from_state(s: &NativeReverbState) -> Self {
        let mut s = s.clone(); s.sanitize();
        Self { on:s.on, style:s.style, space_s:s.space_s, decay_rate_pct:s.decay_rate_pct, predelay_ms:s.predelay_ms, predelay_sync:s.predelay_sync, predelay_offset_pct:s.predelay_offset_pct, character_pct:s.character_pct, thickness_pct:s.thickness_pct, distance_pct:s.distance_pct, brightness_pct:s.brightness_pct, stereo_width_pct:s.stereo_width_pct, ducking_pct:s.ducking_pct, auto_gate:s.auto_gate, gate_hold_ms:s.gate_hold_ms, freeze:s.freeze, mix_pct:s.mix_pct, output_gain_db:s.output_gain_db, decay_eq:s.decay_eq, post_eq:s.post_eq }
    }
}
impl Default for ReverbAudio { fn default() -> Self { Self::OFF } }
