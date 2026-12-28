pub struct SmoothedValue { current: f32, target: f32, coeff: f32, init: bool }

impl SmoothedValue {
    pub fn new(sample_rate: f32, time_sec: f32) -> Self {
        let coeff = if time_sec > 0.0 { 1.0 - (-1.0 / (sample_rate * time_sec)).exp() } else { 1.0 };
        Self { current: 0.0, target: 0.0, coeff, init: false }
    }
    #[inline] pub fn set_target(&mut self, t: f32) { self.target = t; }
    pub fn set_immediate(&mut self, v: f32) { self.current = v; self.target = v; self.init = true; }
    #[inline] pub fn current(&self) -> f32 { self.current }
    #[inline] pub fn next(&mut self) -> f32 {
        if !self.init { self.current = self.target; self.init = true; return self.current; }
        self.current += (self.target - self.current) * self.coeff;
        if (self.target - self.current).abs() < 1e-6 { self.current = self.target; }
        self.current
    }
}