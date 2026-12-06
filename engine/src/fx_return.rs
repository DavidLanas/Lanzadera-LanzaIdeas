// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! Bus de retorno compartido del mixer.
//!
//! Los cuatro sends de cada pista se suman antes de este módulo; aquí se
//! procesan con un único efecto (Reverb / Delay / Chorus / Drive) y se devuelve
//! una señal estéreo para mezclar en el master. Todo POD y sin asignaciones en
//! el callback: dos líneas de retardo fijas y estado de filtros.

use crate::audio_io::MAX_BLOCK;
use lanzadera_core::session::{
    FX_RETURN_CHORUS, FX_RETURN_DELAY, FX_RETURN_DRIVE, FX_RETURN_OFF, FX_RETURN_REVERB,
};

const DELAY_LEN: usize = 131072;
const MASK: usize = DELAY_LEN - 1;

/// Efecto del bus de retorno. Se construye una sola vez por stream de audio.
pub struct FxReturn {
    buf_l: Box<[f32; DELAY_LEN]>,
    buf_r: Box<[f32; DELAY_LEN]>,
    w: usize,
    damp_l: f32,
    damp_r: f32,
    tone_l: f32,
    tone_r: f32,
    phase: f32,
    sr: f32,
}

impl FxReturn {
    pub fn new(sr: f32) -> Self {
        Self {
            buf_l: Box::new([0.0; DELAY_LEN]),
            buf_r: Box::new([0.0; DELAY_LEN]),
            w: 0,
            damp_l: 0.0,
            damp_r: 0.0,
            tone_l: 0.0,
            tone_r: 0.0,
            phase: 0.0,
            sr: sr.max(8000.0),
        }
    }

    /// Limpia la cola (útil al cambiar de proyecto o reiniciar el transporte).
    pub fn reset(&mut self) {
        self.buf_l.fill(0.0);
        self.buf_r.fill(0.0);
        self.w = 0;
        self.damp_l = 0.0;
        self.damp_r = 0.0;
        self.tone_l = 0.0;
        self.tone_r = 0.0;
        self.phase = 0.0;
    }

    /// Procesa un bloque. `in_*` es la suma de sends; `out_*` recibe el retorno
    /// ya escalado por `level` (0..1). Los parámetros también vienen en 0..1.
    pub fn process(
        &mut self,
        in_l: &[f32],
        in_r: &[f32],
        out_l: &mut [f32],
        out_r: &mut [f32],
        mode: u8,
        level: f32,
        time: f32,
        tone: f32,
    ) {
        let n = in_l
            .len()
            .min(in_r.len())
            .min(out_l.len())
            .min(out_r.len())
            .min(MAX_BLOCK);
        out_l[..n].fill(0.0);
        out_r[..n].fill(0.0);
        if mode == FX_RETURN_OFF || level <= 0.0001 || n == 0 {
            return;
        }

        let time = time.clamp(0.0, 1.0);
        let tone = tone.clamp(0.0, 1.0);

        if mode == FX_RETURN_DRIVE {
            let drive = 1.0 + time * 9.0;
            let coef = 0.05 + tone * 0.85;
            for i in 0..n {
                let x = in_l[i] * drive;
                let y = x.tanh();
                self.tone_l += coef * (y - self.tone_l);
                let x = in_r[i] * drive;
                let y = x.tanh();
                self.tone_r += coef * (y - self.tone_r);
                out_l[i] = self.tone_l * level;
                out_r[i] = self.tone_r * level;
            }
            return;
        }

        let (delay_base, feedback, cross, self_fb, damp_coef, lfo_rate, mix_self, mix_cross) =
            match mode {
                FX_RETURN_REVERB => (
                    0.025 + time * 0.055, // 25..80 ms
                    0.62 + time * 0.22,
                    0.55,
                    0.50,
                    0.08 + tone * 0.60,
                    0.0,
                    0.50,
                    0.35,
                ),
                FX_RETURN_DELAY => (
                    0.08 + time * 0.52, // 80..600 ms
                    0.15 + time * 0.55,
                    0.0,
                    1.0,
                    1.0 - tone * 0.45,
                    0.0,
                    1.0,
                    0.0,
                ),
                FX_RETURN_CHORUS => (
                    0.006 + time * 0.014, // 6..20 ms
                    0.05 + time * 0.05,
                    0.0,
                    0.0,
                    0.9,
                    0.15 + time * 2.5,
                    1.0,
                    0.0,
                ),
                _ => return,
            };

        let base = ((delay_base * self.sr).round() as usize).clamp(1, DELAY_LEN - 1);
        let depth = if mode == FX_RETURN_CHORUS {
            (base as f32 * 0.45).max(1.0)
        } else {
            0.0
        };
        let tau = std::f32::consts::TAU / self.sr;
        let mut w = self.w;
        let mut damp_l = self.damp_l;
        let mut damp_r = self.damp_r;

        for i in 0..n {
            let d = if depth > 0.0 {
                let mod_s = self.phase.sin() * depth;
                ((base as f32 + mod_s).round() as usize).clamp(1, DELAY_LEN - 1)
            } else {
                base
            };
            let rl = self.buf_l[(w + DELAY_LEN - d) & MASK];
            let rr = self.buf_r[(w + DELAY_LEN - d) & MASK];
            damp_l += damp_coef * (rl - damp_l);
            damp_r += damp_coef * (rr - damp_r);
            let fl = damp_l * feedback;
            let fr = damp_r * feedback;

            self.buf_l[w] = in_l[i] + fl * self_fb + fr * cross;
            self.buf_r[w] = in_r[i] + fr * self_fb + fl * cross;

            out_l[i] = (rl * mix_self + rr * mix_cross) * level;
            out_r[i] = (rr * mix_self + rl * mix_cross) * level;

            w = (w + 1) & MASK;
            if lfo_rate > 0.0 {
                self.phase += lfo_rate * tau;
                if self.phase > std::f32::consts::TAU {
                    self.phase -= std::f32::consts::TAU;
                }
            }
        }

        self.w = w;
        self.damp_l = damp_l;
        self.damp_r = damp_r;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn impulse(n: usize) -> Vec<f32> {
        let mut v = vec![0.0; n];
        v[0] = 1.0;
        v
    }

    #[test]
    fn retorno_off_no_suena() {
        let mut fx = FxReturn::new(44100.0);
        let silence = vec![0.0; 128];
        let mut out_l = vec![1.0; 128];
        let mut out_r = vec![1.0; 128];
        fx.process(
            &impulse(128),
            &impulse(128),
            &mut out_l,
            &mut out_r,
            FX_RETURN_OFF,
            1.0,
            0.5,
            0.5,
        );
        assert!(out_l.iter().all(|s| *s == 0.0));
        assert!(out_r.iter().all(|s| *s == 0.0));
        let _ = silence;
    }

    #[test]
    fn retorno_reverb_deja_cola_y_decae() {
        let mut fx = FxReturn::new(44100.0);
        let silence = vec![0.0; 128];
        let mut out_l = vec![0.0; 128];
        let mut out_r = vec![0.0; 128];
        let hit = impulse(128);
        fx.process(
            &hit,
            &hit,
            &mut out_l,
            &mut out_r,
            FX_RETURN_REVERB,
            1.0,
            0.0,
            0.5,
        );

        let mut energy = |fx: &mut FxReturn, blocks: usize| {
            let mut sum = 0.0f32;
            for _ in 0..blocks {
                out_l.fill(0.0);
                out_r.fill(0.0);
                fx.process(
                    &silence,
                    &silence,
                    &mut out_l,
                    &mut out_r,
                    FX_RETURN_REVERB,
                    1.0,
                    0.0,
                    0.5,
                );
                sum += out_l.iter().map(|s| s.abs()).sum::<f32>();
            }
            sum
        };
        let early = energy(&mut fx, 40);
        assert!(early > 0.0, "el reverb debe producir cola");
        let late = energy(&mut fx, 40);
        assert!(late < early, "la cola debe decaer");
    }

    #[test]
    fn retorno_delay_repite_el_impulso() {
        let sr = 44100.0;
        let mut fx = FxReturn::new(sr);
        let n = 128;
        let delay_samples = ((0.08_f32 * sr).round() as usize).max(1);
        let hit = impulse(n);
        let mut out_l = vec![0.0; n];
        let mut out_r = vec![0.0; n];
        fx.process(
            &hit,
            &hit,
            &mut out_l,
            &mut out_r,
            FX_RETURN_DELAY,
            1.0,
            0.0,
            0.5,
        );

        let mut echo = 0.0f32;
        let blocks = delay_samples / n + 1;
        for _ in 0..blocks {
            out_l.fill(0.0);
            out_r.fill(0.0);
            fx.process(
                &vec![0.0; n],
                &vec![0.0; n],
                &mut out_l,
                &mut out_r,
                FX_RETURN_DELAY,
                1.0,
                0.0,
                0.5,
            );
            echo = echo.max(out_l.iter().copied().fold(0.0f32, f32::max));
        }
        assert!(echo > 0.01, "el delay debe repetir la señal");
    }

    #[test]
    fn todos_los_modos_son_finitos() {
        for mode in [
            FX_RETURN_OFF,
            FX_RETURN_REVERB,
            FX_RETURN_DELAY,
            FX_RETURN_CHORUS,
            FX_RETURN_DRIVE,
        ] {
            let mut fx = FxReturn::new(48000.0);
            let mut out_l = vec![0.0; 64];
            let mut out_r = vec![0.0; 64];
            let in_l: Vec<f32> = (0..64).map(|i| (i as f32 * 0.37).sin() * 0.5).collect();
            let in_r: Vec<f32> = (0..64).map(|i| (i as f32 * 0.21).cos() * 0.5).collect();
            for _ in 0..16 {
                fx.process(&in_l, &in_r, &mut out_l, &mut out_r, mode, 0.7, 0.9, 0.9);
            }
            assert!(
                out_l.iter().chain(out_r.iter()).all(|s| s.is_finite()),
                "modo {mode} generó NaN/Inf"
            );
        }
    }

    #[test]
    fn retorno_respeta_el_nivel() {
        let run = |level: f32| {
            let mut fx = FxReturn::new(44100.0);
            let mut out_l = vec![0.0; 128];
            let hit = impulse(128);
            fx.process(
                &hit,
                &hit,
                &mut out_l,
                &mut vec![0.0; 128],
                FX_RETURN_REVERB,
                level,
                0.5,
                0.5,
            );
            out_l.iter().map(|s| s.abs()).sum::<f32>()
        };
        let low = run(0.2);
        let high = run(0.8);
        assert!((high - low * 4.0).abs() < 1e-4);
    }
}
