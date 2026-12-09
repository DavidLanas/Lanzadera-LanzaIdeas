/// WSOLA stateful (preserve-pitch) con selección por correlación.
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

    fn hop_for_rate(&self, rate: f64) -> usize {
        let r = rate.clamp(0.25, 4.0);
        let base = if (r - 1.0).abs() < 0.05 {
            320.0
        } else if r < 1.0 {
            224.0
        } else {
            288.0
        };
        (base as usize).clamp(128, self.grain / 2)
    }

    pub fn reset(&mut self, start_pos: f64) {
        self.ana_pos = start_pos.max(0.0);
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

    fn compact(&mut self) {
        if self.out_pos <= 2048 {
            return;
        }
        let remain = self.out_len.saturating_sub(self.out_pos);
        let mut i = 0usize;
        while i < remain {
            self.out_buf_l[i] = self.out_buf_l[self.out_pos + i];
            self.out_buf_r[i] = self.out_buf_r[self.out_pos + i];
            i += 1;
        }
        let mut j = remain;
        while j < self.out_buf_l.len() {
            self.out_buf_l[j] = 0.0;
            self.out_buf_r[j] = 0.0;
            j += 1;
        }
        self.out_len = remain;
        self.out_pos = 0;
    }

    fn best_pos(
        &self,
        data: &[f32],
        channels: usize,
        df: usize,
        desired: f64,
        overlap: usize,
    ) -> f64 {
        let n = self.grain.min(self.out_buf_l.len());
        let half = (n as f64) / 2.0;
        let search: isize = 128;
        let mut best = desired;
        let mut best_score = f32::MIN;
        let base = self.out_len;
        let overlap = overlap.min(n.saturating_sub(1));
        let mut off: isize = -search;
        while off <= search {
            let step: isize = if off.abs() < 32 { 1 } else { 2 };
            let cand = desired + off as f64;
            let mut score = 0.0f32;
            let mut energy_a = 0.0f32;
            let mut energy_b = 0.0f32;
            let mut k = 0usize;
            while k < overlap {
                let idx_out = base + k;
                if idx_out >= self.out_buf_l.len() {
                    break;
                }
                let ol = self.out_buf_l[idx_out];
                let orr = self.out_buf_r[idx_out];
                if ol.abs() > 0.0 || orr.abs() > 0.0 {
                    let src = cand - half + k as f64;
                    let (sl, sr) = Self::sample_at(data, channels, df, src);
                    score += sl * ol + sr * orr;
                    energy_a += sl * sl + sr * sr;
                    energy_b += ol * ol + orr * orr;
                }
                k += 2;
            }
            let norm = if energy_a > 1e-9 && energy_b > 1e-9 {
                score / (energy_a.sqrt() * energy_b.sqrt())
            } else {
                score
            };
            if norm > best_score {
                best_score = norm;
                best = cand;
            }
            off += step;
        }
        best
    }

    fn add_grain(&mut self, data: &[f32], channels: usize, df: usize, desired: f64, hop: usize) {
        let n = self.grain.min(self.out_buf_l.len());
        self.compact();
        let base = self.out_len;
        if base + n >= self.out_buf_l.len() {
            return;
        }
        let overlap = hop.min(n.saturating_sub(1));
        let best = self.best_pos(data, channels, df, desired, overlap);
        self.ana_pos = best;
        let half = (n as f64) / 2.0;
        let mut i = 0usize;
        while i < n {
            let w = Self::hann(i, n);
            let src = self.ana_pos - half + i as f64;
            let (l, r) = Self::sample_at(data, channels, df, src);
            self.out_buf_l[base + i] += l * w;
            self.out_buf_r[base + i] += r * w;
            i += 1;
        }
        if self.out_len < base + n {
            self.out_len = base + n;
        }
        let _ = overlap;
    }

    pub fn next(
        &mut self,
        data: &[f32],
        channels: usize,
        df: usize,
        target_src_pos: f64,
        rate: f64,
    ) -> (f32, f32) {
        let rate = rate.clamp(0.25, 4.0);
        let hop = self.hop_for_rate(rate);
        if !self.initialized {
            self.reset(target_src_pos);
            self.initialized = true;
            let mut k = 0usize;
            while k < 4 {
                self.add_grain(data, channels, df, self.ana_pos, hop);
                self.ana_pos += hop as f64 * rate;
                k += 1;
            }
        }
        let drift = target_src_pos - self.ana_pos;
        let max_drift = self.grain as f64 * 2.0;
        if drift.abs() > max_drift {
            self.reset(target_src_pos);
            self.initialized = true;
            let mut k = 0usize;
            while k < 4 {
                self.add_grain(data, channels, df, self.ana_pos, hop);
                self.ana_pos += hop as f64 * rate;
                k += 1;
            }
        }
        while self.out_pos + hop >= self.out_len {
            let desired = self.ana_pos + drift * 0.015;
            self.add_grain(data, channels, df, desired, hop);
            self.ana_pos += hop as f64 * rate;
            if self.out_len > self.out_buf_l.len().saturating_sub(self.grain + 2)
                && self.out_pos + 1 < self.out_len
            {
                break;
            }
        }
        let i = self.out_pos.min(self.out_buf_l.len().saturating_sub(1));
        let l = self.out_buf_l[i];
        let r = self.out_buf_r[i];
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
