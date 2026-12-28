use super::delay_line::DelayLine;
use super::biquad::{Biquad, BiquadCoeffs};

const DELAYS_MS: [f32; 4] = [29.7, 37.1, 41.1, 43.7];

pub struct Reverb {
    lines: [DelayLine; 4],
    lp: [Biquad; 4],
    fb: [f32; 4],
    sr: f32,
}

impl Reverb {
    pub fn new(sr: f32) -> Self {
        let max = (sr * 0.1) as usize;
        let coeffs = BiquadCoeffs::lowpass(sr, 4000.0, 0.7);
        let mut lp: [Biquad; 4] = std::array::from_fn(|_| Biquad::new());
        for b in lp.iter_mut() { b.set_coeffs(coeffs); }
        Self {
            lines: std::array::from_fn(|_| DelayLine::new(max)),
            lp, fb: [0.7; 4], sr,
        }
    }
    pub fn set_decay(&mut self, decay: f32) {
        let g = 0.5 + decay.clamp(0.0, 1.0) * 0.48;
        for f in self.fb.iter_mut() { *f = g; }
    }
    pub fn reset(&mut self) { for l in self.lines.iter_mut() { l.clear(); } for b in self.lp.iter_mut() { b.reset(); } }
    pub fn process(&mut self, input: [f32; 2]) -> [f32; 2] {
        let x = (input[0] + input[1]) * 0.5;
        let ds: [f32; 4] = std::array::from_fn(|i| {
            let d = (DELAYS_MS[i] / 1000.0) * self.sr;
            self.lines[i].read_interpolated(d)
        });
        let mixed = [
            (ds[0] + ds[1] + ds[2] + ds[3]) * 0.5,
            (ds[0] - ds[1] + ds[2] - ds[3]) * 0.5,
            (ds[0] + ds[1] - ds[2] - ds[3]) * 0.5,
            (ds[0] - ds[1] - ds[2] + ds[3]) * 0.5,
        ];
        for i in 0..4 {
            let filtered = self.lp[i].process(mixed[i]);
            self.lines[i].write(x * 0.3 + filtered * self.fb[i]);
        }
        [(mixed[0] + mixed[2]) * 0.5, (mixed[1] + mixed[3]) * 0.5]
    }
}