mod clip;
mod note;
mod track;

use super::*;

impl SessionView {
    /// Balística del medidor dB del Inspector: pico con hold de 1,2 s y caída
    /// exponencial (~14 dB/s), latch de clip hasta que el usuario lo limpia.
    /// `idx`: pista, MAX_TRACKS = Master, MAX_TRACKS + 1 = bus Groove.
    pub(in crate::view) fn inspector_meter_state(
        &mut self,
        ctx: &egui::Context,
        idx: usize,
        level: f32,
    ) -> (f32, f32, bool) {
        let dt = ctx.input(|i| i.unstable_dt).clamp(0.0, 0.1);

        let idx = idx.min(lanzadera_core::MAX_TRACKS + 1);
        let level = level.clamp(0.0, 1.0);
        // El nivel ya llega suavizado desde `RtStore::update_meters`.
        let shown = level;
        if level > self.inspector_peak_hold[idx] {
            self.inspector_peak_hold[idx] = level;
            self.inspector_hold_remaining[idx] = 1.2;
        } else if self.inspector_hold_remaining[idx] > 0.0 {
            self.inspector_hold_remaining[idx] =
                (self.inspector_hold_remaining[idx] - dt).max(0.0);
        } else {
            // 14 dB/s en amplitud: exp(-14/20 * ln(10) * dt) ≈ exp(-1.612 * dt)
            self.inspector_peak_hold[idx] *= (-1.612 * dt).exp();
        }
        if self.inspector_peak_hold[idx] < 1e-5 {
            self.inspector_peak_hold[idx] = 0.0;
        }
        if level >= 0.98 {
            self.inspector_clip_latch[idx] = true;
        }
        (shown, self.inspector_peak_hold[idx], self.inspector_clip_latch[idx])
    }

    pub(in crate::view) fn inspector_clear_clip(&mut self, idx: usize) {
        let idx = idx.min(lanzadera_core::MAX_TRACKS + 1);
        self.inspector_clip_latch[idx] = false;
    }

    /// Texto del nivel instantáneo en dB para la lectura del Inspector.
    pub(in crate::view) fn inspector_db_text(level: f32) -> String {
        if level <= 1e-5 {
            "-inf".to_string()
        } else {
            format!("{:+.1}", 20.0 * level.max(1e-6).log10())
        }
    }
}
