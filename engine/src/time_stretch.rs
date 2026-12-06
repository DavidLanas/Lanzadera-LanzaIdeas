/// WSOLA/OLA stateful (preserve-pitch) para time-stretch.
/// Sin alloc en RT: buffers fijos.
#[derive(Clone)]
pub struct Wsola {
    grain: usize,
    hop: usize,
    ana_pos: f64,
    out_buf_l: Vec<f32>,
    out_buf_r: Vec<f32>,
    out_pos: usize,
    out_len: usize,
    initialized: bool,
}

impl Wsola {
    pub fn new() -> Self {
        let grain = 1024usize;
        let hop = 256usize;
        Self {
            grain,
            hop,
            ana_pos: 0.0,
            out_buf_l: vec![0.0; 4096],
            out_buf_r: vec![0.0; 4096],
            out_pos: 0,
            out_len: 0,
            initialized: false,
        }
    }

    pub fn reset(&mut self, start_pos: f64) {
        self.ana_pos = start_pos;
        self.out_buf_l.fill(0.0);
        self.out_buf_r.fill(0.0);
        self.out_pos = 0;
        self.out_len = 0;
        self.initialized = false;
    }

    #[inline]
    fn hann(i: usize, n: usize) -> f32 {
        if n <= 1 {
            return 1.0;
        }
        0.5 - 0.5 * ((2.0 * std::f32::consts::PI * i as f32) / (n - 1) as f32).cos()
    }

    #[inline]
    fn sample_at(data: &[f32], channels: usize, df: usize, pos: f64) -> (f32, f32) {
        if df == 0 {
            return (0.0, 0.0);
        }
        let p = if pos.is_finite() { pos.max(0.0) } else { 0.0 };
        let max_i = df.saturating_sub(1);
        let i0 = (p as usize).min(max_i);
        let i1 = (i0 + 1).min(max_i);
        let fr = (p - i0 as f64) as f32;
        let ch = channels.max(1);
        if ch == 1 {
            let s = data[i0] + (data[i1] - data[i0]) * fr;
            (s, s)
        } else {
            let l = data[i0 * ch] + (data[i1 * ch] - data[i0 * ch]) * fr;
            let r = data[i0 * ch + 1] + (data[i1 * ch + 1] - data[i0 * ch + 1]) * fr;
            (l, r)
        }
    }

    fn add_grain(&mut self, data: &[f32], channels: usize, df: usize) {
        let n = self.grain.min(self.out_buf_l.len());
        let hop = self.hop.min(n - 1).max(1);
        // ensure space: shift buffer if needed
        if self.out_pos > 2048 {
            let remain = self.out_len.saturating_sub(self.out_pos);
            let mut i = 0usize;
            while i < remain {
                self.out_buf_l[i] = self.out_buf_l[self.out_pos + i];
                self.out_buf_r[i] = self.out_buf_r[self.out_pos + i];
                i += 1;
            }
            for j in remain..self.out_buf_l.len() {
                self.out_buf_l[j] = 0.0;
                self.out_buf_r[j] = 0.0;
            }
            self.out_len = remain;
            self.out_pos = 0;
        }
        let base = self.out_len;
        if base + n >= self.out_buf_l.len() {
            return;
        }
        let mut i = 0usize;
        let center = self.ana_pos;
        let half = (n as f64) / 2.0;
        while i < n {
            let w = Self::hann(i, n);
            let src = center - half + i as f64;
            let (l, r) = Self::sample_at(data, channels, df, src);
            self.out_buf_l[base + i] += l * w;
            self.out_buf_r[base + i] += r * w;
            i += 1;
        }
        if self.out_len < base + n {
            self.out_len = base + n;
        }
        self.ana_pos += hop as f64; // advance by hop (will be adjusted by rate externally)
        let _ = hop;
    }

    /// Lee una muestra preservando pitch. `target_src_pos` es posición fuente deseada.
    /// `rate` es playback_rate.
    pub fn next(
        &mut self,
        data: &[f32],
        channels: usize,
        df: usize,
        target_src_pos: f64,
        rate: f64,
    ) -> (f32, f32) {
        if !self.initialized {
            self.reset(target_src_pos);
            self.initialized = true;
            // prime a few grains
            let mut k = 0;
            while k < 4 {
                self.add_grain(data, channels, df);
                k += 1;
            }
        }
        // si estamos lejos, resincroniza suavemente
        let drift = target_src_pos - self.ana_pos;
        if drift.abs() > (self.grain as f64 * 2.0) {
            self.reset(target_src_pos);
            self.initialized = true;
            let mut k = 0;
            while k < 4 {
                self.add_grain(data, channels, df);
                k += 1;
            }
        } else {
            // ajusta ana_pos ligeramente hacia target
            self.ana_pos += drift * 0.01 * rate.clamp(0.25, 4.0);
        }
        while self.out_pos + 1 >= self.out_len {
            self.add_grain(data, channels, df);
            if self.out_len == 0 {
                break;
            }
        }
        let i = self.out_pos.min(self.out_buf_l.len().saturating_sub(1));
        let l = self.out_buf_l[i];
        let r = self.out_buf_r[i];
        // clear consumed sample
        self.out_buf_l[i] = 0.0;
        self.out_buf_r[i] = 0.0;
        self.out_pos += 1;
        (l, r)
    }
}

/// Fallback stateless (usado si no hay estado).
pub fn read_preserve_pitch(
    data: &[f32],
    channels: usize,
    df: usize,
    pos: f64,
    _grain: usize,
) -> (f32, f32) {
    if df == 0 {
        return (0.0, 0.0);
    }
    let p = pos.max(0.0);
    let i0 = (p as usize).min(df - 1);
    let i1 = (i0 + 1).min(df - 1);
    let fr = (p - i0 as f64) as f32;
    let ch = channels.max(1);
    if ch == 1 {
        let s = data[i0] + (data[i1] - data[i0]) * fr;
        (s, s)
    } else {
        let l = data[i0 * ch] + (data[i1 * ch] - data[i0 * ch]) * fr;
        let r = data[i0 * ch + 1] + (data[i1 * ch + 1] - data[i0 * ch + 1]) * fr;
        (l, r)
    }
}
