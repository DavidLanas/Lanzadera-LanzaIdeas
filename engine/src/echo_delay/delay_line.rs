pub struct DelayLine { buffer: Vec<f32>, write_pos: usize, mask: usize }

impl DelayLine {
    pub fn new(max_samples: usize) -> Self {
        let size = max_samples.next_power_of_two().max(4);
        Self { buffer: vec![0.0; size], write_pos: 0, mask: size - 1 }
    }
    pub fn clear(&mut self) { self.buffer.fill(0.0); self.write_pos = 0; }
    #[inline] pub fn write(&mut self, x: f32) {
        self.buffer[self.write_pos] = x;
        self.write_pos = (self.write_pos + 1) & self.mask;
    }
    /// Lectura con interpolación cúbica de Hermite (4 puntos).
    #[inline] pub fn read_interpolated(&self, delay_samples: f32) -> f32 {
        let d = delay_samples.max(1.0);
        let read_pos = self.write_pos as f32 - d;
        let size = self.buffer.len() as f32;
        let rp = read_pos.rem_euclid(size);
        let i = rp.floor() as isize;
        let frac = rp - i as f32;
        let y0 = self.get(i - 1);
        let y1 = self.get(i);
        let y2 = self.get(i + 1);
        let y3 = self.get(i + 2);
        let c0 = y1;
        let c1 = 0.5 * (y2 - y0);
        let c2 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
        let c3 = 0.5 * (y3 - y0) + 1.5 * (y1 - y2);
        c0 + c1 * frac + c2 * frac * frac + c3 * frac * frac * frac
    }
    #[inline] fn get(&self, i: isize) -> f32 {
        let mask = self.mask as isize;
        self.buffer[(i & mask) as usize]
    }
}