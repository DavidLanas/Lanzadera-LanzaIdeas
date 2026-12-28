use super::envelope::EnvelopeFollower;

pub struct NoiseGen { rng: u32, lp: f32 }
impl NoiseGen {
    pub fn new() -> Self { Self { rng: 0x9E37_79B9, lp: 0.0 } }
    #[inline] pub fn white(&mut self) -> f32 {
        self.rng = self.rng.wrapping_mul(1664525).wrapping_add(1013904223);
        (self.rng as f32 / u32::MAX as f32) * 2.0 - 1.0
    }
    #[inline] pub fn morph(&mut self, m: f32) -> f32 {
        let w = self.white();
        self.lp = self.lp * 0.95 + w * 0.05;
        let p = self.lp * 3.0;
        w * (1.0 - m) + p * m
    }
}

pub struct Gate { env: EnvelopeFollower, thr: f32, gain: f32, rel: f32 }
impl Gate {
    pub fn new(sr: f32) -> Self {
        Self { env: EnvelopeFollower::new(sr, 1.0, 100.0), thr: 0.001, gain: 1.0, rel: (-1.0/(sr*0.2)).exp() }
    }
    pub fn set_threshold_db(&mut self, db: f32) { self.thr = 10f32.powf(db / 20.0); }
    pub fn set_release(&mut self, sr: f32, s: f32) { self.rel = (-1.0/(sr*s.max(0.001))).exp(); }
    #[inline] pub fn process(&mut self, x: f32) -> f32 {
        let e = self.env.process(x);
        let t = if e > self.thr { 1.0 } else { 0.0 };
        if t > self.gain { self.gain = t; } else { self.gain = t + self.rel * (self.gain - t); }
        x * self.gain
    }
}

pub struct Duck { env: EnvelopeFollower, thr: f32, gain: f32, rel: f32 }
impl Duck {
    pub fn new(sr: f32) -> Self {
        Self { env: EnvelopeFollower::new(sr, 1.0, 100.0), thr: 0.01, gain: 1.0, rel: (-1.0/(sr*0.2)).exp() }
    }
    pub fn set_threshold_db(&mut self, db: f32) { self.thr = 10f32.powf(db / 20.0); }
    pub fn set_release(&mut self, sr: f32, s: f32) { self.rel = (-1.0/(sr*s.max(0.001))).exp(); }
    #[inline] pub fn process(&mut self, sidechain: f32) -> f32 {
        let e = self.env.process(sidechain);
        let t = if e > self.thr { 0.0 } else { 1.0 };
        if t < self.gain { self.gain = t; } else { self.gain = t + self.rel * (self.gain - t); }
        self.gain
    }
}