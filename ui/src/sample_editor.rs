//! Editor de muestra (lote C3): onda grande con zoom, seleccion, operaciones
//! (gain / normalizar / reversa / silenciar / fades / recorte) y control del
//! loop (offset de inicio y longitud = loop parcial dentro del archivo).
//! Las operaciones viven en engine/src/sample_edit.rs y escriben un WAV nuevo:
//! el original no se toca.
use crate::theme::T;
use crate::waveform;
use egui::{pos2, vec2, Color32, Rect, Sense, Stroke};
use lanzadera_engine::sample_edit::SampleOp;
use lanzadera_engine::shared::SessionShared;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Default)]
pub struct SampleOverlay {
    /// Región audible del clip dentro del archivo (en segundos).
    pub content_offset_sec: f32,
    pub clip_len_sec: f32,
    /// Loop dentro del clip (en segundos, relativo al inicio del audio fuente mostrado).
    pub loop_start_sec: f32,
    pub loop_len_sec: f32,
    pub loop_enabled: bool,
    pub fade_in_sec: f32,
    pub fade_out_sec: f32,
    pub gain_db: f32,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct SampleOverlayEdit {
    pub content_offset_sec: Option<f32>,
    pub loop_start_sec: Option<f32>,
    pub loop_len_sec: Option<f32>,
    pub fade_in_sec: Option<f32>,
    pub fade_out_sec: Option<f32>,
}

pub struct SampleEditor {
    pub open: bool,
    pub target: Option<(usize, usize)>,
    pub path_target: Option<String>,
    pub path_data: Option<Arc<lanzadera_engine::shared::SampleData>>,
    pub zoom: f32,
    pub scroll: f32,
    /// (ancla, actual) en fraccion del archivo; sin ordenar.
    pub sel: Option<(f32, f32)>,
    pub gain_db: f32,
    pub msg: String,
    /// Overlay visual para modo arranger (offset/loop/fades del clip).
    pub overlay: Option<SampleOverlay>,
    /// Edición arrastrada sobre el overlay (arranger). Consumir con take_overlay_edit().
    pub overlay_edit: Option<SampleOverlayEdit>,
    drag_overlay: Option<(OverlayDragKind, f32)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OverlayDragKind {
    ContentStart,
    LoopStart,
    LoopEnd,
    FadeIn,
    FadeOut,
}

impl Default for SampleEditor {
    fn default() -> Self {
        SampleEditor {
            open: false,
            target: None,
            path_target: None,
            path_data: None,
            zoom: 1.0,
            scroll: 0.0,
            sel: None,
            gain_db: 0.0,
            msg: String::new(),
            overlay: None,
            overlay_edit: None,
            drag_overlay: None,
        }
    }
}

fn compute_peaks(data: &[f32], ch: usize, buckets: usize) -> Vec<f32> {
    let frames = data.len() / ch.max(1);
    let mut out = vec![0.0f32; buckets];
    if frames == 0 {
        return out;
    }
    for b in 0..buckets {
        let start = b * frames / buckets;
        let end = (((b + 1) * frames / buckets).max(start + 1)).min(frames);
        let mut m = 0.0f32;
        for f in start..end {
            for c in 0..ch.max(1) {
                m = m.max(data[f * ch.max(1) + c].abs());
            }
        }
        out[b] = m;
    }
    out
}
impl SampleEditor {
    pub fn open_for(&mut self, t: usize, s: usize) {
        self.open = true;
        self.target = Some((t, s));
        self.path_target = None;
        self.path_data = None;
        self.overlay = None;
        self.overlay_edit = None;
        self.drag_overlay = None;
        self.zoom = 1.0;
        self.scroll = 0.0;
        self.sel = None;
        self.msg.clear();
    }

    pub fn open_for_path(&mut self, path: &str) {
        self.open = true;
        self.target = None;
        self.path_target = Some(path.to_string());
        self.path_data = None;
        self.overlay = None;
        self.overlay_edit = None;
        self.drag_overlay = None;
        self.zoom = 1.0;
        self.scroll = 0.0;
        self.sel = None;
        self.msg.clear();
        // carga WAV (UI thread, best-effort)
        match hound::WavReader::open(path) {
            Ok(mut r) => {
                let spec = r.spec();
                let channels = spec.channels.max(1);
                let sr = spec.sample_rate.max(1);
                let data: Vec<f32> = match spec.sample_format {
                    hound::SampleFormat::Float => {
                        r.samples::<f32>().filter_map(|s| s.ok()).collect()
                    }
                    hound::SampleFormat::Int => {
                        let bits = spec.bits_per_sample.max(1) as f32;
                        let scale = (2.0f32.powi(bits as i32 - 1)).max(1.0);
                        r.samples::<i32>()
                            .filter_map(|s| s.ok())
                            .map(|s| s as f32 / scale)
                            .collect()
                    }
                };
                if data.is_empty() {
                    self.msg = "WAV vacío".into();
                } else {
                    let peaks = compute_peaks(&data, channels as usize, 1024);
                    self.path_data = Some(Arc::new(lanzadera_engine::shared::SampleData {
                        data,
                        channels: channels as u8,
                        sample_rate: sr,
                        peaks,
                    }));
                }
            }
            Err(e) => {
                self.msg = format!("No se pudo abrir WAV: {e}");
            }
        }
    }

    pub fn take_overlay_edit(&mut self) -> Option<SampleOverlayEdit> {
        self.overlay_edit.take()
    }

    pub fn sync_path(&mut self, path: &str) {
        if self.path_target.as_deref() == Some(path) {
            // Ya cargado o ya intentado (evita reintentar lectura de disco en cada frame).
            return;
        }
        // Carga para vista embebida (no fuerza ventana flotante).
        let was_open = self.open;
        self.open_for_path(path);
        self.open = was_open;
    }

    pub fn show_embedded(&mut self, ui: &mut egui::Ui, shared: &SessionShared) {
        self.render(ui, shared);
    }

    fn render(&mut self, ui: &mut egui::Ui, shared: &SessionShared) {
        let is_launcher = self.target.is_some();
        if !is_launcher && self.path_target.is_none() {
            ui.label("Selecciona un clip de audio para ver su muestra.");
            return;
        }
        let mut op: Option<SampleOp> = None;
        // (offset en segundos, barras opcionales) pedidos por los botones de loop.
        let mut loop_cmd: Option<(f32, Option<u8>)> = None;
        let (sd, t, s, tempo, lstart, lbars) = if let Some((t, s)) = self.target {
            let Some(sd) = shared.samples.load(t, s) else {
                ui.label("Este clip no tiene audio cargado. Carga un WAV o graba una toma.");
                return;
            };
            let (tempo, lstart, lbars) = {
                let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
                let tempo = st.tempo.max(20.0);
                let (ls, lb) = st
                    .tracks
                    .get(t)
                    .and_then(|tr| tr.clips.get(s))
                    .and_then(|c| c.as_ref())
                    .map(|c| (c.loop_start_sec, c.loop_bars.max(1)))
                    .unwrap_or((0.0, 1));
                (tempo, ls, lb)
            };
            (sd, t, s, tempo, lstart, lbars)
        } else {
            let Some(sd) = self.path_data.clone() else {
                ui.label(if self.msg.is_empty() {
                    "No hay muestra cargada."
                } else {
                    &self.msg
                });
                return;
            };
            let tempo = shared
                .state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .tempo
                .max(20.0);
            (sd, usize::MAX, usize::MAX, tempo, 0.0f32, 1u8)
        };
        let ch = sd.channels.max(1) as usize;
        let frames = sd.data.len() / ch;
        if frames == 0 {
            ui.label("Muestra vacia.");
            return;
        }
        let secs = frames as f64 / sd.sample_rate.max(1) as f64;
        let bar_secs = 240.0 / tempo;
        let loop_secs = lbars as f64 * bar_secs;
        ui.horizontal(|ui| {
            if is_launcher {
                ui.label(
                    egui::RichText::new(format!("Pista {} · Escena {}", t + 1, s + 1))
                        .strong()
                        .color(T.accent_gold),
                );
            } else if let Some(p) = &self.path_target {
                ui.label(
                    egui::RichText::new(p.rsplit('/').next().unwrap_or(p))
                        .strong()
                        .color(T.accent_gold),
                );
            }
            ui.label(
                egui::RichText::new(format!("{:.2} s · {} ch · {} Hz", secs, ch, sd.sample_rate))
                    .size(11.0)
                    .color(T.text_dim),
            );
            if is_launcher {
                ui.label(
                    egui::RichText::new(format!(
                        "Loop: empieza en {:.2} s · {} comp. ({:.2} s)",
                        lstart, lbars, loop_secs
                    ))
                    .size(11.0)
                    .color(T.text_dim),
                );
            } else {
                ui.label(
                    egui::RichText::new(
                        "Vista de muestra (Arranger): ajusta offset/gain/fades/loop abajo.",
                    )
                    .size(10.0)
                    .color(T.text_dim),
                );
            }
        });
        ui.separator();
        // Fila 1: zoom + gain + operaciones globales.
        ui.horizontal_wrapped(|ui| {
            ui.label("Zoom");
            ui.add_sized(
                vec2(120.0, 20.0),
                egui::Slider::new(&mut self.zoom, 1.0..=64.0)
                    .logarithmic(true)
                    .show_value(false),
            );
            if ui.button("Ver todo").clicked() {
                self.zoom = 1.0;
                self.scroll = 0.0;
            }
            if is_launcher {
                ui.separator();
                ui.label("Gain");
                ui.add_sized(
                    vec2(150.0, 20.0),
                    egui::Slider::new(&mut self.gain_db, -24.0..=24.0).suffix(" dB"),
                );
                if ui
                    .button("Aplicar")
                    .on_hover_text("Escribe un WAV nuevo y recarga el clip")
                    .clicked()
                {
                    op = Some(SampleOp::Gain((10.0f32).powf(self.gain_db / 20.0)));
                }
                if ui
                    .button("Normalizar archivo")
                    .on_hover_text("Destructivo: reescribe el WAV con pico a 0.99 (no cambia la ganancia del clip).")
                    .clicked()
                {
                    op = Some(SampleOp::Normalize);
                }
                if ui.button("Reversa").clicked() {
                    op = Some(SampleOp::Reverse);
                }
            }
        });
        // Fila 2: operaciones sobre la selección + región de loop.
        let sel_range = self
            .sel
            .map(|(s0, s1)| (s0.min(s1), s0.max(s1)))
            .filter(|(lo, hi)| hi - lo > 0.001);
        ui.horizontal_wrapped(|ui| {
                    ui.label("Selección:");
                    match sel_range {
                        Some((lo, hi)) => {
                            let total = secs as f32;
                            let mut start_sec = (lo * total).clamp(0.0, total);
                            let mut end_sec = (hi * total).clamp(0.0, total);
                            ui.label(egui::RichText::new(format!("{:.3} → {:.3} s", start_sec, end_sec))
                                .size(10.0).color(T.text_dim));
                            let start_changed = ui.add(egui::DragValue::new(&mut start_sec)
                                .range(0.0..=total).speed(0.001).suffix(" s").prefix("inicio ")).changed();
                            let end_changed = ui.add(egui::DragValue::new(&mut end_sec)
                                .range(0.0..=total).speed(0.001).suffix(" s").prefix("fin ")).changed();
                            if start_changed || end_changed {
                                let next_lo = (start_sec / total.max(0.0001)).clamp(0.0, 1.0);
                                let next_hi = (end_sec / total.max(0.0001)).clamp(0.0, 1.0);
                                self.sel = Some((next_lo, next_hi));
                            }
                            if is_launcher {
                                if ui.button("Silenciar").clicked() { op = Some(SampleOp::Silence(lo, hi)); }
                                if ui.button("Fade in").clicked() { op = Some(SampleOp::FadeIn(lo, hi)); }
                                if ui.button("Fade out").clicked() { op = Some(SampleOp::FadeOut(lo, hi)); }
                                if ui.button("Reversa sel.").clicked() { op = Some(SampleOp::ReverseRange(lo, hi)); }
                                if ui.button("✂ Recortar")
                                    .on_hover_text("El archivo queda solo con la selección; el loop se reajusta y el offset vuelve a 0")
                                    .clicked()
                                {
                                    op = Some(SampleOp::Trim(lo, hi));
                                    self.sel = None;
                                }
                            }
                            if is_launcher {
                                ui.separator();
                                if ui.button("Inicio loop = sel.")
                                    .on_hover_text("El loop empieza donde empieza la selección: loop parcial dentro del archivo")
                                    .clicked()
                                {
                                    loop_cmd = Some((lo * secs as f32, None));
                                }
                                if ui.button("Loop = selección")
                                    .on_hover_text("Offset y longitud del loop = selección (longitud redondeada a compases)")
                                    .clicked()
                                {
                                    let sel_secs = (hi - lo) as f64 * secs;
                                    let bars = ((sel_secs / bar_secs).round().max(1.0) as i64).clamp(1, 255) as u8;
                                    loop_cmd = Some((lo * secs as f32, Some(bars)));
                                }
                            }
                        }
                        None => {
                            ui.label(egui::RichText::new("arrastra sobre la onda para seleccionar")
                                .size(10.0).color(T.text_dim));
                        }
                    }
                    if ui.button("Todo").on_hover_text("Selecciona todo el audio").clicked() {
                        self.sel = Some((0.0, 1.0));
                    }
                    if sel_range.is_some() && ui.button("Limpiar").on_hover_text("Limpia la selección").clicked() {
                        self.sel = None;
                    }
                    if is_launcher && lstart > 0.0 {
                        if ui.button("Offset 0").on_hover_text("El loop vuelve al principio del archivo").clicked() {
                            loop_cmd = Some((0.0, None));
                        }
                    }
                });
        ui.add_space(4.0);

        // ── Onda ──
        let zoom = self.zoom.clamp(1.0, 64.0);
        let span = 1.0 / zoom;
        self.scroll = self.scroll.clamp(0.0, (1.0 - span).max(0.0));
        let a = self.scroll;
        let b = (a + span).min(1.0);
        let w = ui.available_width().max(80.0);
        let (rect, resp) = ui.allocate_exact_size(vec2(w, 210.0), Sense::click_and_drag());
        if resp.hovered() {
            let (dy, dx, ctrl) = ui.input(|i| {
                (
                    i.raw_scroll_delta.y,
                    i.raw_scroll_delta.x,
                    i.modifiers.ctrl || i.modifiers.command,
                )
            });
            if ctrl && dy.abs() > 0.5 {
                let px = resp
                    .hover_pos()
                    .map(|p| ((p.x - rect.left()) / rect.width()).clamp(0.0, 1.0))
                    .unwrap_or(0.5);
                let focus = a + px * span;
                let nz = (zoom * (1.0 + dy * 0.002)).clamp(1.0, 64.0);
                let nspan = 1.0 / nz;
                self.zoom = nz;
                self.scroll = (focus - px * nspan).clamp(0.0, (1.0 - nspan).max(0.0));
            } else if !ctrl && zoom > 1.01 {
                // Rueda desplaza horizontalmente cuando hay zoom (no roba scroll vertical del panel).
                let delta = if dx.abs() > 0.5 { dx } else { dy };
                if delta.abs() > 0.5 {
                    self.scroll =
                        (self.scroll - delta * 0.0015 * span).clamp(0.0, (1.0 - span).max(0.0));
                }
            }
        }
        let frac = |x: f32| {
            (a + ((x - rect.left()) / rect.width()).clamp(0.0, 1.0) * span).clamp(0.0, 1.0)
        };
        let to_x = |f: f32| rect.left() + ((f - a) / span).clamp(0.0, 1.0) * rect.width();
        let mut started_overlay_drag = false;
        if resp.drag_started() {
            if let (Some(p), Some(ov)) = (resp.interact_pointer_pos(), self.overlay) {
                let cs = (ov.content_offset_sec as f64 / secs).clamp(0.0, 1.0) as f32;
                let ce = ((ov.content_offset_sec + ov.clip_len_sec.max(0.001)) as f64 / secs)
                    .clamp(0.0, 1.0) as f32;
                let ls = ((ov.content_offset_sec + ov.loop_start_sec) as f64 / secs).clamp(0.0, 1.0)
                    as f32;
                let le = ((ov.content_offset_sec + ov.loop_start_sec + ov.loop_len_sec.max(0.001))
                    as f64
                    / secs)
                    .clamp(0.0, 1.0) as f32;
                let fi = ((ov.content_offset_sec + ov.fade_in_sec.max(0.0)) as f64 / secs)
                    .clamp(0.0, 1.0) as f32;
                let fo = (((ov.content_offset_sec + ov.clip_len_sec.max(0.001)
                    - ov.fade_out_sec.max(0.0))
                .max(ov.content_offset_sec)) as f64
                    / secs)
                    .clamp(0.0, 1.0) as f32;
                let candidates: [(OverlayDragKind, f32); 5] = [
                    (OverlayDragKind::ContentStart, to_x(cs)),
                    (OverlayDragKind::LoopStart, to_x(ls)),
                    (OverlayDragKind::LoopEnd, to_x(le)),
                    (OverlayDragKind::FadeIn, to_x(fi)),
                    (OverlayDragKind::FadeOut, to_x(fo)),
                ];
                if let Some((kind, _)) = candidates
                    .into_iter()
                    .filter(|(_, x)| {
                        (p.x - *x).abs() <= 6.0 && p.y >= rect.top() && p.y <= rect.bottom()
                    })
                    .min_by(|a, b| {
                        (p.x - a.1)
                            .abs()
                            .partial_cmp(&(p.x - b.1).abs())
                            .unwrap_or(std::cmp::Ordering::Equal)
                    })
                {
                    self.drag_overlay = Some((kind, frac(p.x)));
                    started_overlay_drag = true;
                }
            }
            if !started_overlay_drag {
                if let Some(p) = resp.interact_pointer_pos() {
                    let f = frac(p.x);
                    self.sel = Some((f, f));
                }
            }
        }
        if resp.dragged() {
            if let Some((kind, _)) = self.drag_overlay {
                if let (Some(p), Some(ov)) = (resp.interact_pointer_pos(), self.overlay) {
                    let f = frac(p.x);
                    let sec_at = (f as f64 * secs).max(0.0) as f32;
                    let mut edit = self.overlay_edit.unwrap_or_default();
                    match kind {
                        OverlayDragKind::ContentStart => {
                            edit.content_offset_sec = Some(sec_at);
                        }
                        OverlayDragKind::LoopStart => {
                            let rel = (sec_at - ov.content_offset_sec).max(0.0);
                            edit.loop_start_sec = Some(rel);
                        }
                        OverlayDragKind::LoopEnd => {
                            let rel_end = (sec_at - ov.content_offset_sec).max(0.0);
                            edit.loop_len_sec = Some((rel_end - ov.loop_start_sec).max(0.001));
                        }
                        OverlayDragKind::FadeIn => {
                            let rel = (sec_at - ov.content_offset_sec).max(0.0);
                            edit.fade_in_sec = Some(rel.min(ov.clip_len_sec.max(0.0)));
                        }
                        OverlayDragKind::FadeOut => {
                            let end = ov.content_offset_sec + ov.clip_len_sec.max(0.0);
                            let rel = (end - sec_at).max(0.0);
                            edit.fade_out_sec = Some(rel.min(ov.clip_len_sec.max(0.0)));
                        }
                    }
                    self.overlay_edit = Some(edit);
                    self.drag_overlay = Some((kind, f));
                }
            } else if let (Some(p), Some((s0, _))) = (resp.interact_pointer_pos(), self.sel) {
                let f = frac(p.x);
                self.sel = Some((s0, f));
            }
        }
        if resp.drag_stopped() {
            self.drag_overlay = None;
        }
        if resp.double_clicked() {
            self.sel = None;
        }

        let f0 = ((a * frames as f32) as usize).min(frames - 1);
        let f1 = (((b * frames as f32) as usize).max(f0 + 1)).min(frames);
        let cols = (rect.width() as usize).clamp(1, 2048);
        let peaks = waveform::overview_from_samples(&sd.data[f0 * ch..f1 * ch], ch, cols);
        // Playhead real, mapeado al offset del loop (solo clips de launcher).
        let head = if is_launcher && t < lanzadera_core::MAX_TRACKS {
            let lt = (lbars as u32 * lanzadera_core::TICKS_PER_BAR as u32).max(1);
            if shared.rt.active_scene(t) == Some(s as u8) {
                let p = shared.rt.playhead(t) as f32 / lt as f32;
                let file_pos = lstart as f64 + p as f64 * loop_secs;
                let fr = (file_pos / secs).clamp(0.0, 1.0) as f32;
                if fr >= a && fr <= b {
                    Some((fr - a) / span)
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };
        let p = ui.painter_at(rect);
        waveform::paint(&p, rect, &peaks, head, &waveform::WaveStyle::default());
        // Región del loop sombreada (offset + compases). Solo en modo clip launcher.
        if is_launcher {
            let ls_f = (lstart as f64 / secs).clamp(0.0, 1.0) as f32;
            let le_f = ((lstart as f64 + loop_secs) / secs).clamp(0.0, 1.0) as f32;
            if le_f > a && ls_f < b {
                let x0 = rect.left() + ((ls_f - a) / span).clamp(0.0, 1.0) * rect.width();
                let x1 = rect.left() + ((le_f - a) / span).clamp(0.0, 1.0) * rect.width();
                if x1 > x0 {
                    p.rect_filled(
                        Rect::from_min_max(pos2(x0, rect.top()), pos2(x1, rect.bottom())),
                        0.0,
                        Color32::from_rgba_unmultiplied(230, 190, 80, 26),
                    );
                    p.line_segment(
                        [pos2(x0, rect.top()), pos2(x0, rect.bottom())],
                        Stroke::new(1.5, T.accent_gold),
                    );
                    p.line_segment(
                        [pos2(x1, rect.top()), pos2(x1, rect.bottom())],
                        Stroke::new(1.0, T.accent_gold),
                    );
                }
            }
        }
        // Overlay de arranger: offset/contenido audible, loop y fades.
        if let Some(ov) = self.overlay {
            let content_start = (ov.content_offset_sec as f64 / secs).clamp(0.0, 1.0) as f32;
            let content_end = ((ov.content_offset_sec + ov.clip_len_sec.max(0.001)) as f64 / secs)
                .clamp(0.0, 1.0) as f32;
            if content_end > a && content_start < b {
                let x0 = rect.left() + ((content_start - a) / span).clamp(0.0, 1.0) * rect.width();
                let x1 = rect.left() + ((content_end - a) / span).clamp(0.0, 1.0) * rect.width();
                // Región audible del clip
                p.rect_filled(
                    Rect::from_min_max(pos2(x0, rect.top()), pos2(x1, rect.bottom())),
                    0.0,
                    Color32::from_rgba_unmultiplied(90, 160, 255, 18),
                );
                p.line_segment(
                    [pos2(x0, rect.top()), pos2(x0, rect.bottom())],
                    Stroke::new(1.5, Color32::from_rgb(120, 190, 255)),
                );
                p.line_segment(
                    [pos2(x1, rect.top()), pos2(x1, rect.bottom())],
                    Stroke::new(1.0, Color32::from_rgb(120, 190, 255)),
                );
                p.text(
                    pos2(x0 + 3.0, rect.top() + 2.0),
                    egui::Align2::LEFT_TOP,
                    "Inicio",
                    egui::FontId::proportional(9.0),
                    Color32::from_rgb(150, 210, 255),
                );

                // Loop dentro del contenido
                if ov.loop_enabled && ov.loop_len_sec > 0.0 {
                    let ls = ((ov.content_offset_sec + ov.loop_start_sec) as f64 / secs)
                        .clamp(0.0, 1.0) as f32;
                    let le = ((ov.content_offset_sec + ov.loop_start_sec + ov.loop_len_sec) as f64
                        / secs)
                        .clamp(0.0, 1.0) as f32;
                    let lx0 = rect.left() + ((ls - a) / span).clamp(0.0, 1.0) * rect.width();
                    let lx1 = rect.left() + ((le - a) / span).clamp(0.0, 1.0) * rect.width();
                    if lx1 > lx0 {
                        p.rect_filled(
                            Rect::from_min_max(
                                pos2(lx0, rect.top() + 14.0),
                                pos2(lx1, rect.bottom() - 14.0),
                            ),
                            0.0,
                            Color32::from_rgba_unmultiplied(230, 190, 80, 24),
                        );
                        p.line_segment(
                            [
                                pos2(lx0, rect.top() + 14.0),
                                pos2(lx0, rect.bottom() - 14.0),
                            ],
                            Stroke::new(1.5, T.accent_gold),
                        );
                        p.line_segment(
                            [
                                pos2(lx1, rect.top() + 14.0),
                                pos2(lx1, rect.bottom() - 14.0),
                            ],
                            Stroke::new(1.0, T.accent_gold),
                        );
                        p.text(
                            pos2(lx0 + 3.0, rect.top() + 14.0),
                            egui::Align2::LEFT_TOP,
                            "Loop",
                            egui::FontId::proportional(9.0),
                            T.accent_gold,
                        );
                    }
                }

                // Fades
                let fi = ov.fade_in_sec.max(0.0) as f64;
                let fo = ov.fade_out_sec.max(0.0) as f64;
                if fi > 0.0 {
                    let fx = ((content_start as f64 * secs + fi) / secs).clamp(0.0, 1.0) as f32;
                    let fxp = rect.left() + ((fx - a) / span).clamp(0.0, 1.0) * rect.width();
                    p.line_segment(
                        [pos2(x0, rect.bottom()), pos2(fxp, rect.top() + 8.0)],
                        Stroke::new(1.5, Color32::from_rgb(120, 220, 160)),
                    );
                    p.text(
                        pos2(x0 + 2.0, rect.bottom() - 2.0),
                        egui::Align2::LEFT_BOTTOM,
                        "Fade in",
                        egui::FontId::proportional(9.0),
                        Color32::from_rgb(120, 220, 160),
                    );
                }
                if fo > 0.0 {
                    let fx = ((content_end as f64 * secs - fo) / secs).clamp(0.0, 1.0) as f32;
                    let fxp = rect.left() + ((fx - a) / span).clamp(0.0, 1.0) * rect.width();
                    p.line_segment(
                        [pos2(x1, rect.bottom()), pos2(fxp, rect.top() + 8.0)],
                        Stroke::new(1.5, Color32::from_rgb(220, 150, 120)),
                    );
                    p.text(
                        pos2(x1 - 2.0, rect.bottom() - 2.0),
                        egui::Align2::RIGHT_BOTTOM,
                        "Fade out",
                        egui::FontId::proportional(9.0),
                        Color32::from_rgb(220, 150, 120),
                    );
                }
            }
        }
        // Selección.
        if let Some((s0, s1)) = self.sel {
            let lo = s0.min(s1);
            let hi = s0.max(s1);
            let x0 = rect.left() + ((lo - a) / span).clamp(0.0, 1.0) * rect.width();
            let x1 = rect.left() + ((hi - a) / span).clamp(0.0, 1.0) * rect.width();
            if x1 > x0 {
                p.rect_filled(
                    Rect::from_min_max(pos2(x0, rect.top()), pos2(x1, rect.bottom())),
                    0.0,
                    Color32::from_rgba_unmultiplied(120, 190, 255, 45),
                );
            }
        }
        // Regla de tiempo.
        for k in 0..=8 {
            let f = a + (b - a) * k as f32 / 8.0;
            let x = rect.left() + rect.width() * k as f32 / 8.0;
            p.line_segment(
                [pos2(x, rect.bottom() - 6.0), pos2(x, rect.bottom())],
                Stroke::new(1.0, T.text_dim),
            );
            p.text(
                pos2(x + 2.0, rect.bottom() - 7.0),
                egui::Align2::LEFT_BOTTOM,
                format!("{:.2}s", f * secs as f32),
                egui::FontId::proportional(9.0),
                T.text_dim,
            );
        }
        if zoom > 1.01 {
            ui.add(
                egui::Slider::new(&mut self.scroll, 0.0..=(1.0 - span).max(0.001))
                    .show_value(false),
            );
        }
        // Zona de estado con altura reservada (evita redimensionado del dock al hover/selección).
        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width(), 18.0),
            egui::Layout::top_down(egui::Align::LEFT),
            |ui| {
                if let Some((s0, s1)) = self.sel {
                    let lo = s0.min(s1) * secs as f32;
                    let hi = s0.max(s1) * secs as f32;
                    ui.label(
                        egui::RichText::new(format!(
                            "Selección: {:.3} s → {:.3} s  ({:.3} s) · doble clic la limpia",
                            lo,
                            hi,
                            hi - lo
                        ))
                        .size(10.0)
                        .color(T.text_dim),
                    );
                } else if !self.msg.is_empty() {
                    ui.label(egui::RichText::new(&self.msg).size(10.0).color(T.accent));
                }
            },
        );
        if is_launcher {
            let (t, s) = self.target.unwrap_or((usize::MAX, usize::MAX));
            if let Some((start, bars)) = loop_cmd {
                shared.edit(|st| {
                    if let Some(Some(c)) = st.tracks.get_mut(t).and_then(|tr| tr.clips.get_mut(s)) {
                        c.loop_start_sec = start;
                        if let Some(b) = bars {
                            c.loop_bars = b;
                        }
                    }
                });
                self.msg = match bars {
                    Some(b) => format!("Loop: empieza en {:.2} s · {} compases", start, b),
                    None => format!("Inicio del loop: {:.2} s", start),
                };
            }
            if let Some(o) = op {
                self.msg = match lanzadera_engine::sample_edit::apply(shared, t, s, o) {
                    Ok(m) => format!("Aplicado: {}", m),
                    Err(e) => format!("⚠ {}", e),
                };
            }
        } else if op.is_some() || loop_cmd.is_some() {
            self.msg = "Edición destructiva disponible en clips de Clip Launch (por ahora).".into();
        }
    }

    pub fn show(&mut self, ctx: &egui::Context, shared: &SessionShared) {
        if !self.open {
            return;
        }
        let is_launcher = self.target.is_some();
        if !is_launcher && self.path_target.is_none() {
            return;
        }
        let mut open = true;
        let title = if let Some(p) = &self.path_target {
            format!("Editor de muestra — {}", p.rsplit('/').next().unwrap_or(p))
        } else {
            "Editor de muestra".to_string()
        };
        egui::Window::new(title)
            .open(&mut open)
            .default_size([920.0, 480.0])
            .min_size([540.0, 300.0])
            .resizable(true)
            .show(ctx, |ui| {
                self.render(ui, shared);
            });
        self.open = open;
    }
}
