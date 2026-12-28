// SPDX-License-Identifier: AGPL-3.0-or-later
use egui::{self, Color32, FontId, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use lanzadera_core::echo_delay::{EchoChannelMode, EchoDelayState, EchoLfoWave, EchoReverbLocation, EchoSyncMode};
use lanzadera_engine::shared::SessionShared;

const BG: Color32 = Color32::from_rgb(20, 18, 16);
const PLATE: Color32 = Color32::from_rgb(38, 35, 32);
const PLATE_EDGE: Color32 = Color32::from_rgb(78, 70, 60);
const CREAM: Color32 = Color32::from_rgb(228, 216, 188);
const DIM: Color32 = Color32::from_rgb(132, 123, 106);
const AMBER: Color32 = Color32::from_rgb(242, 160, 38);

fn knob(ui: &mut egui::Ui, label: &str, value: &mut f32, min: f32, max: f32, default: f32, fmt: impl Fn(f32)->String) -> bool {
    let size = Vec2::new(62.0, 74.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let p = ui.painter_at(rect);
    let center = Pos2::new(rect.center().x, rect.min.y + 26.0);
    let r = 18.0;
    p.circle_filled(center, r, Color32::from_rgb(52, 48, 43));
    p.circle_stroke(center, r, Stroke::new(1.0, PLATE_EDGE));
    let t = ((*value - min) / (max - min).max(0.0001)).clamp(0.0, 1.0);
    let ang = (-135.0f32 + 270.0 * t).to_radians();
    let tip = center + Vec2::new(ang.sin() * (r-5.0), -ang.cos() * (r-5.0));
    p.line_segment([center, tip], Stroke::new(2.0, AMBER));
    p.text(Pos2::new(rect.center().x, rect.max.y - 18.0), egui::Align2::CENTER_CENTER, label, FontId::proportional(10.0), CREAM);
    p.text(Pos2::new(rect.center().x, rect.max.y - 6.0), egui::Align2::CENTER_CENTER, fmt(*value), FontId::monospace(9.0), DIM);
    let mut changed = false;
    if resp.dragged() { *value = (*value - resp.drag_delta().y * (max-min) * 0.005).clamp(min,max); changed=true; }
    if resp.double_clicked() { *value = default; changed=true; }
    if resp.hovered() { let scroll = ui.input(|i| i.raw_scroll_delta.y); if scroll.abs()>0.0 { *value = (*value + scroll.signum()*(max-min)*0.02).clamp(min,max); changed=true; } }
    changed
}

fn toggle(ui: &mut egui::Ui, label: &str, on: &mut bool) -> bool {
    let mut v = *on;
    let changed = ui.checkbox(&mut v, RichText::new(label).color(CREAM).size(11.0)).changed();
    if changed { *on = v; }
    changed
}

pub fn show(ctx: &egui::Context, shared: &SessionShared, track: usize) {
    let key = egui::Id::new(("fxwin_delay", track));
    let mut open = ctx.data(|d| d.get_temp::<bool>(key).unwrap_or(false));
    if !open { return; }
    egui::Window::new(format!("Echo Delay · P{}", track+1))
        .id(egui::Id::new(("echo_delay_window", track)))
        .open(&mut open)
        .default_size([980.0, 620.0])
        .show(ctx, |ui| {
            let st = match shared.state.lock() { Ok(g)=>g.clone(), Err(_)=>return };
            let Some(tr) = st.tracks.get(track).cloned() else { return; };
            let mut s = tr.echo_delay.clone();
            let mut changed = false;
            egui::Frame::none().fill(BG).inner_margin(10.0).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("ECHO").color(CREAM).size(24.0).strong());
                    ui.label(RichText::new("NATIVE DELAY").color(AMBER).size(12.0));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        changed |= toggle(ui, "ON", &mut s.on);
                    });
                });
                ui.separator();
                ui.horizontal_top(|ui| {
                    plate(ui, "TIME / MIX", |ui| {
                        ui.horizontal_wrapped(|ui| {
                            changed |= knob(ui, "TIME L", &mut s.delay_l_ms, 0.0, 2000.0, 250.0, |v| if s.sync { format!("{v:.0} ms*") } else { format!("{v:.0} ms") });
                            changed |= knob(ui, "TIME R", &mut s.delay_r_ms, 0.0, 2000.0, 250.0, |v| if s.sync { format!("{v:.0} ms*") } else { format!("{v:.0} ms") });
                            changed |= knob(ui, "OFFSET L", &mut s.offset_l_pct, -50.0, 50.0, 0.0, |v| format!("{v:+.0}%"));
                            changed |= knob(ui, "OFFSET R", &mut s.offset_r_pct, -50.0, 50.0, 0.0, |v| format!("{v:+.0}%"));
                            changed |= knob(ui, "FDBK", &mut s.feedback_pct, 0.0, 150.0, 40.0, |v| format!("{v:.0}%"));
                            changed |= knob(ui, "MIX", &mut s.dry_wet, 0.0, 1.0, 0.5, |v| format!("{:.0}%", v*100.0));
                        });
                        ui.horizontal_wrapped(|ui| {
                            changed |= toggle(ui, "Sync", &mut s.sync);
                            changed |= toggle(ui, "Link L/R", &mut s.stereo_link);
                            changed |= toggle(ui, "Inv Fbk", &mut s.feedback_invert);
                            combo(ui, "Modo", &mut s.channel_mode, &[("Stereo", EchoChannelMode::Stereo),("PingPong", EchoChannelMode::PingPong),("Mid/Side", EchoChannelMode::MidSide)], &mut changed);
                            combo(ui, "División", &mut s.sync_mode, &[("Notes", EchoSyncMode::Notes),("Triplet", EchoSyncMode::Triplet),("Dotted", EchoSyncMode::Dotted),("16th", EchoSyncMode::Sixteenth)], &mut changed);
                        });
                        ui.label(RichText::new(if s.sync { "Sync activo: el tiempo sigue el tempo del proyecto." } else { "Sync apagado: el tiempo es libre en milisegundos." }).color(DIM).size(10.0));
                    });
                    plate(ui, "FILTER / COLOR", |ui| {
                        ui.horizontal_wrapped(|ui| {
                            changed |= knob(ui, "HP", &mut s.hp_freq, 20.0, 2000.0, 20.0, |v| format!("{v:.0} Hz"));
                            changed |= knob(ui, "HP RES", &mut s.hp_res, 0.0, 1.0, 0.1, |v| format!("{v:.2}"));
                            changed |= knob(ui, "LP", &mut s.lp_freq, 200.0, 20000.0, 20000.0, |v| format!("{v:.0} Hz"));
                            changed |= knob(ui, "LP RES", &mut s.lp_res, 0.0, 1.0, 0.1, |v| format!("{v:.2}"));
                            changed |= knob(ui, "DRIVE", &mut s.input_gain_db, -40.0, 40.0, 0.0, |v| format!("{v:+.1} dB"));
                            changed |= knob(ui, "OUT", &mut s.output_gain_db, -40.0, 40.0, 0.0, |v| format!("{v:+.1} dB"));
                        });
                        ui.horizontal(|ui| { changed |= toggle(ui, "Clip", &mut s.clip); changed |= toggle(ui, "Gate", &mut s.gate_on); changed |= toggle(ui, "Duck", &mut s.duck_on); });
                    });
                });
                ui.add_space(6.0);
                ui.horizontal_top(|ui| {
                    plate(ui, "MOD / CHARACTER", |ui| {
                        ui.horizontal_wrapped(|ui| {
                            changed |= knob(ui, "MOD DLY", &mut s.mod_delay, 0.0, 1.0, 0.0, |v| format!("{:.0}%", v*100.0));
                            changed |= knob(ui, "MOD FLT", &mut s.mod_filter, 0.0, 1.0, 0.0, |v| format!("{:.0}%", v*100.0));
                            changed |= knob(ui, "LFO Hz", &mut s.lfo_freq_hz, 0.01, 40.0, 1.0, |v| format!("{v:.2}"));
                            changed |= knob(ui, "PHASE", &mut s.lfo_phase_deg, 0.0, 180.0, 0.0, |v| format!("{v:.0}°"));
                            changed |= knob(ui, "ENV MIX", &mut s.env_mix, 0.0, 1.0, 0.0, |v| format!("{:.0}%", v*100.0));
                            changed |= knob(ui, "WOBBLE", &mut s.wobble, 0.0, 1.0, 0.0, |v| format!("{:.0}%", v*100.0));
                        });
                        ui.horizontal(|ui| {
                            changed |= toggle(ui, "LFO Sync", &mut s.lfo_sync);
                            changed |= toggle(ui, "Mod x4", &mut s.mod_delay_x4);
                            combo(ui, "Wave", &mut s.lfo_wave, &[("Sine",EchoLfoWave::Sine),("Tri",EchoLfoWave::Triangle),("SawUp",EchoLfoWave::SawUp),("SawDn",EchoLfoWave::SawDown),("Sqr",EchoLfoWave::Square),("Noise",EchoLfoWave::Noise)], &mut changed);
                        });
                    });
                    plate(ui, "SPACE / DYNAMICS", |ui| {
                        ui.horizontal_wrapped(|ui| {
                            changed |= knob(ui, "REVERB", &mut s.reverb_amount, 0.0, 1.0, 0.0, |v| format!("{:.0}%", v*100.0));
                            changed |= knob(ui, "DECAY", &mut s.reverb_decay, 0.0, 1.0, 0.5, |v| format!("{:.0}%", v*100.0));
                            changed |= knob(ui, "WIDTH", &mut s.stereo_width, 0.0, 2.0, 1.0, |v| format!("{v:.2}"));
                            changed |= knob(ui, "NOISE", &mut s.noise, 0.0, 1.0, 0.0, |v| format!("{:.0}%", v*100.0));
                            changed |= knob(ui, "GATE TH", &mut s.gate_thresh_db, -80.0, 0.0, -60.0, |v| format!("{v:.0} dB"));
                            changed |= knob(ui, "DUCK TH", &mut s.duck_thresh_db, -80.0, 0.0, -60.0, |v| format!("{v:.0} dB"));
                        });
                        ui.horizontal_wrapped(|ui| {
                            changed |= knob(ui, "GATE REL", &mut s.gate_release_s, 0.01, 5.0, 0.2, |v| format!("{v:.2}s"));
                            changed |= knob(ui, "DUCK REL", &mut s.duck_release_s, 0.01, 5.0, 0.2, |v| format!("{v:.2}s"));
                            changed |= knob(ui, "NOISE MOR", &mut s.noise_morph, 0.0, 1.0, 0.0, |v| format!("{:.0}%", v*100.0));
                            changed |= knob(ui, "WOB MOR", &mut s.wobble_morph, 0.0, 1.0, 0.0, |v| format!("{:.0}%", v*100.0));
                            combo(ui, "RevLoc", &mut s.reverb_location, &[("Pre",EchoReverbLocation::Pre),("Post",EchoReverbLocation::Post),("Feedback",EchoReverbLocation::Feedback)], &mut changed);
                        });
                    });
                });
                if changed {
                    s.sanitize();
                    if s.stereo_link { s.delay_r_ms = s.delay_l_ms; }
                    let s2 = s.clone();
                    shared.edit(|st2| { if let Some(tr2) = st2.tracks.get_mut(track) { tr2.echo_delay = s2.clone(); tr2.delay_on=s2.on; tr2.delay_mix=s2.dry_wet; tr2.delay_time_ms=s2.delay_l_ms; tr2.delay_feedback=(s2.feedback_pct/100.0).clamp(0.0,0.95); } });
                }
            });
        });
    ctx.data_mut(|d| d.insert_temp(key, open));
}

fn plate(ui: &mut egui::Ui, title: &str, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::none().fill(PLATE).stroke(Stroke::new(1.0, PLATE_EDGE)).inner_margin(8.0).rounding(8.0).show(ui, |ui| {
        ui.label(RichText::new(title).color(DIM).size(10.0).strong());
        add(ui);
    });
}

fn combo<T: Copy + PartialEq>(ui: &mut egui::Ui, label: &str, value: &mut T, items: &[(&str,T)], changed: &mut bool) {
    egui::ComboBox::from_label(label).selected_text(items.iter().find(|(_,v)| v==value).map(|(n,_)|*n).unwrap_or("")).show_ui(ui, |ui| {
        for (name, v) in items { if ui.selectable_label(*value==*v, *name).clicked() { *value=*v; *changed=true; } }
    });
}
