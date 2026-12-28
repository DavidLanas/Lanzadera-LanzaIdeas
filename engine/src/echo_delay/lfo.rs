#[derive(Copy, Clone, PartialEq, Eq)]
pub enum LfoWave { Sine, Triangle, SawUp, SawDown, Square, Noise }

impl LfoWave {
    pub fn from_u32(v: u32) -> Self {
        match v { 1 => Self::Triangle, 2 => Self::SawUp, 3 => Self::SawDown, 4 => Self::Square, 5 => Self::Noise, _ => Self::Sine }
    }
}

pub struct Lfo { phase: f32, inc: f32, wave: LfoWave, rng: u32 }

impl Lfo {
    pub fn new(sr: f32) -> Self { Self { phase: 0.0, inc: 1.0 / sr, wave: LfoWave::Sine, rng: 0x1234_5678 } }
    pub fn set_freq(&mut self, hz: f32) { self.inc = hz.max(0.001) / (1.0 / self.inc); }
    pub fn set_freq_sr(&mut self, hz: f32, sr: f32) { self.inc = hz / sr; }
    pub fn set_wave(&mut self, w: LfoWave) { self.wave = w; }
    pub fn reset(&mut self) { self.phase = 0.0; }
    #[inline] pub fn next(&mut self, phase_offset: f32) -> f32 {
        let p = (self.phase + phase_offset).rem_euclid(1.0);
        let out = match self.wave {
            LfoWave::Sine     => (p * std::f32::consts::TAU).sin(),
            LfoWave::Triangle => if p < 0.5 { 4.0 * p - 1.0 } else { 3.0 - 4.0 * p },
            LfoWave::SawUp    => 2.0 * p - 1.0,
            LfoWave::SawDown  => 1.0 - 2.0 * p,
            LfoWave::Square   => if p < 0.5 { 1.0 } else { -1.0 },
            LfoWave::Noise    => {
                self.rng = self.rng.wrapping_mul(1664525).wrapping_add(1013904223);
                (self.rng as f32 / u32::MAX as f32) * 2.0 - 1.0
            }
        };
        self.phase += self.inc;
        if self.phase >= 1.0 { self.phase -= 1.0; }
        out
    }
        /// Lee el LFO con desfase de fase sin avanzar el estado.
    #[inline]
    pub fn peek(&self, phase_offset: f32) -> f32 {
        let p = (self.phase + phase_offset).rem_euclid(1.0);
        match self.wave {
            LfoWave::Sine     => (p * std::f32::consts::TAU).sin(),
            LfoWave::Triangle => if p < 0.5 { 4.0 * p - 1.0 } else { 3.0 - 4.0 * p },
            LfoWave::SawUp    => 2.0 * p - 1.0,
            LfoWave::SawDown  => 1.0 - 2.0 * p,
            LfoWave::Square   => if p < 0.5 { 1.0 } else { -1.0 },
            LfoWave::Noise    => {
                // Pseudo-determinístico sin mutar estado: seed desde fase
                let seed = (p * 65536.0) as u32;
                let r = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                (r as f32 / u32::MAX as f32) * 2.0 - 1.0
            }
        }
    }
}
