//! Edicion de la muestra de un clip (lote C3). El archivo original no se toca:
//! cada operacion escribe un WAV nuevo junto al actual y recarga el clip por el
//! loader (decodifica + picos + publica). Nada corre en el hilo de audio.
//! Las selecciones se expresan en fraccion del archivo (0..1).
use crate::shared::SessionShared;
use std::sync::Arc;

#[derive(Clone, Copy, Debug)]
pub enum SampleOp {
    /// Ganancia lineal (1.0 = sin cambio).
    Gain(f32),
    /// Lleva el pico a 0.99.
    Normalize,
    /// Invierte la muestra en el tiempo.
    Reverse,
    /// Invierte solo el rango seleccionado (fracciones del archivo).
    ReverseRange(f32, f32),
    /// Silencia el rango (fracciones del archivo).
    Silence(f32, f32),
    FadeIn(f32, f32),
    FadeOut(f32, f32),
    /// El archivo queda solo con el rango. Reajusta loop_bars y pone el offset a 0.
    Trim(f32, f32),
}

fn reverse_frames(data: &mut [f32], channels: usize, a: usize, b: usize) {
    let ch = channels.max(1);
    let n = b.saturating_sub(a);
    for i in 0..n / 2 {
        let left = (a + i) * ch;
        let right = (a + n - 1 - i) * ch;
        for c in 0..ch {
            data.swap(left + c, right + c);
        }
    }
}

fn range_frames(lo: f32, hi: f32, frames: usize) -> (usize, usize) {
    let a = (lo.clamp(0.0, 1.0) * frames as f32) as usize;
    let b = (hi.clamp(0.0, 1.0) * frames as f32) as usize;
    (a.min(b), b.max(a))
}

pub fn apply(shared: &SessionShared, t: usize, s: usize, op: SampleOp) -> Result<String, String> {
    let sd = shared
        .samples
        .load(t, s)
        .ok_or("El clip no tiene audio cargado")?;
    let ch = sd.channels.max(1) as usize;
    let frames = sd.data.len() / ch;
    if frames == 0 {
        return Err("Muestra vacia".into());
    }
    let mut data = sd.data.clone();
    let mut trimmed = false;
    match op {
        SampleOp::Gain(g) => {
            for v in data.iter_mut() {
                *v *= g;
            }
        }
        SampleOp::Normalize => {
            let mut peak = 0.0f32;
            for v in data.iter() {
                let a = v.abs();
                if a > peak {
                    peak = a;
                }
            }
            if peak < 1e-6 {
                return Err("La muestra es silencio".into());
            }
            let g = 0.99 / peak;
            for v in data.iter_mut() {
                *v *= g;
            }
        }
        SampleOp::Reverse => {
            reverse_frames(&mut data, ch, 0, frames);
        }
        SampleOp::ReverseRange(lo, hi) => {
            let (a, b) = range_frames(lo, hi, frames);
            if b <= a {
                return Err("Seleccion vacia".into());
            }
            reverse_frames(&mut data, ch, a, b);
        }
        SampleOp::Silence(lo, hi) => {
            let (a, b) = range_frames(lo, hi, frames);
            if b <= a {
                return Err("Seleccion vacia".into());
            }
            for f in a..b {
                for c in 0..ch {
                    data[f * ch + c] = 0.0;
                }
            }
        }
        SampleOp::FadeIn(lo, hi) => {
            let (a, b) = range_frames(lo, hi, frames);
            if b <= a {
                return Err("Seleccion vacia".into());
            }
            let n = (b - a) as f32;
            for f in a..b {
                let g = (f - a) as f32 / n;
                for c in 0..ch {
                    data[f * ch + c] *= g;
                }
            }
        }
        SampleOp::FadeOut(lo, hi) => {
            let (a, b) = range_frames(lo, hi, frames);
            if b <= a {
                return Err("Seleccion vacia".into());
            }
            let n = (b - a) as f32;
            for f in a..b {
                let g = 1.0 - (f - a) as f32 / n;
                for c in 0..ch {
                    data[f * ch + c] *= g;
                }
            }
        }
        SampleOp::Trim(lo, hi) => {
            let (a, b) = range_frames(lo, hi, frames);
            if b - a < ch * 16 {
                return Err("Seleccion demasiado corta".into());
            }
            data = data[a * ch..b * ch].to_vec();
            trimmed = true;
        }
    }
    let mut peak = 0.0f32;
    for v in data.iter() {
        let a = v.abs();
        if a > peak {
            peak = a;
        }
    }

    let cur = {
        let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
        st.tracks
            .get(t)
            .and_then(|tr| tr.clips.get(s))
            .and_then(|c| c.as_ref())
            .and_then(|c| c.audio_path.clone())
    };
    let src = cur.ok_or("El clip no tiene archivo de audio")?;
    let src_path = std::path::Path::new(&src);
    let stem = src_path
        .file_stem()
        .and_then(|x| x.to_str())
        .unwrap_or("muestra");
    let parent = src_path.parent().unwrap_or(std::path::Path::new("/tmp"));
    let mut dest = parent.join(format!("{}_edit.wav", stem));
    let mut n = 1;
    while dest.exists() {
        dest = parent.join(format!("{}_edit{}.wav", stem, n));
        n += 1;
    }
    let spec = hound::WavSpec {
        channels: ch as u16,
        sample_rate: sd.sample_rate,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut w = hound::WavWriter::create(&dest, spec).map_err(|e| e.to_string())?;
    for v in &data {
        w.write_sample(*v).map_err(|e| e.to_string())?;
    }
    w.finalize().map_err(|e| e.to_string())?;
    let path = dest.to_string_lossy().into_owned();

    // Recortar cambia la duracion: loop_bars se reajusta con la misma regla que la
    // grabacion (multiplo del ciclo de Groove si esta activo) y el offset vuelve a 0.
    if trimmed {
        let secs = (data.len() / ch) as f64 / sd.sample_rate.max(1) as f64;
        let (tempo, g_bars) = {
            let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
            let tempo = st.tempo.max(20.0);
            let g = if shared
                .caja_sched
                .enabled
                .load(std::sync::atomic::Ordering::Relaxed)
            {
                ((shared.caja_sched.schedule.load_full().loop_ticks as u64
                    / lanzadera_core::TICKS_PER_BAR)
                    .max(1)) as f64
            } else {
                1.0
            };
            (tempo, g)
        };
        let raw = secs * tempo / 240.0;
        let bars = (((raw / g_bars).round().max(1.0) * g_bars) as i64).clamp(1, 255) as u8;
        shared.edit(|st| {
            if let Some(Some(c)) = st.tracks.get_mut(t).and_then(|tr| tr.clips.get_mut(s)) {
                c.loop_bars = bars;
                c.loop_start_sec = 0.0;
            }
        });
    }
    shared.request_load(t, s, path.clone());
    Ok(format!("{} · pico {:.2}", path, peak))
}

/// Una pieza de la muestra original (frames): `src_lo..src_hi` del original colocada en `pos`.
#[derive(Clone, Copy, Debug)]
pub struct PieceSpec {
    pub src_lo: usize,
    pub src_hi: usize,
    pub pos: i64,
}

/// Fundido corto (frames) en los bordes de corte para evitar clics.
const PIECE_FADE: usize = 32;

/// Composición pura (sin disco): buffer en silencio del largo del original con las piezas
/// colocadas. Las piezas posteriores de la lista tapan a las anteriores.
pub fn compose_pieces(data: &[f32], ch: usize, pieces: &[PieceSpec]) -> Vec<f32> {
    let ch = ch.max(1);
    let frames = data.len() / ch;
    let mut out = vec![0.0f32; frames * ch];
    for p in pieces {
        let lo = p.src_lo.min(frames);
        let hi = p.src_hi.min(frames);
        if hi <= lo {
            continue;
        }
        let len = hi - lo;
        let len_i = len as i64;
        let continues_left = pieces
            .iter()
            .any(|q| q.src_hi == p.src_lo && q.pos + (q.src_hi as i64 - q.src_lo as i64) == p.pos);
        let continues_right = pieces
            .iter()
            .any(|q| q.src_lo == p.src_hi && q.pos == p.pos + len_i);
        let fade_left = !continues_left && !(p.src_lo == 0 && p.pos == 0);
        let fade_right =
            !continues_right && !(p.src_hi == frames && p.pos + len_i == frames as i64);
        let fade = PIECE_FADE.min(len / 2).max(1);
        for f in 0..len {
            let dst = p.pos + f as i64;
            if dst < 0 || dst >= frames as i64 {
                continue;
            }
            let mut g = 1.0f32;
            if fade_left && f < fade {
                g = f as f32 / fade as f32;
            }
            if fade_right && len - 1 - f < fade {
                g = g.min((len - 1 - f) as f32 / fade as f32);
            }
            for c in 0..ch {
                // g < 1 solo en los bordes de corte: fundido cruzado con lo que hubiera debajo.
                let i = dst as usize * ch + c;
                out[i] = out[i] * (1.0 - g) + data[(lo + f) * ch + c] * g;
            }
        }
    }
    out
}

/// Compone las piezas sobre un buffer en silencio del mismo largo que el original y lo guarda
/// como WAV nuevo (`<nombre>_cortes.wav`); el original no se toca. Las piezas posteriores de la
/// lista tapan a las anteriores. Solo se funden los bordes que NO continúan a otra pieza ni son
/// el inicio/final intacto del archivo.
pub fn render_pieces(
    shared: &SessionShared,
    t: usize,
    s: usize,
    src: &crate::shared::SampleData,
    pieces: &[PieceSpec],
) -> Result<String, String> {
    let ch = src.channels.max(1) as usize;
    let frames = src.data.len() / ch;
    if frames == 0 {
        return Err("Muestra vacia".into());
    }
    let out = compose_pieces(&src.data, ch, pieces);
    let mut peak = 0.0f32;
    for v in out.iter() {
        peak = peak.max(v.abs());
    }

    let cur = {
        let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
        st.tracks
            .get(t)
            .and_then(|tr| tr.clips.get(s))
            .and_then(|c| c.as_ref())
            .and_then(|c| c.audio_path.clone())
    };
    let base = cur.ok_or("El clip no tiene archivo de audio")?;
    let base_path = std::path::Path::new(&base);
    let stem = base_path
        .file_stem()
        .and_then(|x| x.to_str())
        .unwrap_or("muestra");
    let parent = base_path.parent().unwrap_or(std::path::Path::new("/tmp"));
    let mut dest = parent.join(format!("{}_cortes.wav", stem));
    let mut n = 1;
    while dest.exists() {
        dest = parent.join(format!("{}_cortes{}.wav", stem, n));
        n += 1;
    }
    let spec = hound::WavSpec {
        channels: ch as u16,
        sample_rate: src.sample_rate,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut w = hound::WavWriter::create(&dest, spec).map_err(|e| e.to_string())?;
    for v in &out {
        w.write_sample(*v).map_err(|e| e.to_string())?;
    }
    w.finalize().map_err(|e| e.to_string())?;
    let path = dest.to_string_lossy().into_owned();
    shared.request_load(t, s, path.clone());
    Ok(format!("{} · pico {:.2}", path, peak))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn piezas_se_recolocan_y_los_bordes_intactos_no_se_funden() {
        // Original de 100 frames mono con valor = índice+1.
        let src: Vec<f32> = (0..100).map(|i| i as f32 + 1.0).collect();
        // Base intacta + trozo 20..90 colocado en 30 (tapa lo que hay debajo).
        let pieces = [
            PieceSpec { src_lo: 0, src_hi: 100, pos: 0 },
            PieceSpec { src_lo: 20, src_hi: 90, pos: 30 },
        ];
        let out = compose_pieces(&src, 1, &pieces);
        assert_eq!(out.len(), 100);
        // inicio del archivo intacto (sin fundido)
        assert_eq!(out[0], 1.0);
        assert_eq!(out[10], 11.0);
        // antes de la pieza se conserva la base
        assert_eq!(out[29], 30.0);
        // en el interior de la pieza (fuera de los fundidos) suena la pieza, no la base
        assert_eq!(out[65], src[55]);
    }

    #[test]
    fn pieza_suelta_deja_silencio_donde_estaba() {
        let src: Vec<f32> = vec![1.0; 200];
        let out = compose_pieces(&src, 1, &[PieceSpec { src_lo: 0, src_hi: 100, pos: 100 }]);
        assert_eq!(out[10], 0.0);
        assert_eq!(out[150], 1.0);
    }

    #[test]
    fn reverse_range_solo_cambia_la_seleccion_y_respeta_canales() {
        let mut data = vec![1.0, 10.0, 2.0, 20.0, 3.0, 30.0, 4.0, 40.0, 5.0, 50.0];
        reverse_frames(&mut data, 2, 1, 4);
        assert_eq!(
            data,
            vec![1.0, 10.0, 4.0, 40.0, 3.0, 30.0, 2.0, 20.0, 5.0, 50.0]
        );
    }
}
