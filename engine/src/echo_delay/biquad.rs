#[derive(Clone, Copy)]
pub struct BiquadCoeffs { pub b0: f32, pub b1: f32, pub b2: f32, pub a1: f32, pub a2: f32 }

impl BiquadCoeffs {
    pub fn identity() -> Self { Self { b0: 1.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0 } }

    pub fn lowpass(sr: f32, freq: f32, q: f32) -> Self {
        let w0 = std::f32::consts::TAU * freq / sr;
        let (s, c) = w0.sin_cos();
        let alpha = s / (2.0 * q);
        let a0 = 1.0 + alpha;
        Self {
            b0: ((1.0 - c) * 0.5) / a0, b1: (1.0 - c) / a0, b2: ((1.0 - c) * 0.5) / a0,
            a1: (-2.0 * c) / a0, a2: (1.0 - alpha) / a0,
        }
    }
    pub fn highpass(sr: f32, freq: f32, q: f32) -> Self {
        let w0 = std::f32::consts::TAU * freq / sr;
        let (s, c) = w0.sin_cos();
        let alpha = s / (2.0 * q);
        let a0 = 1.0 + alpha;
        Self {
            b0: ((1.0 + c) * 0.5) / a0, b1: (-(1.0 + c)) / a0, b2: ((1.0 + c) * 0.5) / a0,
            a1: (-2.0 * c) / a0, a2: (1.0 - alpha) / a0,
        }
    }
}

pub struct Biquad { c: BiquadCoeffs, z1: f32, z2: f32 }

impl Biquad {
    pub fn new() -> Self { Self { c: BiquadCoeffs::identity(), z1: 0.0, z2: 0.0 } }
    pub fn set_coeffs(&mut self, c: BiquadCoeffs) { self.c = c; }
    pub fn reset(&mut self) { self.z1 = 0.0; self.z2 = 0.0; }
    #[inline] pub fn process(&mut self, x: f32) -> f32 {
        let y = self.c.b0 * x + self.z1;
        self.z1 = self.c.b1 * x - self.c.a1 * y + self.z2;
        self.z2 = self.c.b2 * x - self.c.a2 * y;
        y
    }
}