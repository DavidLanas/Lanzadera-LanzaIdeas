// SPDX-License-Identifier: AGPL-3.0-or-later
//! Ventana del EQ Avanzado.
use crate::theme::theme;
use egui::{pos2, vec2, Color32, Rect, Sense, Stroke};
use lanzadera_core::eq_pro::{fit, response_db, Band, Place, ProEq, Shape, BANDS};
use lanzadera_engine::shared::SessionShared;

const DB: f32 = 30.0;
const N: usize = 48;
const SECONDS: f64 = 4.0;

fn point(i: usize) -> f32 { 20.0 * 1000f32.powf(i as f32 / (N - 1) as f32) }

/// Potencia media del analizador en 48 puntos logarítmicos.
fn spectrum(shared: &SessionShared) -> Vec<f32> {
    let mut re = [0.0f32; 2048];
    let mut im = [0.0f32; 2048];
    let sr = shared.rt.eq_snapshot(&mut re).max(8000) as f32;
    for (i, v) in re.iter_mut().enumerate() {
        *v *= 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / 2047.0).cos();
    }
    crate::view::spectrum::fft_in_place(&mut re, &mut im);
    (0..N).map(|i| {
        let bin = |f: f32| ((f * 2048.0 / sr) as usize).clamp(1, 1023);
        let (a, b) = (bin(point(i) * 0.93), bin(point(i) * 1.075));
        (a..=b).map(|k| re[k] * re[k] + im[k] * im[k]).sum::<f32>() / (b - a + 1) as f32
    }).collect()
}

fn add(eq: &mut ProEq, bands: Vec<Band>) {
    let mut free = eq.bands.iter_mut().filter(|b| !b.used);
    for band in bands {
        if let Some(slot) = free.next() { *slot = band; }
    }
}

/// EQ Match: capturar referencia en una pista y luego igualar otra.
fn matching(ui: &mut egui::Ui, shared: &SessionShared, eq: &mut ProEq, sr: f32) {
    let (cap_id, ref_id) = (egui::Id::new("eq_cap"), egui::Id::new("eq_ref"));
    // (es referencia, suma, muestras, fin)
    let mut cap: Option<(bool, Vec<f32>, u32, f64)> = ui.data(|d| d.get_temp(cap_id));
    let reference: Option<Vec<f32>> = ui.data(|d| d.get_temp(ref_id));
    let now = ui.input(|i| i.time);
    let start = |is_ref| Some((is_ref, vec![0.0; N], 0, now + SECONDS));
    ui.horizontal(|ui| {
        ui.label("EQ Match");
        if ui.add_enabled(cap.is_none(), egui::Button::new("Capturar referencia")).clicked() { cap = start(true); }
        let ready = cap.is_none() && reference.is_some();
        if ui.add_enabled(ready, egui::Button::new("Igualar a referencia")).clicked() { cap = start(false); }
        if let Some(c) = &cap { ui.label(format!("Escuchando… {:.0} s", (c.3 - now).max(0.0))); }
    });
    if let Some((is_ref, sum, count, end)) = &mut cap {
        for (s, v) in sum.iter_mut().zip(spectrum(shared)) { *s += v; }
        *count += 1;
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
        if now >= *end {
            let db: Vec<f32> = sum.iter().map(|s| 10.0 * (s / *count as f32).max(1e-12).log10()).collect();
            if *is_ref {
                ui.data_mut(|d| d.insert_temp(ref_id, db));
            } else if let Some(r) = &reference {
                // Solo se compara donde hay señal; el volumen global no cuenta.
                let top = db.iter().copied().fold(f32::MIN, f32::max);
                let diff: Vec<(f32, f32)> = (0..N).filter(|&i| db[i] > top - 60.0).map(|i| (point(i), r[i] - db[i])).collect();
                let mean = diff.iter().map(|p| p.1).sum::<f32>() / diff.len().max(1) as f32;
                let diff: Vec<_> = diff.iter().map(|p| (p.0, (p.1 - mean).clamp(-12.0, 12.0))).collect();
                if top > -60.0 { add(eq, fit(&diff, sr, 8)); }
            }
            cap = None;
        }
    }
    ui.data_mut(|d| match cap {
        Some(c) => d.insert_temp(cap_id, c),
        None => d.remove::<(bool, Vec<f32>, u32, f64)>(cap_id),
    });
}

fn x_of(f: f32, r: Rect) -> f32 { r.left() + r.width() * (f / 20.0).ln() / 1000f32.ln() }
fn f_of(x: f32, r: Rect) -> f32 { 20.0 * 1000f32.powf(((x - r.left()) / r.width()).clamp(0.0, 1.0)) }
fn y_of(db: f32, r: Rect) -> f32 { r.center().y - db / DB * r.height() * 0.5 }
fn db_of(y: f32, r: Rect) -> f32 { ((r.center().y - y) / (r.height() * 0.5) * DB).clamp(-DB, DB) }

/// Valor de `open` para el bus Groove.
pub const GROOVE: u64 = u64::MAX;

/// `open` guarda el id de la pista, así sobrevive a borrar o mover pistas.
pub fn show(ctx: &egui::Context, shared: &SessionShared, open: &mut Option<u64>) {
    let Some(id) = *open else { return };
    let found = {
        let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
        if id == GROOVE {
            Some((None, st.groove_eq_pro))
        } else {
            st.tracks.iter().position(|t| t.id == id).map(|i| (Some(i), st.tracks[i].eq_pro))
        }
    };
    let Some((track, mut eq)) = found else { *open = None; return };
    let t = track.unwrap_or(lanzadera_engine::clap_gui::GROOVE_BUS);
    let title = track.map_or("EQ Avanzado · Groove".to_string(), |i| format!("EQ Avanzado · Pista {}", i + 1));
    let before = eq;
    let mut visible = true;
    egui::Window::new(title)
        .id(egui::Id::new("eq_pro_window"))
        .open(&mut visible)
        .default_width(760.0)
        .resizable(true)
        .show(ctx, |ui| body(ui, shared, t, &mut eq));
    if eq != before {
        shared.edit(|st| match track {
            None => st.groove_eq_pro = eq,
            Some(i) => if let Some(tr) = st.tracks.get_mut(i) { tr.eq_pro = eq },
        });
    }
    if !visible { *open = None; }
}

fn body(ui: &mut egui::Ui, shared: &SessionShared, t: usize, eq: &mut ProEq) {
    let sel_id = egui::Id::new(("eq_pro_sel", t));
    let mut sel: usize = ui.data(|d| d.get_temp(sel_id)).unwrap_or(0);
    let size = vec2(ui.available_width().max(520.0), 320.0);
    let (r, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let p = ui.painter_at(r);
    p.rect_filled(r, 4.0, theme().fader_track);
    shared.rt.set_eq_tap(t);
    crate::eq_view::paint_live_spectrum(ui, r, &shared.rt, sel_id.with("spectrum"));
    let grid = Stroke::new(1.0, Color32::from_white_alpha(18));
    let font = egui::FontId::proportional(10.0);
    for (f, name) in [(50.0, "50"), (100.0, "100"), (500.0, "500"), (1000.0, "1k"), (5000.0, "5k"), (10000.0, "10k")] {
        let x = x_of(f, r);
        p.line_segment([pos2(x, r.top()), pos2(x, r.bottom())], grid);
        p.text(pos2(x, r.bottom() - 2.0), egui::Align2::CENTER_BOTTOM, name, font.clone(), theme().text_dim);
    }
    for db in [-24.0, -12.0, 0.0, 12.0, 24.0] {
        let y = y_of(db, r);
        p.line_segment([pos2(r.left(), y), pos2(r.right(), y)], grid);
        p.text(pos2(r.left() + 3.0, y), egui::Align2::LEFT_BOTTOM, format!("{db:+.0}"), font.clone(), theme().text_dim);
    }

    // Curva total. La frecuencia de muestreo es la del motor.
    let mut tmp = [0.0f32; 1];
    let sr = shared.rt.eq_snapshot(&mut tmp) as f32;
    // Blanca: bandas Stereo. Cada canal con bandas propias añade su curva.
    for place in Place::ALL {
        let own = |b: &&Band| b.used && b.on && (b.place == Place::Stereo || b.place == place);
        if place != Place::Stereo && !eq.bands.iter().any(|b| own(&b) && b.place == place) {
            continue;
        }
        let curve: Vec<_> = (0..=r.width() as usize / 2).map(|i| {
            let x = r.left() + i as f32 * 2.0;
            let db: f32 = eq.bands.iter().filter(own).map(|b| response_db(b, sr, f_of(x, r))).sum();
            pos2(x, y_of(db + eq.output_db, r))
        }).collect();
        let (col, width) = match place {
            Place::Stereo => (theme().knob_arc, 2.0),
            Place::Left => (Color32::from_rgb(230, 120, 120), 1.2),
            Place::Right => (Color32::from_rgb(120, 200, 130), 1.2),
            Place::Mid => (Color32::from_rgb(230, 190, 90), 1.2),
            Place::Side => (Color32::from_rgb(170, 140, 230), 1.2),
        };
        p.add(egui::Shape::line(curve, Stroke::new(width, col)));
    }

    // Verde: respuesta con la reducción dinámica de este instante.
    if eq.on && eq.bands.iter().any(|b| b.used && b.on && b.is_dynamic()) {
        let now: Vec<Band> = eq.bands.iter().enumerate().filter(|(_, b)| b.used && b.on).map(|(i, b)| {
            let extra = if b.is_dynamic() { lanzadera_engine::eq::live_offset(i) } else { 0.0 };
            Band { gain: (b.gain + extra).clamp(-30.0, 30.0), ..*b }
        }).collect();
        let curve: Vec<_> = (0..=r.width() as usize / 2).map(|i| {
            let x = r.left() + i as f32 * 2.0;
            let db: f32 = now.iter().map(|b| response_db(b, sr, f_of(x, r))).sum();
            pos2(x, y_of(db + eq.output_db, r))
        }).collect();
        p.add(egui::Shape::line(curve, Stroke::new(1.5, Color32::from_rgb(90, 230, 140))));
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
    }

    let node = |b: &Band| pos2(x_of(b.freq, r), y_of(if b.shape.has_gain() { b.gain } else { 0.0 }, r));
    let hit = |bands: &[Band; BANDS], at: egui::Pos2| {
        (0..BANDS).filter(|&i| bands[i].used && node(&bands[i]).distance(at) < 12.0).last()
    };
    let sketch_id = sel_id.with("sketch");
    let mut sketching: bool = ui.data(|d| d.get_temp(sketch_id)).unwrap_or(false);
    let pointer = resp.interact_pointer_pos().or(resp.hover_pos()).filter(|_| !sketching);
    if sketching {
        let line_id = sketch_id.with("line");
        let mut line: Vec<egui::Pos2> = ui.data(|d| d.get_temp(line_id)).unwrap_or_default();
        if let (true, Some(at)) = (resp.dragged(), resp.interact_pointer_pos()) { line.push(r.clamp(at)); }
        p.add(egui::Shape::line(line.clone(), Stroke::new(2.0, Color32::WHITE)));
        if resp.drag_stopped() && line.len() > 2 {
            line.sort_by(|a, b| a.x.total_cmp(&b.x));
            // Objetivo: lo dibujado menos lo que el EQ ya hace.
            let target: Vec<(f32, f32)> = (0..N).filter_map(|i| {
                let x = x_of(point(i), r);
                let w = line.windows(2).find(|w| w[0].x <= x && x <= w[1].x)?;
                let y = egui::lerp(w[0].y..=w[1].y, (x - w[0].x) / (w[1].x - w[0].x).max(0.001));
                let has: f32 = eq.bands.iter().filter(|b| b.used && b.on).map(|b| response_db(b, sr, point(i))).sum();
                Some((point(i), db_of(y, r) - eq.output_db - has))
            }).collect();
            add(eq, fit(&target, sr, 8));
            line.clear();
            sketching = false;
        }
        ui.data_mut(|d| d.insert_temp(line_id, line));
    }
    if let Some(at) = pointer {
        let under = hit(&eq.bands, at);
        if resp.double_clicked() {
            if let Some(i) = under {
                eq.bands[i].used = false;
            } else if let Some(i) = eq.bands.iter().position(|b| !b.used) {
                let freq = f_of(at.x, r);
                let shape = if freq < 40.0 { Shape::LowCut } else if freq > 12000.0 { Shape::HighShelf } else { Shape::Bell };
                eq.bands[i] = Band { used: true, shape, freq, gain: db_of(at.y, r), ..Band::default() };
                sel = i;
            }
        } else if resp.drag_started() || resp.clicked() {
            // Al arrastrar se usa el punto donde se pulsó, no el actual.
            let origin = ui.input(|i| i.pointer.press_origin()).unwrap_or(at);
            let picked = hit(&eq.bands, origin);
            ui.data_mut(|d| d.insert_temp(sel_id.with("drag"), picked.is_some()));
            if let Some(i) = picked { sel = i; }
        }
        if resp.dragged() && ui.data(|d| d.get_temp(sel_id.with("drag"))).unwrap_or(false) {
            ui.data_mut(|d| d.insert_temp(sketch_id, sketching));
    matching(ui, shared, eq, sr);
    let b = &mut eq.bands[sel];
            b.freq = f_of(at.x, r);
            if b.shape.has_gain() { b.gain = db_of(at.y, r); }
        }
        let scroll = ui.input(|i| i.smooth_scroll_delta.y);
        if resp.hovered() && scroll != 0.0 && eq.bands[sel].used {
            eq.bands[sel].q = (eq.bands[sel].q * (scroll * 0.004).exp()).clamp(0.025, 40.0);
            ui.input_mut(|i| i.smooth_scroll_delta = egui::Vec2::ZERO);
        }
    }
    for (i, b) in eq.bands.iter().enumerate().filter(|(_, b)| b.used) {
        let col = egui::ecolor::Hsva::new(i as f32 * 0.137 % 1.0, 0.65, if b.on { 0.95 } else { 0.35 }, 1.0);
        if b.is_dynamic() {
            let end = pos2(node(b).x, y_of(b.gain + b.range, r));
            p.line_segment([node(b), end], Stroke::new(2.0, col));
            p.circle_stroke(end, 3.0, Stroke::new(1.5, col));
        }
        p.circle_filled(node(b), 7.0, col);
        if i == sel { p.circle_stroke(node(b), 10.0, Stroke::new(1.5, Color32::WHITE)); }
        p.text(node(b), egui::Align2::CENTER_CENTER, i + 1, font.clone(), Color32::BLACK);
        let tag = match b.place { Place::Stereo => "", Place::Left => "L", Place::Right => "R", Place::Mid => "M", Place::Side => "S" };
        p.text(node(b) - vec2(0.0, 12.0), egui::Align2::CENTER_BOTTOM, tag, font.clone(), Color32::WHITE);
    }

    ui.horizontal(|ui| {
        ui.checkbox(&mut eq.on, "Activo");
        ui.toggle_value(&mut sketching, "Sketch");
        if t != lanzadera_engine::clap_gui::GROOVE_BUS {
            let name = |p: u8| ["Latencia cero", "Linear Low", "Linear Medium", "Linear High"][p.min(3) as usize];
            egui::ComboBox::from_id_source("eq_pro_phase").selected_text(name(eq.phase)).show_ui(ui, |ui| {
                for v in 0..4u8 {
                    let ms = lanzadera_engine::linear_eq::latency_of(v) as f32 * 1000.0 / sr.max(8000.0);
                    ui.selectable_value(&mut eq.phase, v, format!("{} ({ms:.0} ms)", name(v)));
                }
            });
        }
        ui.add(egui::DragValue::new(&mut eq.output_db).speed(0.1).range(-36.0..=36.0).prefix("Salida ").suffix(" dB"));
        ui.label("Doble clic: crear/borrar banda · arrastrar: frecuencia/ganancia · rueda: Q");
    });
    let b = &mut eq.bands[sel];
    if b.used {
        ui.horizontal(|ui| {
            ui.checkbox(&mut b.on, format!("Banda {}", sel + 1));
            egui::ComboBox::from_id_source("eq_pro_shape").selected_text(format!("{:?}", b.shape)).show_ui(ui, |ui| {
                for s in Shape::ALL { ui.selectable_value(&mut b.shape, s, format!("{s:?}")); }
            });
            egui::ComboBox::from_id_source("eq_pro_place").selected_text(format!("{:?}", b.place)).show_ui(ui, |ui| {
                for v in Place::ALL { ui.selectable_value(&mut b.place, v, format!("{v:?}")); }
            });
            ui.add(egui::DragValue::new(&mut b.freq).speed(5.0).range(10.0..=20000.0).suffix(" Hz"));
            if b.shape.has_gain() {
                ui.add(egui::DragValue::new(&mut b.gain).speed(0.1).range(-30.0..=30.0).suffix(" dB"));
            }
            ui.add(egui::DragValue::new(&mut b.q).speed(0.02).range(0.025..=40.0).prefix("Q "));
            if b.shape.is_cut() {
                ui.add(egui::Slider::new(&mut b.order, 1..=16).custom_formatter(|v, _| format!("{} dB/oct", v * 12.0)));
            }
            if ui.button("Borrar").clicked() { b.used = false; }
        });
        if b.shape.has_gain() {
            ui.horizontal_wrapped(|ui| {
                ui.label("Dinámica");
                let tracks = shared.state.lock().unwrap_or_else(|e| e.into_inner()).tracks.len();
                let name = |k: u8| if k == 0 { "Interno".to_string() } else { format!("Pista {k}") };
                egui::ComboBox::from_id_source("eq_pro_key").selected_text(name(b.key)).show_ui(ui, |ui| {
                    for k in 0..=tracks.min(255) as u8 { ui.selectable_value(&mut b.key, k, name(k)); }
                });
                ui.add(egui::DragValue::new(&mut b.range).speed(0.1).range(-30.0..=30.0).prefix("Range ").suffix(" dB"));
                ui.checkbox(&mut b.auto_thr, "Umbral auto");
                ui.add_enabled(!b.auto_thr, egui::DragValue::new(&mut b.threshold).speed(0.2).range(-90.0..=0.0).suffix(" dB"));
                ui.add(egui::Slider::new(&mut b.attack, 0.0..=1.0).show_value(false).text("Attack"));
                ui.add(egui::Slider::new(&mut b.release, 0.0..=1.0).show_value(false).text("Release"));
            });
        }
    }
    ui.data_mut(|d| d.insert_temp(sel_id, sel));
}
