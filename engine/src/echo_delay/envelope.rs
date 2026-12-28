pub struct EnvelopeFollower { env: f32, atk: f32, rel: f32 }

impl EnvelopeFollower {
    pub fn new(sr: f32, attack_ms: f32, release_ms: f32) -> Self {
        Self {
            env: 0.0,
            atk: (-1.0 / (sr * attack_ms / 1000.0)).exp(),
            rel: (-1.0 / (sr * release_ms / 1000.0)).exp(),
        }
    }
    pub fn set_release(&mut self, sr: f32, release_ms: f32) {
        self.rel = (-1.0 / (sr * release_ms / 1000.0)).exp();
    }
    #[inline] pub fn process(&mut self, x: f32) -> f32 {
        let r = x.abs();
        let c = if r > self.env { self.atk } else { self.rel };
        self.env = r + c * (self.env - r);
        self.env
    }
    pub fn value(&self) -> f32 { self.env }
}