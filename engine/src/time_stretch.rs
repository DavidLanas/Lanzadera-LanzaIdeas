/// WSOLA stateful (preserve-pitch) con solapamiento 75 % y selección por correlación.
/// Sin alloc en RT: buffers fijos creados en `new()`.
///
/// Modelo: la salida se construye sumando granos Hann de `GRAIN` muestras colocados cada
/// `HOP_S` muestras de salida (75 % de solape ⇒ suma de ventanas constante). El centro fuente de
/// cada grano sale de `target_src_pos` (posición fuente del frame de salida actual) más
/// `rate` frames fuente por cada frame de salida de adelanto; después se ajusta ±`SEARCH`
/// muestras maximizando la correlación con la continuación natural del grano anterior.
/// Con `rate == 1` y una posición objetivo que avanza 1 frame por frame, la salida es idéntica a la entrada.
const GRAIN: usize = 1024;
const HOP_S: usize = GRAIN / 4;
const RING: usize = 4096; // potencia de 2, > GRAIN + HOP_S
const MASK: usize = RING - 1;
const SEARCH: i64 = 128;
const CORR_LEN: usize = 256; // muestras comparadas (de las GRAIN - HOP_S ya solapadas)
const CORR_STEP: usize = 2;
const CORR_N: usize = CORR_LEN / CORR_STEP;

#[derive(Clone)]
pub struct Wsola {
    ring_l: Vec<f32>,
    ring_r: Vec<f32>,
    /// Contador absoluto de la próxima muestra de salida a leer.
    out_pos: i64,
    /// Inicio (contador absoluto) del próximo grano a sintetizar.
    next_g0: i64,
    /// Centro fuente (entero) del último grano, para la continuación natural.
    prev_center: i64,
    has_prev: bool,
    /// Última posición objetivo recibida (detecta saltos: loop, seek, cambio de clip).
    last_target: f64,
    initialized: bool,
    window: Vec<f32>,
}

impl Wsola {
    pub fn new() -> Self {
        let window: Vec<f32> = (0..GRAIN)
            .map(|i| {
                // Hann periódica; con HOP_S = GRAIN/4 suma 2.0 ⇒ se escala por 0.5.
                0.25 - 0.25 * ((2.0 * std::f32::consts::PI * i as f32) / GRAIN as f32).cos()
            })
            .collect();
        Self {
            ring_l: vec![0.0; RING],
            ring_r: vec![0.0; RING],
            out_pos: 0,
            next_g0: 0,
            prev_center: 0,
            has_prev: false,
            last_target: 0.0,
            initialized: false,
            window,
        }
    }

    pub fn reset(&mut self, start_pos: f64) {
        self.ring_l.fill(0.0);
        self.ring_r.fill(0.0);
        // Empezamos en GRAIN para que los 4 granos que cubren la primera muestra
        // (g0 = HOP_S, 2·HOP_S, 3·HOP_S, 4·HOP_S) se sinteticen antes de leerla.
        self.out_pos = GRAIN as i64;
        self.next_g0 = HOP_S as i64;
        self.has_prev = false;
        self.prev_center = 0;
        self.last_target = start_pos;
        self.initialized = true;
    }

    #[inline]
    fn mono_at(data: &[f32], ch: usize, df: usize, i: i64) -> f32 {
        if df == 0 || i < 0 || i as usize >= df {
            return 0.0;
        }
        let i = i as usize;
        if ch == 1 {
            data[i]
        } else {
            0.5 * (data[i * ch] + data[i * ch + 1])
        }
    }

    #[inline]
    fn sample_at(data: &[f32], channels: usize, df: usize, pos: f64) -> (f32, f32) {
        if df == 0 {
            return (0.0, 0.0);
        }
        let p = if pos.is_finite() { pos } else { 0.0 };
        if p < 0.0 || p >= df as f64 {
            return (0.0, 0.0);
        }
        let i0 = p as usize;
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

    /// Elige el centro fuente del grano: alrededor de `desired`, el que mejor continúa
    /// al grano anterior (correlación normalizada, grueso→fino).
    fn best_center(&self, data: &[f32], ch: usize, df: usize, desired: f64) -> i64 {
        let d = desired.round() as i64;
        if !self.has_prev {
            return d;
        }
        let half = (GRAIN / 2) as i64;
        // Plantilla = continuación natural del grano anterior.
        let tmpl_start = self.prev_center + HOP_S as i64 - half;
        let mut tmpl = [0.0f32; CORR_N];
        let mut e_t = 0.0f32;
        for (k, t) in tmpl.iter_mut().enumerate() {
            let v = Self::mono_at(data, ch, df, tmpl_start + (k * CORR_STEP) as i64);
            *t = v;
            e_t += v * v;
        }
        if e_t < 1e-9 {
            return d; // silencio: no hay nada que alinear
        }
        let score = |c: i64| -> f32 {
            let s0 = c - half;
            let mut dot = 0.0f32;
            let mut e_c = 0.0f32;
            for (k, t) in tmpl.iter().enumerate() {
                let v = Self::mono_at(data, ch, df, s0 + (k * CORR_STEP) as i64);
                dot += v * *t;
                e_c += v * v;
            }
            if e_c < 1e-9 {
                -1.0
            } else {
                dot / (e_c * e_t).sqrt()
            }
        };
        // Grueso: paso 4, ordenado por cercanía a `d` (el empate gana el más cercano).
        let mut best = d;
        let mut best_s = score(d);
        let mut off = 4i64;
        while off <= SEARCH {
            for c in [d - off, d + off] {
                let s = score(c);
                if s > best_s {
                    best_s = s;
                    best = c;
                }
            }
            off += 4;
        }
        // Fino: ±3 alrededor del mejor grueso.
        let center = best;
        for o in 1..=3i64 {
            for c in [center - o, center + o] {
                let s = score(c);
                if s > best_s {
                    best_s = s;
                    best = c;
                }
            }
        }
        best
    }

    fn add_grain(&mut self, data: &[f32], channels: usize, df: usize, center: i64, g0: i64) {
        let half = (GRAIN / 2) as i64;
        let mut i = 0usize;
        while i < GRAIN {
            let out_idx = g0 + i as i64;
            if out_idx >= self.out_pos {
                let w = self.window[i];
                let (l, r) = Self::sample_at(data, channels, df, (center - half + i as i64) as f64);
                let ri = (out_idx as usize) & MASK;
                self.ring_l[ri] += l * w;
                self.ring_r[ri] += r * w;
            }
            i += 1;
        }
    }

    /// `target_src_pos`: posición fuente (frames) correspondiente al frame de salida actual.
    /// `rate`: frames fuente consumidos por frame de salida (1.0 = velocidad original).
    pub fn next(
        &mut self,
        data: &[f32],
        channels: usize,
        df: usize,
        target_src_pos: f64,
        rate: f64,
    ) -> (f32, f32) {
        let rate = rate.clamp(0.25, 4.0);
        let target = if target_src_pos.is_finite() { target_src_pos } else { 0.0 };
        // Salto de posición (loop, seek, otro clip): reiniciar. En marcha normal el objetivo avanza ≤ 4 frames.
        if !self.initialized || (target - self.last_target).abs() > 16.0 {
            self.reset(target);
        }
        self.last_target = target;

        // Sintetiza todos los granos que cubren la muestra de salida actual.
        while self.next_g0 <= self.out_pos {
            let g0 = self.next_g0;
            let center_out = g0 + (GRAIN / 2) as i64;
            let desired = target + (center_out - self.out_pos) as f64 * rate;
            let c = self.best_center(data, channels, df, desired);
            self.add_grain(data, channels, df, c, g0);
            self.prev_center = c;
            self.has_prev = true;
            self.next_g0 += HOP_S as i64;
        }

        let i = (self.out_pos as usize) & MASK;
        let l = self.ring_l[i];
        let r = self.ring_r[i];
        self.ring_l[i] = 0.0;
        self.ring_r[i] = 0.0;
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

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(sr: usize, secs: usize, f0: f64) -> Vec<f32> {
        (0..sr * secs)
            .map(|i| (2.0 * std::f64::consts::PI * f0 * i as f64 / sr as f64).sin() as f32 * 0.5)
            .collect()
    }

    /// Regresión: a rate 1.0 el WSOLA debe devolver la señal original (antes sonaba a ~0.3x,
    /// con modulación de amplitud y reinicios cada ~60 ms).
    #[test]
    fn rate_one_is_transparent() {
        let sr = 48_000;
        let data = sine(sr, 5, 440.0);
        let mut w = Wsola::new();
        let start = 48_000usize;
        let mut max_err = 0.0f32;
        for i in 0..sr * 2 {
            let (l, _r) = w.next(&data, 1, data.len(), (start + i) as f64, 1.0);
            if i >= 2048 {
                max_err = max_err.max((l - data[start + i]).abs());
            }
        }
        assert!(max_err < 1e-3, "error máx {max_err}");
    }

    /// El tono se conserva y la envolvente no se modula al estirar (rate != 1).
    #[test]
    fn stretch_keeps_pitch_and_level() {
        let sr = 48_000;
        let data = sine(sr, 12, 440.0);
        for &rate in &[0.75f64, 1.25, 2.0] {
            let mut w = Wsola::new();
            let mut out = Vec::new();
            for i in 0..sr * 2 {
                let p = 48_000.0 + i as f64 * rate;
                out.push(w.next(&data, 1, data.len(), p, rate).0);
            }
            let seg = &out[sr / 2..];
            let zc = (1..seg.len()).filter(|&k| seg[k - 1] <= 0.0 && seg[k] > 0.0).count();
            let freq = zc as f64 / (seg.len() as f64 / sr as f64);
            assert!((freq - 440.0).abs() < 5.0, "rate {rate}: {freq} Hz");
            let min_rms = seg
                .chunks(1024)
                .map(|c| (c.iter().map(|x| x * x).sum::<f32>() / c.len() as f32).sqrt())
                .fold(f32::MAX, f32::min);
            assert!(min_rms > 0.30, "rate {rate}: rms mínimo {min_rms}");
        }
    }
}
