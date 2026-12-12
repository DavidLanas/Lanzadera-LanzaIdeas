use super::super::*;

impl SessionView {
    pub(in crate::view) fn inspector_note_body(
        &mut self,
        ui: &mut egui::Ui,
        shared: &SessionShared,
    ) {
        let Some((t, s)) = self.roll.target else {
            ui.label(
                egui::RichText::new("Abre Piano Roll y selecciona nota(s).")
                    .size(11.0)
                    .color(theme().text_dim),
            );
            return;
        };
        let sel = self.roll.selected_note_indices().to_vec();
        if sel.is_empty() {
            ui.label(
                egui::RichText::new("Sin notas seleccionadas.")
                    .size(11.0)
                    .color(theme().text_dim),
            );
            return;
        }
        let mut notes = {
            let st = shared.state.lock().unwrap();
            st.tracks
                .get(t)
                .and_then(|tr| tr.clips.get(s))
                .and_then(|c| c.as_ref())
                .map(|c| c.midi_notes.clone())
                .unwrap_or_default()
        };
        let mut changed = false;
        ui.heading(
            egui::RichText::new(format!("Nota{}", if sel.len() > 1 { "s" } else { "" }))
                .color(theme().accent_gold),
        );
        ui.label(
            egui::RichText::new(format!(
                "{} seleccionada(s) · P{} S{}",
                sel.len(),
                t + 1,
                s + 1
            ))
            .size(10.0)
            .color(theme().text_dim),
        );
        ui.separator();

        if let Some(n0) = sel.iter().find_map(|&i| notes.get(i).copied()) {
            let selected: Vec<MidiNote> =
                sel.iter().filter_map(|&i| notes.get(i).copied()).collect();
            let mixed =
                |f: fn(&MidiNote, &MidiNote) -> bool| selected.windows(2).any(|w| f(&w[0], &w[1]));
            let mixed_start = mixed(|a, b| a.tick_start != b.tick_start);
            let mixed_dur = mixed(|a, b| a.tick_dur != b.tick_dur);
            let mixed_key = mixed(|a, b| a.note != b.note);
            let mixed_vel = mixed(|a, b| a.vel != b.vel);
            let mixed_ch = mixed(|a, b| a.channel != b.channel);
            let mixed_prob = mixed(|a, b| (a.probability - b.probability).abs() > 0.0001);
            let mixed_occ = mixed(|a, b| a.occurrence != b.occurrence);
            let mixed_muted = mixed(|a, b| a.muted != b.muted);
            let mixed_rel = mixed(|a, b| a.release_vel != b.release_vel);
            let mixed_gain = mixed(|a, b| (a.gain - b.gain).abs() > 0.0001);
            let mixed_pan = mixed(|a, b| (a.pan - b.pan).abs() > 0.0001);
            let mixed_pitch = mixed(|a, b| (a.pitch_cents - b.pitch_cents).abs() > 0.0001);
            let mixed_timbre = mixed(|a, b| (a.timbre - b.timbre).abs() > 0.0001);
            let mixed_pressure = mixed(|a, b| (a.pressure - b.pressure).abs() > 0.0001);

            let mut start = n0.tick_start as i32;
            let mut dur = n0.tick_dur as i32;
            let mut key = n0.note as i32;
            let mut vel = n0.vel as i32;
            let mut rel_vel_note = n0.release_vel as i32;
            let mut ch = n0.channel as i32;
            let mut prob = n0.probability;
            let mut occ = n0.occurrence as i32;
            let mut muted = n0.muted;
            let mut gain = n0.gain;
            let mut pan = n0.pan;
            let mut pitch_cents = n0.pitch_cents;
            let mut timbre = n0.timbre;
            let mut pressure = n0.pressure;
            let mut rel_start: i32 = 0;
            let mut rel_dur: i32 = 0;
            let mut rel_key: i32 = 0;
            let mut rel_vel: i32 = 0;
            let mut rel_rel_vel: i32 = 0;
            let mut rel_prob: f32 = 0.0;

            ui.label(
                egui::RichText::new("Timing / Mute")
                    .size(11.0)
                    .strong()
                    .color(theme().text_bright),
            );
            if mixed_start || mixed_dur || mixed_key || mixed_vel || mixed_rel || mixed_muted {
                ui.label(
                    egui::RichText::new(
                        "Selección múltiple: valores mixed. Usa controles absolutos o relativos.",
                    )
                    .size(10.0)
                    .color(theme().text_dim),
                );
            }
            let mut any = false;
            any |= ui
                .add(
                    egui::DragValue::new(&mut start)
                        .range(0..=1_000_000)
                        .prefix("Start "),
                )
                .changed();
            any |= ui
                .add(
                    egui::DragValue::new(&mut dur)
                        .range(1..=1_000_000)
                        .prefix("Length "),
                )
                .changed();
            any |= ui
                .add(egui::DragValue::new(&mut key).range(0..=127).prefix("Key "))
                .changed();
            any |= ui
                .add(
                    egui::DragValue::new(&mut vel)
                        .range(1..=127)
                        .prefix("Velocity "),
                )
                .changed();
            let rel_resp = ui.add(
                egui::DragValue::new(&mut rel_vel_note)
                    .range(0..=127)
                    .prefix("Release Vel "),
            );
            let rel_resp = if mixed_rel {
                rel_resp.on_hover_text("Mixed")
            } else {
                rel_resp
            };
            any |= rel_resp.changed();
            any |= ui.checkbox(&mut muted, "Muted").changed();
            if any {
                for &i in &sel {
                    if let Some(n) = notes.get_mut(i) {
                        n.tick_start = start.max(0) as u32;
                        n.tick_dur = dur.max(1) as u32;
                        n.note = key.clamp(0, 127) as u8;
                        n.vel = vel.clamp(1, 127) as u8;
                        n.release_vel = rel_vel_note.clamp(0, 127) as u8;
                        n.muted = muted;
                    }
                }
                changed = true;
            }
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new("Relativo").size(10.0).color(theme().text_dim));
                let rs = ui
                    .add(
                        egui::DragValue::new(&mut rel_start)
                            .range(-960..=960)
                            .prefix("ΔStart "),
                    )
                    .changed();
                let rd = ui
                    .add(
                        egui::DragValue::new(&mut rel_dur)
                            .range(-960..=960)
                            .prefix("ΔLen "),
                    )
                    .changed();
                let rk = ui
                    .add(
                        egui::DragValue::new(&mut rel_key)
                            .range(-24..=24)
                            .prefix("ΔKey "),
                    )
                    .changed();
                let rv = ui
                    .add(
                        egui::DragValue::new(&mut rel_vel)
                            .range(-64..=64)
                            .prefix("ΔVel "),
                    )
                    .changed();
                let rrv = ui
                    .add(
                        egui::DragValue::new(&mut rel_rel_vel)
                            .range(-64..=64)
                            .prefix("ΔRel "),
                    )
                    .changed();
                if rs || rd || rk || rv || rrv {
                    for &i in &sel {
                        if let Some(n) = notes.get_mut(i) {
                            if rs {
                                n.tick_start = n.tick_start.saturating_add_signed(rel_start).max(0);
                            }
                            if rd {
                                n.tick_dur = (n.tick_dur as i32 + rel_dur).max(1) as u32;
                            }
                            if rk {
                                n.note = (n.note as i32 + rel_key).clamp(0, 127) as u8;
                            }
                            if rv {
                                n.vel = (n.vel as i32 + rel_vel).clamp(1, 127) as u8;
                            }
                            if rrv {
                                n.release_vel =
                                    (n.release_vel as i32 + rel_rel_vel).clamp(0, 127) as u8;
                            }
                        }
                    }
                    changed = true;
                }
            });
            ui.separator();
            ui.label(
                egui::RichText::new("Operadores / Expresión")
                    .size(11.0)
                    .strong()
                    .color(theme().text_bright),
            );
            if mixed_ch || mixed_prob || mixed_occ {
                ui.label(
                    egui::RichText::new(format!(
                        "Mixed: ch={} prob={} occ={}",
                        mixed_ch, mixed_prob, mixed_occ
                    ))
                    .size(10.0)
                    .color(theme().text_dim),
                );
            }
            ui.label(
                egui::RichText::new("Expresión por nota (knobs analógicos)")
                    .size(9.0)
                    .color(theme().text_dim),
            );
            let mut op_changed = false;
            op_changed |= ui
                .add(
                    egui::DragValue::new(&mut ch)
                        .range(0..=15)
                        .prefix("Channel "),
                )
                .changed();
            op_changed |= ui
                .add(
                    egui::DragValue::new(&mut occ)
                        .range(0..=4)
                        .prefix("Occurrence "),
                )
                .on_hover_text("0=siempre, 1-4=repetición N en ciclo de 4")
                .changed();
            let rel_p = ui
                .add(
                    egui::DragValue::new(&mut rel_prob)
                        .range(-1.0..=1.0)
                        .speed(0.01)
                        .prefix("ΔChance "),
                )
                .changed();
            ui.add_space(4.0);

            let expr_knob = |ui: &mut egui::Ui,
                             label: &str,
                             value: &mut f32,
                             min: f32,
                             max: f32,
                             default: f32,
                             display: String,
                             mixed: bool|
             -> bool {
                let mut changed = false;
                ui.vertical(|ui| {
                    ui.set_width(54.0);
                    if widgets::knob(ui, value, min, max, default, label) {
                        changed = true;
                    }
                    let resp = ui.label(
                        egui::RichText::new(display)
                            .size(9.0)
                            .color(theme().text_bright)
                            .monospace(),
                    );
                    if mixed {
                        resp.on_hover_text("Mixed");
                    }
                });
                changed
            };
            let prob_disp = format!("{:.0}%", prob * 100.0);
            let gain_disp = format!("{:.2}×", gain);
            let pan_disp = format!("{:+.2}", pan);
            let pitch_disp = format!("{:+.0}ct", pitch_cents);
            let timbre_disp = format!("{:+.2}", timbre);
            let pressure_disp = format!("{:.2}", pressure);
            // Dos filas fijas de 3 knobs, independientes del ancho del inspector.
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                    op_changed |= expr_knob(
                        ui, "Chance", &mut prob, 0.0, 1.0, 1.0, prob_disp, mixed_prob,
                    );
                    op_changed |=
                        expr_knob(ui, "Gain", &mut gain, 0.0, 2.0, 1.0, gain_disp, mixed_gain);
                    op_changed |=
                        expr_knob(ui, "Pan", &mut pan, -1.0, 1.0, 0.0, pan_disp, mixed_pan);
                });
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                    op_changed |= expr_knob(
                        ui,
                        "Pitch",
                        &mut pitch_cents,
                        -4800.0,
                        4800.0,
                        0.0,
                        pitch_disp,
                        mixed_pitch,
                    );
                    op_changed |= expr_knob(
                        ui,
                        "Timbre",
                        &mut timbre,
                        -1.0,
                        1.0,
                        0.0,
                        timbre_disp,
                        mixed_timbre,
                    );
                    op_changed |= expr_knob(
                        ui,
                        "Press",
                        &mut pressure,
                        0.0,
                        1.0,
                        0.0,
                        pressure_disp,
                        mixed_pressure,
                    );
                });
            });
            if op_changed {
                for &i in &sel {
                    if let Some(n) = notes.get_mut(i) {
                        n.channel = ch.clamp(0, 15) as u8;
                        n.probability = prob.clamp(0.0, 1.0);
                        n.occurrence = occ.clamp(0, 4) as u8;
                        n.gain = gain.clamp(0.0, 2.0);
                        n.pan = pan.clamp(-1.0, 1.0);
                        n.pitch_cents = pitch_cents.clamp(-4800.0, 4800.0);
                        n.timbre = timbre.clamp(-1.0, 1.0);
                        n.pressure = pressure.clamp(0.0, 1.0);
                    }
                }
                changed = true;
            }
            if rel_p {
                for &i in &sel {
                    if let Some(n) = notes.get_mut(i) {
                        n.probability = (n.probability + rel_prob).clamp(0.0, 1.0);
                    }
                }
                changed = true;
            }
        }

        ui.separator();
        ui.label(
            egui::RichText::new("Funciones")
                .size(11.0)
                .strong()
                .color(theme().text_bright),
        );
        ui.horizontal_wrapped(|ui| {
            if ui.small_button("Legato").clicked() {
                changed |= Self::notes_make_legato(&mut notes, &sel);
            }
            if ui.small_button("Reverse").clicked() {
                changed |= Self::notes_reverse(&mut notes, &sel);
            }
            if ui.small_button("Rev Pattern").clicked() {
                changed |= Self::notes_reverse_pattern(&mut notes, &sel);
            }
            if ui.small_button("Scale 50%").clicked() {
                changed |= Self::notes_scale(&mut notes, &sel, 0.5, false);
            }
            if ui.small_button("Scale 200%").clicked() {
                changed |= Self::notes_scale(&mut notes, &sel, 2.0, false);
            }
            if ui.small_button("Each 50%").clicked() {
                changed |= Self::notes_scale(&mut notes, &sel, 0.5, true);
            }
            if ui.small_button("Each 200%").clicked() {
                changed |= Self::notes_scale(&mut notes, &sel, 2.0, true);
            }
            if ui.small_button("+1 st").clicked() {
                changed |= Self::notes_transpose(&mut notes, &sel, 1);
            }
            if ui.small_button("-1 st").clicked() {
                changed |= Self::notes_transpose(&mut notes, &sel, -1);
            }
            if ui.small_button("+12").clicked() {
                changed |= Self::notes_transpose(&mut notes, &sel, 12);
            }
            if ui.small_button("-12").clicked() {
                changed |= Self::notes_transpose(&mut notes, &sel, -12);
            }
        });

        if changed {
            shared.edit(|st| {
                if let Some(tr) = st.tracks.get_mut(t) {
                    if let Some(Some(c)) = tr.clips.get_mut(s) {
                        c.midi_notes = notes;
                    }
                }
            });
            shared.sync_midi(t, s);
        }
    }
}
