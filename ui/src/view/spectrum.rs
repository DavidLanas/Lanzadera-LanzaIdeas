use super::*;

pub struct SpectrumAnalyzer {
    buf: [f32; 2048],
    bins: [f32; 256],
    smooth: [f32; 256],
}

impl Default for SpectrumAnalyzer {
    fn default() -> Self {
        Self { buf: [0.0; 2048], bins: [0.0; 256], smooth: [0.0; 256] }
    }
}

impl SpectrumAnalyzer {
    pub fn draw(&mut self, ui: &mut egui::Ui, shared: &SessionShared, height: f32, id: &str) {
        let sr = shared.rt.spectrum_snapshot(&mut self.buf).max(1) as f32;
        // Hann window + FFT
        let n = 1024usize;
        let mut re = [0.0f32; 1024];
        let mut im = [0.0f32; 1024];
        let start = self.buf.len().saturating_sub(n);
        for i in 0..n {
            let w = 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / (n as f32 - 1.0)).cos();
            re[i] = self.buf[start + i] * w;
            im[i] = 0.0;
        }
        fft_in_place(&mut re, &mut im);

        let bars = 96usize.min(self.bins.len());
        let min_hz = 20.0f32;
        let max_hz = (sr * 0.5).min(20000.0).max(min_hz + 1.0);
        for b in 0..bars {
            let t0 = b as f32 / bars as f32;
            let t1 = (b + 1) as f32 / bars as f32;
            let f0 = min_hz * (max_hz / min_hz).powf(t0);
            let f1 = min_hz * (max_hz / min_hz).powf(t1);
            let i0 = ((f0 * n as f32 / sr) as usize).clamp(1, n / 2 - 1);
            let i1 = ((f1 * n as f32 / sr) as usize).clamp(i0 + 1, n / 2);
            let mut mag = 0.0f32;
            let mut count = 0usize;
            for i in i0..i1 {
                let m = (re[i] * re[i] + im[i] * im[i]).sqrt() / (n as f32 * 0.25);
                if m > mag { mag = m; }
                count += 1;
            }
            if count == 0 { mag = 0.0; }
            let db = 20.0 * (mag.max(1e-6)).log10();
            let norm = ((db + 90.0) / 90.0).clamp(0.0, 1.0);
            self.bins[b] = norm;
            // smoothing
            let s = self.smooth[b];
            self.smooth[b] = if norm > s { s + (norm - s) * 0.35 } else { s + (norm - s) * 0.08 };
        }

        let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width().max(120.0), height), egui::Sense::click());
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 4.0, egui::Color32::from_rgb(14, 16, 20));
        p.rect_stroke(rect, 4.0, egui::Stroke::new(1.0, theme().border));

        // grid lines
        for db in [-60.0f32, -30.0, -12.0, 0.0] {
            let y = rect.bottom() - ((db + 90.0) / 90.0).clamp(0.0, 1.0) * rect.height();
            p.line_segment([egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)], egui::Stroke::new(0.5, egui::Color32::from_rgba_unmultiplied(255,255,255,18)));
        }

        let w = rect.width() / bars as f32;
        for b in 0..bars {
            let v = self.smooth[b];
            let h = v * rect.height();
            if h <= 0.5 { continue; }
            let x0 = rect.left() + b as f32 * w;
            let bar = egui::Rect::from_min_max(egui::pos2(x0 + 0.5, rect.bottom() - h), egui::pos2(x0 + w - 0.5, rect.bottom()));
            let col = egui::Color32::from_rgb((80.0 + 120.0 * v) as u8, (180.0 - 40.0 * v) as u8, (120.0 + 60.0 * (1.0 - v)) as u8);
            p.rect_filled(bar, 1.0, col);
        }
        // hint
        p.text(egui::pos2(rect.left() + 6.0, rect.top() + 4.0), egui::Align2::LEFT_TOP, "Spectrum", egui::FontId::proportional(9.0), theme().text_dim);

        if resp.clicked() {
            // toggle window open handled by caller via id
            ui.ctx().memory_mut(|m| {
                let key = egui::Id::new(("spectrum_window_open", id));
                let v = m.data.get_temp::<bool>(key).unwrap_or(false);
                m.data.insert_temp(key, !v);
            });
        }
        resp.on_hover_text("Clic para abrir/cerrar ventana de espectro");
    }

    pub fn draw_window(&mut self, ctx: &egui::Context, shared: &SessionShared, id: &str, title: &str) {
        let key = egui::Id::new(("spectrum_window_open", id));
        let mut open = ctx.memory(|m| m.data.get_temp::<bool>(key).unwrap_or(false));
        if !open { return; }
        egui::Window::new(title)
            .id(egui::Id::new(("spectrum_window", id)))
            .open(&mut open)
            .default_size([700.0, 260.0])
            .resizable(true)
            .show(ctx, |ui| {
                self.draw(ui, shared, ui.available_height().max(180.0), &(id.to_string() + "_win"));
            });
        ctx.memory_mut(|m| m.data.insert_temp(key, open));
    }
}

pub(crate) fn fft_in_place(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    // bit-reverse
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 { j ^= bit; bit >>= 1; }
        j ^= bit;
        if i < j { re.swap(i, j); im.swap(i, j); }
    }
    let mut len = 2usize;
    while len <= n {
        let ang = -2.0 * std::f32::consts::PI / len as f32;
        let wlen_re = ang.cos();
        let wlen_im = ang.sin();
        let mut i = 0;
        while i < n {
            let mut w_re = 1.0f32;
            let mut w_im = 0.0f32;
            for k in 0..(len / 2) {
                let u_re = re[i + k];
                let u_im = im[i + k];
                let v_re = re[i + k + len / 2] * w_re - im[i + k + len / 2] * w_im;
                let v_im = re[i + k + len / 2] * w_im + im[i + k + len / 2] * w_re;
                re[i + k] = u_re + v_re;
                im[i + k] = u_im + v_im;
                re[i + k + len / 2] = u_re - v_re;
                im[i + k + len / 2] = u_im - v_im;
                let nw_re = w_re * wlen_re - w_im * wlen_im;
                let nw_im = w_re * wlen_im + w_im * wlen_re;
                w_re = nw_re; w_im = nw_im;
            }
            i += len;
        }
        len <<= 1;
    }
}
