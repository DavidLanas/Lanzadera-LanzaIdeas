// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! Editor nativo del sampler Rhodes integrado en Lanzadera.
//! Estilo panel analógico, controles arriba y teclado abajo.

use crate::theme::theme;
use egui::{self, Color32, FontId, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use lanzadera_core::sampler::{DelaySync, LayerMode, RhodesSamplerState};
use lanzadera_engine::shared::SessionShared;

const BG: Color32 = Color32::from_rgb(20, 18, 16);
const PLATE: Color32 = Color32::from_rgb(38, 35, 32);
const PLATE_EDGE: Color32 = Color32::from_rgb(78, 70, 60);
const CREAM: Color32 = Color32::from_rgb(228, 216, 188);
const DIM: Color32 = Color32::from_rgb(132, 123, 106);
const AMBER: Color32 = Color32::from_rgb(242, 160, 38);
const AMBER_DIM: Color32 = Color32::from_rgb(110, 76, 24);
const LCD_BG: Color32 = Color32::from_rgb(16, 18, 14);
const TRACK: Color32 = Color32::from_rgb(58, 53, 46);

fn clamp01(v: f32) -> f32 { v.clamp(0.0, 1.0) }

fn draw_plate(ui: &mut egui::Ui, rect: Rect) {
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 8.0, PLATE);
    p.rect_stroke(rect, 8.0, Stroke::new(1.0, PLATE_EDGE));
    for (dx, dy) in [(10.0, 10.0), (rect.width()-10.0, 10.0), (10.0, rect.height()-10.0), (rect.width()-10.0, rect.height()-10.0)] {
        let c = rect.min + Vec2::new(dx, dy);
        p.circle_filled(c, 3.0, Color32::from_rgb(90, 82, 72));
        p.circle_stroke(c, 3.0, Stroke::new(1.0, Color32::from_rgb(45, 40, 35)));
    }
}

fn knob(ui: &mut egui::Ui, label: &str, value: &mut f32, min: f32, max: f32, default: f32, fmt: impl Fn(f32)->String) -> bool {
    let size = Vec2::new(64.0, 78.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let p = ui.painter_at(rect);
    let center = Pos2::new(rect.center().x, rect.min.y + 28.0);
    let r = 20.0;
    p.circle_filled(center, r, Color32::from_rgb(52, 48, 43));
    p.circle_stroke(center, r, Stroke::new(1.0, PLATE_EDGE));
    let t = (( *value - min) / (max - min).max(0.0001)).clamp(0.0, 1.0);
    let ang = (-135.0f32 + 270.0 * t).to_radians();
    let tip = center + Vec2::new(ang.sin() * (r-5.0), -ang.cos() * (r-5.0));
    p.line_segment([center, tip], Stroke::new(2.0, AMBER));
    p.circle_filled(center, 3.0, Color32::from_rgb(90,84,76));
    p.text(Pos2::new(rect.center().x, rect.max.y - 18.0), egui::Align2::CENTER_CENTER, label, FontId::proportional(10.0), CREAM);
    p.text(Pos2::new(rect.center().x, rect.max.y - 6.0), egui::Align2::CENTER_CENTER, fmt(*value), FontId::monospace(9.0), DIM);
    let mut changed = false;
    if resp.dragged() {
        let delta = -resp.drag_delta().y * (max-min) * 0.005;
        *value = (*value + delta).clamp(min, max);
        changed = true;
    }
    if resp.double_clicked() { *value = default; changed = true; }
    if resp.hovered() {
        let scroll = ui.input(|i| i.raw_scroll_delta.y);
        if scroll.abs() > 0.0 { *value = (*value + scroll.signum() * (max-min)*0.02).clamp(min,max); changed = true; }
    }
    changed
}

fn vfader(ui: &mut egui::Ui, label: &str, value: &mut f32, min: f32, max: f32, default: f32, fmt: impl Fn(f32)->String) -> bool {
    let size = Vec2::new(56.0, 150.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let p = ui.painter_at(rect);
    let track = Rect::from_min_size(Pos2::new(rect.center().x-4.0, rect.min.y+10.0), Vec2::new(8.0, 100.0));
    p.rect_filled(track, 3.0, TRACK);
    let t = ((*value-min)/(max-min).max(0.0001)).clamp(0.0,1.0);
    let y = track.max.y - t * track.height();
    let knob_r = Rect::from_center_size(Pos2::new(rect.center().x, y), Vec2::new(28.0, 12.0));
    p.rect_filled(knob_r, 3.0, Color32::from_rgb(210,190,150));
    p.rect_stroke(knob_r, 3.0, Stroke::new(1.0, Color32::from_rgb(90,70,40)));
    p.text(Pos2::new(rect.center().x, rect.max.y-24.0), egui::Align2::CENTER_CENTER, label, FontId::proportional(10.0), CREAM);
    p.text(Pos2::new(rect.center().x, rect.max.y-10.0), egui::Align2::CENTER_CENTER, fmt(*value), FontId::monospace(9.0), DIM);
    let mut changed=false;
    if resp.dragged() { *value = (*value - resp.drag_delta().y * (max-min)*0.005).clamp(min,max); changed=true; }
    if resp.double_clicked() { *value=default; changed=true; }
    if resp.hovered() { let scroll=ui.input(|i| i.raw_scroll_delta.y); if scroll.abs()>0.0 { *value=(*value + scroll.signum()*(max-min)*0.02).clamp(min,max); changed=true; } }
    changed
}

fn toggle_button(ui: &mut egui::Ui, label: &str, on: bool) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(90.0, 24.0), Sense::click());
    let p = ui.painter_at(rect);
    let bg = if on { Color32::from_rgb(110, 78, 20) } else { Color32::from_rgb(48, 44, 39) };
    p.rect_filled(rect, 4.0, bg);
    p.rect_stroke(rect, 4.0, Stroke::new(1.0, if on { AMBER } else { PLATE_EDGE }));
    p.text(rect.center(), egui::Align2::CENTER_CENTER, label, FontId::proportional(10.0), if on { CREAM } else { DIM });
    resp.clicked()
}

pub fn show_native_sampler_window(ctx: &egui::Context, shared: &SessionShared, track: usize, open: &mut bool) {
    let title = format!("Rhodes Sampler (nativo) · P{}", track + 1);
    egui::Window::new(title)
        .id(egui::Id::new(("native_sampler_window", track)))
        .open(open)
        .default_size([980.0, 620.0])
        .min_size([760.0, 520.0])
        .resizable(true)
        .show(ctx, |ui| {
            let st = match shared.state.lock() {
                Ok(g) => g.clone(),
                Err(_) => return,
            };
            let Some(tr) = st.tracks.get(track).cloned() else { return; };
            let mut s = tr.sampler.clone();
            let mut changed = false;
            let prog = shared.sampler.progress(track);
            let stats = shared.sampler.stats(track);
            let mapped = shared.sampler.mapped_notes_mask(track);
            let active = shared.sampler.active_notes_mask(track);

            egui::Frame::none().fill(BG).inner_margin(10.0).show(ui, |ui| {
                // Header / LCD
                let (lcd_rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 86.0), Sense::hover());
                draw_plate(ui, lcd_rect);
                let p = ui.painter_at(lcd_rect);
                p.text(Pos2::new(lcd_rect.min.x+16.0, lcd_rect.min.y+18.0), egui::Align2::LEFT_CENTER, "RHODES", FontId::proportional(24.0), CREAM);
                p.text(Pos2::new(lcd_rect.min.x+118.0, lcd_rect.min.y+20.0), egui::Align2::LEFT_CENTER, "SAMPLER", FontId::proportional(13.0), AMBER);
                let lcd = Rect::from_min_size(Pos2::new(lcd_rect.min.x+16.0, lcd_rect.min.y+38.0), Vec2::new(lcd_rect.width()-220.0, 34.0));
                p.rect_filled(lcd, 4.0, LCD_BG);
                p.rect_stroke(lcd, 4.0, Stroke::new(1.0, Color32::from_rgb(50,56,44)));
                let folder_txt = if s.folder.trim().is_empty() { "Sin carpeta de muestras".to_string() } else { s.folder.clone() };
                p.text(Pos2::new(lcd.min.x+8.0, lcd.center().y), egui::Align2::LEFT_CENTER, truncate(&folder_txt, 90), FontId::monospace(11.0), Color32::from_rgb(170, 210, 140));
                // buttons
                let b1 = Rect::from_min_size(Pos2::new(lcd_rect.max.x-286.0, lcd_rect.min.y+42.0), Vec2::new(84.0, 28.0));
                let b2 = Rect::from_min_size(Pos2::new(lcd_rect.max.x-196.0, lcd_rect.min.y+42.0), Vec2::new(96.0, 28.0));
                let b3 = Rect::from_min_size(Pos2::new(lcd_rect.max.x-96.0, lcd_rect.min.y+42.0), Vec2::new(80.0, 28.0));
                let r1 = ui.put(b1, egui::Button::new("Carpeta…"));
                let r2 = ui.put(b2, egui::Button::new("Multisample…"));
                let r3 = ui.put(b3, egui::Button::new("Recargar"));
                let mut pick_folder = false;
                let mut pick_archive = false;
                let mut reload_now = false;
                let mut apply_folder_now = false;
                if r1.clicked() { pick_folder = true; }
                if r2.clicked() { pick_archive = true; }
                if r3.clicked() { reload_now = true; }
                let status = if prog.loading {
                    format!("Cargando {}/{}…", prog.done, prog.total)
                } else if let Some(sts) = stats {
                    format!("{} notas · {} muestras · {:.1} MB · {}-{} capas · MIDI {}-{}", sts.notes, sts.samples, sts.megabytes, sts.min_layers, sts.max_layers, sts.lo, sts.hi)
                } else {
                    "Sin muestras cargadas. Usa Carpeta…, Multisample… o pega una ruta.".to_string()
                };
                p.text(Pos2::new(lcd_rect.min.x+16.0, lcd_rect.max.y-10.0), egui::Align2::LEFT_CENTER, status, FontId::proportional(10.0), DIM);
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Carpeta:").color(DIM).size(10.0));
                    let resp = ui.add(egui::TextEdit::singleline(&mut s.folder).desired_width(ui.available_width()-120.0).hint_text("Ruta a la carpeta de muestras"));
                    if resp.changed() { changed = true; }
                    if ui.button("Aplicar ruta").clicked() { apply_folder_now = true; }
                });

                ui.add_space(8.0);
                // Controls row
                ui.horizontal_top(|ui| {
                    egui::Frame::none().fill(PLATE).stroke(Stroke::new(1.0, PLATE_EDGE)).inner_margin(8.0).rounding(8.0).show(ui, |ui| {
                        ui.vertical(|ui| {
                            ui.label(RichText::new("ENVOLVENTE / NIVEL").color(DIM).size(10.0));
                            ui.horizontal(|ui| {
                                changed |= vfader(ui, "ATTACK", &mut s.attack_ms, 0.0, 500.0, 1.0, |v| format!("{v:.0} ms"));
                                changed |= vfader(ui, "RELEASE", &mut s.release_ms, 30.0, 5000.0, 300.0, |v| format!("{v:.0} ms"));
                                changed |= vfader(ui, "GAIN", &mut s.gain_db, -24.0, 6.0, 0.0, |v| format!("{v:+.1} dB"));
                            });
                        });
                    });
                    ui.add_space(6.0);
                    egui::Frame::none().fill(PLATE).stroke(Stroke::new(1.0, PLATE_EDGE)).inner_margin(8.0).rounding(8.0).show(ui, |ui| {
                        ui.vertical(|ui| {
                            ui.label(RichText::new("TONO Y TOQUE").color(DIM).size(10.0));
                            ui.horizontal(|ui| {
                                changed |= knob(ui, "TONE", &mut s.lowpass_hz, 200.0, 20000.0, 20000.0, |v| if v>=19500.0 {"OPEN".into()} else {format!("{v:.0} Hz")});
                                changed |= knob(ui, "TOUCH", &mut s.vel_sens, 0.0, 1.0, 0.4, |v| format!("{:.0}%", v*100.0));
                                changed |= knob(ui, "TUNE", &mut s.tuning_cents, -100.0, 100.0, 0.0, |v| format!("{v:+.0} ct"));
                                changed |= knob(ui, "TRIM", &mut s.start_trim_ms, 0.0, 250.0, 0.0, |v| format!("{v:.0} ms"));
                            });
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("Capas").color(DIM).size(10.0));
                                egui::ComboBox::from_id_source(("sampler_layer", track))
                                    .selected_text(s.layer_mode.label())
                                    .show_ui(ui, |ui| {
                                        for m in LayerMode::ALL { if ui.selectable_label(s.layer_mode==m, m.label()).clicked() { s.layer_mode = m; changed = true; } }
                                    });
                                ui.label(RichText::new("Octava").color(DIM).size(10.0));
                                let mut oct = s.octave_shift as i32;
                                if ui.add(egui::DragValue::new(&mut oct).clamp_range(-2..=2)).changed() { s.octave_shift = oct as i8; changed = true; }
                                ui.label(RichText::new("Voces").color(DIM).size(10.0));
                                let mut mv = s.max_voices as i32;
                                if ui.add(egui::DragValue::new(&mut mv).clamp_range(1..=32)).changed() { s.max_voices = mv as u8; changed = true; }
                            });
                        });
                    });
                });

                ui.add_space(6.0);
                ui.horizontal_top(|ui| {
                    egui::Frame::none().fill(PLATE).stroke(Stroke::new(1.0, PLATE_EDGE)).inner_margin(8.0).rounding(8.0).show(ui, |ui| {
                        ui.vertical(|ui| {
                            ui.label(RichText::new("TREMOLO / CHORUS").color(DIM).size(10.0));
                            ui.horizontal(|ui| {
                                changed |= knob(ui, "TREM SPD", &mut s.trem_rate_hz, 0.5, 12.0, 4.5, |v| format!("{v:.1} Hz"));
                                changed |= knob(ui, "TREM DEP", &mut s.trem_depth, 0.0, 1.0, 0.0, |v| format!("{:.0}%", v*100.0));
                                changed |= knob(ui, "CH RATE", &mut s.chorus_rate_hz, 0.05, 6.0, 0.8, |v| format!("{v:.2} Hz"));
                                changed |= knob(ui, "CH DEPTH", &mut s.chorus_depth, 0.0, 1.0, 0.5, |v| format!("{:.0}%", v*100.0));
                                changed |= knob(ui, "CH MIX", &mut s.chorus_mix, 0.0, 1.0, 0.35, |v| format!("{:.0}%", v*100.0));
                            });
                        });
                    });
                    ui.add_space(6.0);
                    egui::Frame::none().fill(PLATE).stroke(Stroke::new(1.0, PLATE_EDGE)).inner_margin(8.0).rounding(8.0).show(ui, |ui| {
                        ui.vertical(|ui| {
                            ui.label(RichText::new("DELAY ESTÉREO").color(DIM).size(10.0));
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("Sync").color(DIM).size(10.0));
                                egui::ComboBox::from_id_source(("sampler_delay_sync", track))
                                    .selected_text(s.delay_sync.label())
                                    .show_ui(ui, |ui| {
                                        for (i, d) in DelaySync::ALL.iter().enumerate() {
                                            if ui.selectable_label(s.delay_sync==*d, d.label()).clicked() { s.delay_sync = DelaySync::from_index(i); changed = true; }
                                        }
                                    });
                                if toggle_button(ui, if s.delay_pingpong {"PING-PONG ON"} else {"PING-PONG OFF"}, s.delay_pingpong) { s.delay_pingpong = !s.delay_pingpong; changed = true; }
                                changed |= knob(ui, "WIDTH", &mut s.stereo_width, 0.0, 2.0, 1.0, |v| format!("{v:.2}"));
                            });
                            ui.horizontal(|ui| {
                                changed |= knob(ui, "TIME", &mut s.delay_time_ms, 20.0, 2000.0, 350.0, |v| format!("{v:.0} ms"));
                                changed |= knob(ui, "FDBK", &mut s.delay_feedback, 0.0, 0.9, 0.35, |v| format!("{:.0}%", v*100.0));
                                changed |= knob(ui, "TONE", &mut s.delay_tone_hz, 800.0, 16000.0, 6000.0, |v| format!("{v:.0} Hz"));
                                changed |= knob(ui, "MIX", &mut s.delay_mix, 0.0, 1.0, 0.15, |v| format!("{:.0}%", v*100.0));
                            });
                        });
                    });
                });

                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Adaptación de librería:").color(DIM).size(10.0));
                    ui.label(RichText::new("TUNE corrige afinación global, TRIM salta silencio inicial y WIDTH ajusta estéreo.").color(Color32::from_rgb(160,150,132)).size(10.0));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new("Escala UI").color(DIM).size(10.0));
                        let mut sc = s.ui_scale;
                        if ui.add(egui::DragValue::new(&mut sc).speed(0.01).clamp_range(0.6..=1.6)).changed() { s.ui_scale = sc; changed = true; }
                    });
                });
                // Keyboard
                let key_h = (120.0 * s.ui_scale.clamp(0.6, 1.6)).clamp(90.0, 180.0);
                let (krect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), key_h + 10.0), Sense::hover());
                let felt = Rect::from_min_size(krect.min, Vec2::new(krect.width(), 8.0));
                ui.painter_at(krect).rect_filled(felt, 0.0, Color32::from_rgb(128, 28, 28));
                draw_keyboard(ui, Rect::from_min_max(Pos2::new(krect.min.x, krect.min.y+8.0), krect.max), track, shared, mapped, active);

                if changed {
                    s.sanitize();
                    let s2 = s.clone();
                    shared.edit(|st2| {
                        if let Some(tr2) = st2.tracks.get_mut(track) {
                            tr2.sampler = s2;
                        }
                    });
                }
                if pick_folder {
                    let mut dlg = rfd::FileDialog::new();
                    if !s.folder.trim().is_empty() { dlg = dlg.set_directory(&s.folder); }
                    if let Some(path) = dlg.pick_folder() {
                        let f = path.to_string_lossy().into_owned();
                        shared.set_sampler_folder(track, f);
                        shared.reload_sampler(track);
                    }
                } else if pick_archive {
                    let mut dlg = rfd::FileDialog::new().add_filter("Multisample / ZIP", &["multisample", "zip"]);
                    if !s.folder.trim().is_empty() { dlg = dlg.set_directory(&s.folder); }
                    if let Some(path) = dlg.pick_file() {
                        let f = path.to_string_lossy().into_owned();
                        shared.set_sampler_folder(track, f);
                        shared.reload_sampler(track);
                    }
                } else if reload_now {
                    shared.reload_sampler(track);
                } else if apply_folder_now {
                    shared.set_sampler_folder(track, s.folder.clone());
                }
            });
        });
}

fn is_black(note: u8) -> bool { matches!(note % 12, 1|3|6|8|10) }

fn draw_keyboard(ui: &mut egui::Ui, rect: Rect, track: usize, shared: &SessionShared, mapped: [u64;2], active_mask: [u64;2]) {
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 4.0, Color32::from_rgb(24, 22, 20));
    let first: u8 = 24; // C1
    let last: u8 = 95;  // B6
    let white_notes: Vec<u8> = (first..=last).filter(|n| !is_black(*n)).collect();
    let ww = rect.width() / white_notes.len() as f32;
    let white_h = rect.height();
    let pressed_id = ui.id().with(("sampler_pressed_note", track));

    let mut next_pressed: Option<u8> = ui.ctx().data(|d| d.get_temp::<u8>(pressed_id));
    let pointer_down = ui.input(|i| i.pointer.primary_down());
    let pointer_released = ui.input(|i| i.pointer.any_released());

    // white keys
    for (i, &n) in white_notes.iter().enumerate() {
        let x = rect.min.x + i as f32 * ww;
        let kr = Rect::from_min_size(Pos2::new(x, rect.min.y), Vec2::new(ww-1.0, white_h));
        let is_active = (if n < 64 { active_mask[0] >> n } else { active_mask[1] >> (n-64) }) & 1 == 1;
        let is_mapped = (if n < 64 { mapped[0] >> n } else { mapped[1] >> (n-64) }) & 1 == 1;
        let fill = if is_active { Color32::from_rgb(255, 210, 120) } else { CREAM };
        p.rect_filled(kr, 2.0, fill);
        p.rect_stroke(kr, 2.0, Stroke::new(1.0, Color32::from_rgb(70,65,58)));
        if is_mapped {
            p.circle_filled(Pos2::new(kr.center().x, kr.max.y - 10.0), 3.0, AMBER);
        }
        let resp = ui.interact(kr, ui.id().with(("wk", track, n)), Sense::click_and_drag());
        if resp.drag_started() || (resp.is_pointer_button_down_on() && next_pressed != Some(n)) {
            if let Some(old) = next_pressed {
                if old != n { shared.push_live(lanzadera_core::ControlCmd::LiveNoteOff { track: track as u8, note: old }); }
            }
            shared.push_live(lanzadera_core::ControlCmd::LiveNoteOn { track: track as u8, note: n, vel: 100 });
            next_pressed = Some(n);
        }
    }
    // black keys
    for n in first..=last {
        if !is_black(n) { continue; }
        let whites_before = (first..n).filter(|x| !is_black(*x)).count();
        let x = rect.min.x + whites_before as f32 * ww - (ww * 0.32);
        let kr = Rect::from_min_size(Pos2::new(x, rect.min.y), Vec2::new(ww*0.64, white_h*0.62));
        let is_active = (if n < 64 { active_mask[0] >> n } else { active_mask[1] >> (n-64) }) & 1 == 1;
        let is_mapped = (if n < 64 { mapped[0] >> n } else { mapped[1] >> (n-64) }) & 1 == 1;
        let fill = if is_active { Color32::from_rgb(200, 130, 30) } else { Color32::from_rgb(28, 26, 24) };
        p.rect_filled(kr, 2.0, fill);
        if is_mapped { p.circle_filled(Pos2::new(kr.center().x, kr.max.y - 8.0), 2.5, AMBER); }
        let resp = ui.interact(kr, ui.id().with(("bk", track, n)), Sense::click_and_drag());
        if resp.drag_started() || (resp.is_pointer_button_down_on() && next_pressed != Some(n)) {
            if let Some(old) = next_pressed {
                if old != n { shared.push_live(lanzadera_core::ControlCmd::LiveNoteOff { track: track as u8, note: old }); }
            }
            shared.push_live(lanzadera_core::ControlCmd::LiveNoteOn { track: track as u8, note: n, vel: 100 });
            next_pressed = Some(n);
        }
    }

    if pointer_released {
        if let Some(old) = next_pressed {
            shared.push_live(lanzadera_core::ControlCmd::LiveNoteOff { track: track as u8, note: old });
        }
        next_pressed = None;
    }
    if let Some(n) = next_pressed {
        ui.ctx().data_mut(|d| d.insert_temp(pressed_id, n));
    } else {
        ui.ctx().data_mut(|d| d.remove::<u8>(pressed_id));
    }
    let _ = pointer_down;
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max { return s.to_string(); }
    let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}
