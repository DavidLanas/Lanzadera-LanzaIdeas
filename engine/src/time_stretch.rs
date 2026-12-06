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

    /// Busca mejor alineación por correlación alrededor de `desired` comparando
    /// la región de solape con el audio ya presente en el buffer de salida.
    fn best_pos(&self, data: &[f32], channels: usize, df: usize, desired: f64) -> f64 {
        let n = self.grain.min(self.out_buf_l.len());
        let half = (n as f64) / 2.0;
        let search: isize = 96;
        let step: isize = 2;
        let mut best = desired;
        let mut best_score = f32::MIN;
        let base = self.out_len; // donde empezará el nuevo grano
        let overlap = self.hop.min(n.saturating_sub(1)); // zona a comparar
        let mut off: isize = -search;
        while off <= search {
            let cand = desired + off as f64;
            let mut score = 0.0f32;
            let mut energy = 0.0f32;
            let mut k = 0usize;
            // comparar contra muestras ya existentes en el overlap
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
                    energy += sl * sl + sr * sr + ol * ol + orr * orr;
                }
                k += 4;
            }
            let norm = if energy > 1e-9 {
                score / energy.sqrt()
            } else {
                0.0
            };
            if norm > best_score {
                best_score = norm;
                best = cand;
            }
            off += step;
        }
        best
    }

    fn add_grain(&mut self, data: &[f32], channels: usize, df: usize, desired: f64) {
        let n = self.grain.min(self.out_buf_l.len());
        self.compact();
        let base = self.out_len;
        if base + n >= self.out_buf_l.len() {
            return;
        }

        let best = self.best_pos(data, channels, df, desired);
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
            let mut k = 0usize;
            while k < 4 {
                self.add_grain(data, channels, df, self.ana_pos);
                self.ana_pos += self.hop as f64 * rate.clamp(0.25, 4.0);
                k += 1;
            }
        }

        let drift = target_src_pos - self.ana_pos;
        let max_drift = self.grain as f64 * 2.0;
        if drift.abs() > max_drift {
            // desincronizado: resincronizar
            self.reset(target_src_pos);
            self.initialized = true;
            let mut k = 0usize;
            while k < 4 {
                self.add_grain(data, channels, df, self.ana_pos);
                self.ana_pos += self.hop as f64 * rate.clamp(0.25, 4.0);
                k += 1;
            }
        }

        // asegurar que hay suficientes muestras de salida
        while self.out_pos + self.hop >= self.out_len {
            let desired = self.ana_pos + drift * 0.02;
            self.add_grain(data, channels, df, desired);
            self.ana_pos += self.hop as f64 * rate.clamp(0.25, 4.0);
            if self.out_buf_l.len() == 0 {
                break;
            }
            // seguridad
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
