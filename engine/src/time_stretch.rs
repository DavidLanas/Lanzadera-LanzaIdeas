/// Lectura preserve-pitch básica (granular/OLA stateless) para time-stretch.
/// No cambia el pitch al variar la velocidad de lectura; no usa alloc.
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

/// Lee audio con preserve-pitch aproximado (granular overlap) alrededor de `pos`.
/// `grain` controla tamaño de ventana (samples). Stateless y RT-safe.
pub fn read_preserve_pitch(
    data: &[f32],
    channels: usize,
    df: usize,
    pos: f64,
    grain: usize,
) -> (f32, f32) {
    let g = grain.clamp(64, 2048);
    let half = (g / 2) as isize;
    let center = pos.floor() as isize;
    let mut l = 0.0f32;
    let mut r = 0.0f32;
    let mut ws = 0.0f32;
    let mut i: isize = -(half);
    // paso 4 para coste bajo
    while i < half {
        let idx = center + i;
        if idx >= 0 && (idx as usize) < df {
            let wi = (i + half) as usize;
            let w = hann(wi.min(g - 1), g);
            let (sl, sr) = sample_at(data, channels, df, idx as f64);
            l += sl * w;
            r += sr * w;
            ws += w;
        }
        i += 4;
    }
    if ws > 0.0 {
        (l / ws, r / ws)
    } else {
        sample_at(data, channels, df, pos)
    }
}
