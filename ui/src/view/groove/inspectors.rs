use super::super::*;

impl SessionView {
    pub(in crate::view) fn inspector_groove_step(
        &mut self,
        ui: &mut egui::Ui,
        shared: &Arc<SessionShared>,
    ) {
        Self::groove_track_color_picker(ui, shared);
        // Copias ligeras del snapshot (ParamSnap es Copy; el resto son 2 Strings).
        let (mut p, genre_name, reading, active) = match &self.groove_snap {
            Some(s) => (s.p, s.genre_name.clone(), s.reading.clone(), s.active),
            None => {
                ui.label("Cargando motor de Groove Machine…");
                return;
            }
        };

        ui.heading("Patrón / Step");
        ui.label(
            egui::RichText::new(format!("Slot {} · {}", active + 1, genre_name))
                .color(theme().accent)
                .size(11.0),
        );
        ui.separator();

        // ── Groove: swing / acento / humanize / densidad ──
        ui.label(egui::RichText::new("Groove").color(theme().accent).size(12.0));
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            let knob_i = |ui: &mut egui::Ui, label: &str, v: &mut i32| -> bool {
                let mut changed = false;
                ui.vertical(|ui| {
                    ui.set_width(56.0);
                    let mut f = *v as f32 / 100.0;
                    if widgets::knob(ui, &mut f, 0.0, 1.0, 0.0, label) {
                        *v = (f * 100.0).round().clamp(0.0, 100.0) as i32;
                        changed = true;
                    }
                    ui.label(
                        egui::RichText::new(format!("{}%", *v))
                            .size(9.0)
                            .color(theme().text_bright)
                            .monospace(),
                    );
                });
                changed
            };
            if knob_i(ui, "Swing", &mut p.swing) {
                shared.groove.set_swing(p.swing);
            }
            if knob_i(ui, "Accent", &mut p.accent) {
                shared.groove.set_accent(p.accent);
            }
            if knob_i(ui, "Human", &mut p.human) {
                shared.groove.set_human(p.human);
            }
            if knob_i(ui, "Density", &mut p.density) {
                shared.groove.set_density(p.density);
            }
        });

        ui.separator();

        // ── Extensión del patrón (VARIATION) ──
        ui.label(egui::RichText::new("Compases").color(theme().accent).size(12.0));
        ui.horizontal(|ui| {
            for (i, lbl) in GM_BARS.iter().enumerate() {
                let on = p.bars_idx == i as i32;
                if ui
                    .add(egui::Button::new(*lbl).fill(if on { theme().accent } else { theme().panel }))
                    .clicked()
                {
                    shared.groove.set_bars_idx(i as i32);
                }
            }
        });
        let bars = caja_core::session::bars_from_idx(p.bars_idx);
        if !matches!(bars, 1 | 2 | 4 | 8) {
            ui.label(egui::RichText::new(format!("Largo actual: {bars} compases")).size(10.0).color(theme().text_dim));
        }
        let empty = shared.groove.empty_new_bars();
        if ui
            .add(egui::Button::new("Compases nuevos vacíos").fill(if empty { theme().accent } else { theme().panel }))
            .on_hover_text("Activado: al alargar el patrón, los compases nuevos quedan vacíos. Los existentes nunca se modifican.")
            .clicked()
        {
            shared.groove.set_empty_new_bars(!empty);
        }

        ui.separator();

        // ── Semilla ──
        ui.label(egui::RichText::new("Semilla").color(theme().accent).size(12.0));
        ui.horizontal(|ui| {
            if ui
                .add(egui::DragValue::new(&mut p.seed).speed(1.0))
                .changed()
            {
                shared.groove.set_seed(p.seed);
            }
            if ui.button("🎲 Dado").clicked() {
                shared.groove.randomize_seed();
            }
        });

        ui.separator();

        // ── Género: combo + siguiente/anterior (FOLLOW) ──
        ui.label(egui::RichText::new("Género").color(theme().accent).size(12.0));
        let genres = self.groove_genres.clone();
        let cur_label = genres
            .get(p.genre.max(0) as usize)
            .cloned()
            .unwrap_or_else(|| genre_name.clone());
        let families: Vec<String> = self
            .groove_snap
            .as_ref()
            .map(|s| s.genre_families.clone())
            .unwrap_or_default();
        egui::ComboBox::from_id_source("gm_genre")
            .selected_text(cur_label)
            .width(180.0)
            .height(420.0)
            .show_ui(ui, |ui| {
                // Agrupar por familia sin alterar los índices: el índice es el
                // valor del parámetro Género y lo usan los proyectos guardados
                // y el FOLLOW del MK3.
                if families.len() != genres.len() {
                    // Snapshot sin datos de familia: lista plana como antes.
                    for (i, g) in genres.iter().enumerate() {
                        if ui.selectable_label(p.genre == i as i32, g).clicked() {
                            shared.groove.set_genre(i);
                        }
                    }
                } else {
                    let mut orden: Vec<&str> = Vec::new();
                    for fam in &families {
                        if !orden.contains(&fam.as_str()) {
                            orden.push(fam.as_str());
                        }
                    }
                    for fam in orden {
                        ui.separator();
                        ui.label(egui::RichText::new(fam).color(theme().accent).size(10.0).strong());
                        for (i, g) in genres.iter().enumerate() {
                            if families[i].as_str() != fam {
                                continue;
                            }
                            if ui.selectable_label(p.genre == i as i32, g).clicked() {
                                shared.groove.set_genre(i);
                            }
                        }
                    }
                }
            });
        ui.horizontal(|ui| {
            let b = ui.button("◀ Anterior");
            if b.hovered() {
                ui.ctx().data_mut(|d| {
                    d.insert_temp(
                        egui::Id::new("hover_hint"),
                        "Género anterior (Groove)".to_string(),
                    )
                });
            }
            if b.clicked() {
                shared.groove.cycle_genre(-1);
            }
            let b = ui.button("Siguiente ▶");
            if b.hovered() {
                ui.ctx().data_mut(|d| {
                    d.insert_temp(
                        egui::Id::new("hover_hint"),
                        "Siguiente género (Groove)".to_string(),
                    )
                });
            }
            if b.clicked() {
                shared.groove.cycle_genre(1);
            }
        });

        ui.separator();

        // ── Generar desde frase (ERASE) / Regenerar (RESTART) ──
        ui.label(egui::RichText::new("Generar").color(theme().accent).size(12.0));
        let te = ui.add(
            egui::TextEdit::singleline(&mut self.groove_phrase)
                .hint_text("ej: techno 132 bpm con fill 4 compases")
                .desired_width(f32::INFINITY),
        );
        if te.hovered() {
            ui.ctx().data_mut(|d| {
                d.insert_temp(
                    egui::Id::new("hover_hint"),
                    "Frase para generar patrón Groove".to_string(),
                )
            });
        }
        ui.horizontal(|ui| {
            let b = ui.button("✏ Generar");
            if b.hovered() {
                ui.ctx().data_mut(|d| {
                    d.insert_temp(
                        egui::Id::new("hover_hint"),
                        "Generar patrón desde la frase".to_string(),
                    )
                });
            }
            if b.clicked() {
                let ph = self.groove_phrase.clone();
                shared.groove.generate(&ph);
            }
            let b = ui.button("🔄 Regenerar");
            if b.hovered() {
                ui.ctx().data_mut(|d| {
                    d.insert_temp(
                        egui::Id::new("hover_hint"),
                        "Regenerar patrón con la semilla actual".to_string(),
                    )
                });
            }
            if b.clicked() {
                shared.groove.reroll(true);
            }
        });

        ui.separator();

        // ── Export (STAR) ──
        let b = ui.button("💾 Exportar .mid");
        if b.hovered() {
            ui.ctx().data_mut(|d| {
                d.insert_temp(
                    egui::Id::new("hover_hint"),
                    "Exportar patrón Groove a MIDI".to_string(),
                )
            });
        }
        if b.clicked() {
            self.msg = match shared.groove.export_midi(false, false) {
                Ok(path) => format!("MIDI guardado en {}", path.display()),
                Err(e) => format!("⚠ Export: {}", e),
            };
        }

        // ── Lectura del patrón (lo que Caja describe en palabras) ──
        if !reading.is_empty() {
            ui.separator();
            ui.label(egui::RichText::new("Lectura").color(theme().accent).size(12.0));
            ui.label(egui::RichText::new(reading).color(theme().text_dim).size(10.0));
        }
    }
}

// ════════════════════════════════════════════════════════════════════════
//  Fase 4C.2 — Inspector de Groove Machine: Pad + Biblioteca
//  Equivale a la pestaña Library de Caja: carpeta raíz, RAM, duración
//  máxima y bandeja de "Sin clasificar" con asignación manual.
// ════════════════════════════════════════════════════════════════════════

impl SessionView {
    #[allow(dead_code)]
    pub(in crate::view) fn inspector_groove_pad(
        &mut self,
        ui: &mut egui::Ui,
        shared: &Arc<SessionShared>,
    ) {
        use caja_core::pieces::{PAD_ORDER, PIECES};
        use lanzadera_engine::caja_drums::library_state;

        let pad_idx = self.groove_sel_pad.min(24);

        ui.heading(format!(
            "Pad {} · {}",
            pad_idx + 1,
            groove_pad_name(pad_idx)
        ));
        ui.separator();

        // ── Parámetros del pad (knobs analógicos) ──
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(10.0, 6.0);
            ui.vertical(|ui| {
                ui.set_width(54.0);
                widgets::knob(
                    ui,
                    &mut self.groove_pad_gain[pad_idx],
                    0.0,
                    2.0,
                    1.0,
                    "Gain",
                );
                ui.label(
                    egui::RichText::new(format!("{:.2}×", self.groove_pad_gain[pad_idx]))
                        .size(9.0)
                        .color(theme().text_dim)
                        .monospace(),
                );
            });
            ui.vertical(|ui| {
                ui.set_width(54.0);
                widgets::knob(ui, &mut self.groove_pad_pan[pad_idx], -1.0, 1.0, 0.0, "Pan");
                ui.label(
                    egui::RichText::new(format!("{:+.2}", self.groove_pad_pan[pad_idx]))
                        .size(9.0)
                        .color(theme().text_dim)
                        .monospace(),
                );
            });
            ui.checkbox(&mut self.groove_pad_mute[pad_idx], "Mute");
        });

        ui.separator();

        // ══ BIBLIOTECA (pestaña Library de Caja) ══
        ui.label(
            egui::RichText::new("📁 Biblioteca de muestras")
                .color(theme().accent)
                .size(13.0),
        );

        let lib = library_state::shared();
        let mut g = lib.lock().unwrap_or_else(|e| e.into_inner());

        // ── Carpeta raíz ──
        ui.label(
            egui::RichText::new("Carpeta de one-shots")
                .color(theme().text_dim)
                .size(11.0),
        );
        ui.add(
            egui::TextEdit::singleline(&mut self.groove_root_input)
                .hint_text(&g.root)
                .desired_width(f32::INFINITY),
        );
        ui.horizontal(|ui| {
            if ui.button("✔ Aplicar").clicked() {
                let r = self.groove_root_input.clone();
                if !r.trim().is_empty() {
                    g.set_root(&r);
                    shared.edit(|st| st.groove_samples_root = r.clone());
                    self.dirty = true;
                }
            }
            if ui.button("📁 Usar la del Browser").clicked() {
                let r = self.browser_path.to_string_lossy().to_string();
                self.groove_root_input = r.clone();
                g.set_root(&r);
                shared.edit(|st| st.groove_samples_root = r.clone());
                self.dirty = true;
            }
            if ui.button("🔄").on_hover_text("Re-escanear").clicked() {
                g.request_rescan();
            }
        });
        ui.label(
            egui::RichText::new(format!("Activa: {}", g.root))
                .color(theme().text_dim)
                .size(9.0),
        );

        ui.separator();

        // ── Límites: RAM y duración (knobs analógicos) ──
        let mut cap = g.bank_cap as i32;
        let mut maxlen = g.max_len_ms as i32;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(10.0, 6.0);
            ui.vertical(|ui| {
                ui.set_width(58.0);
                let mut f = cap as f32;
                if widgets::knob(ui, &mut f, 8.0, 128.0, 16.0, "RAM") {
                    cap = f.round().clamp(8.0, 128.0) as i32;
                    g.set_bank_cap(cap as usize);
                }
                ui.label(
                    egui::RichText::new(format!("{}", cap))
                        .size(9.0)
                        .color(theme().text_dim)
                        .monospace(),
                );
            });
            ui.vertical(|ui| {
                ui.set_width(58.0);
                let mut f = maxlen as f32;
                if widgets::knob(ui, &mut f, 0.0, 8000.0, 0.0, "Max ms") {
                    maxlen = f.round().clamp(0.0, 8000.0) as i32;
                    g.set_max_len_ms(maxlen.max(0) as u32);
                }
                ui.label(
                    egui::RichText::new(format!("{}", maxlen))
                        .size(9.0)
                        .color(theme().text_dim)
                        .monospace(),
                );
            });
        });
        ui.label(
            egui::RichText::new("0 = sin límite · ~1500-2000 ms deja solo one-shots")
                .color(theme().text_dim)
                .size(9.0),
        );

        ui.separator();

        // ── Estadísticas ──
        ui.label(
            egui::RichText::new(format!(
                "{} archivos · {} clasificadas · {} sin clasificar",
                g.files.len(),
                g.total_classified(),
                g.unclassified().len()
            ))
            .size(10.0),
        );
        ui.label(
            egui::RichText::new(format!(
                "{} cargadas · {} excluidas por duración",
                g.total_loaded(),
                g.skipped_long
            ))
            .color(theme().text_dim)
            .size(10.0),
        );

        ui.separator();

        // Se aplican al final, ya sin el candado de la biblioteca.
        let mut manual_pin: Option<Option<String>> = None;
        let mut reset_pad = false;
        if g.manual_for(pad_idx).is_some() {
            reset_pad = ui
                .button("Restaurar banco de la carpeta")
                .on_hover_text("Quita las muestras agregadas o editadas a mano en este pad")
                .clicked();
        }

        // ── Muestras del pad seleccionado ──
        let cell = g.lib.cells.get(pad_idx).cloned().unwrap_or_default();
        let current_pin = g.pins.get(pad_idx).and_then(|p| p.clone());
        egui::CollapsingHeader::new(format!("Muestras de este pad ({})", cell.len()))
            .default_open(true)
            .show(ui, |ui| {
                ui.label(egui::RichText::new("Clic: seleccionar/escuchar · Doble clic: fijar muestra al pad").size(9.0).color(theme().text_dim));
                egui::ScrollArea::vertical()
                    .max_height(180.0)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let mut set_pin: Option<Option<(usize, String)>> = None;
                        let mut audition: Option<String> = None;
                        for (i, rel) in cell.iter().take(300).enumerate() {
                            let name = std::path::Path::new(rel)
                                .file_name()
                                .map(|s| s.to_string_lossy().to_string())
                                .unwrap_or_else(|| rel.clone());
                            let is_pin = current_pin.as_ref().map(|(_, p)| p == rel).unwrap_or(false);
                            let label = if is_pin { format!("▶ {}", name) } else { name.clone() };
                            let resp = ui.selectable_label(is_pin, egui::RichText::new(label).size(10.0));
                            if resp.clicked() {
                                set_pin = Some(Some((i, rel.clone())));
                                audition = Some(rel.clone());
                            }
                            if resp.double_clicked() {
                                set_pin = Some(Some((i, rel.clone())));
                                audition = Some(rel.clone());
                                self.msg = format!("Pad {}: muestra fijada ({})", pad_idx + 1, name);
                            }
                            resp.on_hover_text(rel);
                        }
                        if cell.is_empty() {
                            ui.label(egui::RichText::new("Sin muestras asignadas a este pad.").size(10.0).color(theme().text_dim));
                        }
                        drop(current_pin);
                        let mut audition_path: Option<String> = None;
                        if let Some(pin) = set_pin {
                            if let Some((_, ref relp)) = pin {
                                // construir ruta absoluta para preview
                                let root = g.root.clone();
                                let pth = std::path::Path::new(relp);
                                let full = if pth.is_absolute() { pth.to_path_buf() } else { std::path::PathBuf::from(&root).join(relp) };
                                audition_path = Some(full.to_string_lossy().to_string());
                            }
                            manual_pin = Some(pin.as_ref().map(|(_, rel)| rel.clone()));
                            g.set_pin(pad_idx, pin);
                            g.pins_dirty = true;
                            g.dirty = true;
                            g.save();
                            g.request_rescan();
                        }
                        if audition.is_some() && audition_path.is_none() {
                            if let Some(relp) = audition {
                                let root = g.root.clone();
                                let pth = std::path::Path::new(&relp);
                                let full = if pth.is_absolute() { pth.to_path_buf() } else { std::path::PathBuf::from(&root).join(&relp) };
                                audition_path = Some(full.to_string_lossy().to_string());
                            }
                        }
                        if let Some(ap) = audition_path {
                            // Preview rápido fuera del motor (no bloqueante).
                            std::thread::spawn(move || {
                                // Intentar paplay/aplay/ffplay; ignorar errores.
                                let _ = std::process::Command::new("paplay").arg(&ap).status()
                                    .or_else(|_| std::process::Command::new("aplay").arg("-q").arg(&ap).status())
                                    .or_else(|_| std::process::Command::new("ffplay").args(["-nodisp","-autoexit","-loglevel","quiet", &ap]).status());
                            });
                        }
                    });
            });

        // ── Bandeja de SIN CLASIFICAR con asignación manual ──
        let total_unclass = g.unclassified().len();
        egui::CollapsingHeader::new(format!("⚠ Muestras sin categoría ({})", total_unclass))
            .default_open(true)
            .show(ui, |ui| {
                ui.label(
                    egui::RichText::new("Elige el pad donde debe ir cada muestra.")
                        .color(theme().text_dim)
                        .size(9.0),
                );

                let row_h = 22.0;
                let mut action: Option<(String, usize)> = None;

                egui::ScrollArea::vertical()
                    .max_height(240.0)
                    .auto_shrink([false, false])
                    .show_rows(ui, row_h, total_unclass, |ui, range| {
                        for i in range {
                            let rel = g.unclassified()[i].clone();
                            let name = std::path::Path::new(&rel)
                                .file_name()
                                .map(|s| s.to_string_lossy().to_string())
                                .unwrap_or_else(|| rel.clone());
                            ui.horizontal(|ui| {
                                ui.label(egui::RichText::new(trunc(&name, 26)).size(10.0))
                                    .on_hover_text(&rel);
                                egui::ComboBox::from_id_source(("gm_assign_inspector", pad_idx, i))
                                    .selected_text("pad ▾")
                                    .width(84.0)
                                    .show_ui(ui, |ui| {
                                        for p in 0..16 {
                                            let lbl =
                                                format!("{} {}", p + 1, groove_pad_name(p));
                                            if ui.selectable_label(false, lbl).clicked() {
                                                action = Some((rel.clone(), p));
                                            }
                                        }
                                    });
                            });
                        }
                    });

                if let Some((rel, pad)) = action {
                    g.assign_to_pad(&rel, pad);
                    g.request_rescan();
                    self.msg = format!("Groove: muestra asignada a pad {}", pad + 1);
                }
            });

        // ── Asignaciones manuales activas ──
        let n_assign = g.assign.len();
        if n_assign > 0 {
            egui::CollapsingHeader::new(format!("Asignaciones manuales ({})", n_assign))
                .default_open(false)
                .show(ui, |ui| {
                    let mut remove: Option<String> = None;
                    egui::ScrollArea::vertical()
                        .max_height(150.0)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            for (rel, pad) in g.assign.clone() {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "→ pad {} · {}",
                                            pad + 1,
                                            trunc(&rel, 24)
                                        ))
                                        .size(9.0),
                                    );
                                    if crate::icons::small_icon_button(
                                        ui,
                                        crate::icons::Icon::Close,
                                        "Quitar",
                                    )
                                    .clicked()
                                    {
                                        remove = Some(rel);
                                    }
                                });
                            }
                        });
                    if let Some(rel) = remove {
                        g.unassign(&rel);
                    }
                });
        }
        drop(g);
        if let Some(pin) = manual_pin {
            shared.set_manual_pin(pad_idx, pin);
        }
        if reset_pad {
            self.history_push_now(shared);
            shared.reset_pad_samples(pad_idx);
            self.groove_wave_cache_pad[pad_idx] = usize::MAX;
            self.groove_wave_cache[pad_idx] = None;
            self.dirty = true;
        }
    }
}

/// Paleta cíclica para pads/muestras del Groove Machine.
/// Colores distintos por pad para identificación visual rápida.
pub(in crate::view) const PAD_PALETTE: [egui::Color32; 16] = [
    egui::Color32::from_rgb(232, 92, 92),   // rojo
    egui::Color32::from_rgb(240, 152, 72),  // naranja
    egui::Color32::from_rgb(232, 208, 88),  // amarillo
    egui::Color32::from_rgb(140, 216, 108), // lima
    egui::Color32::from_rgb(96, 208, 176),  // menta
    egui::Color32::from_rgb(96, 176, 232),  // cian
    egui::Color32::from_rgb(152, 132, 232), // violeta
    egui::Color32::from_rgb(224, 120, 200), // magenta
    egui::Color32::from_rgb(255, 120, 160), // rosa
    egui::Color32::from_rgb(120, 220, 255), // celeste
    egui::Color32::from_rgb(190, 255, 120), // lima clara
    egui::Color32::from_rgb(255, 184, 120), // durazno
    egui::Color32::from_rgb(170, 160, 255), // lavanda
    egui::Color32::from_rgb(120, 255, 210), // turquesa
    egui::Color32::from_rgb(255, 220, 140), // oro suave
    egui::Color32::from_rgb(210, 140, 255), // púrpura
];

// ════════════════════════════════════════════════════════════════════════
//  Inspector de celda de batería (modo Mixer, y Step en vista Rack/EVENT)
// ════════════════════════════════════════════════════════════════════════
impl SessionView {
    pub(in crate::view) fn inspector_groove_cell(
        &mut self,
        ui: &mut egui::Ui,
        shared: &Arc<SessionShared>,
    ) {
        Self::groove_track_color_picker(ui, shared);
        use caja_core::pieces::{PAD_ORDER, PIECES};
        use lanzadera_engine::caja_drums::library_state;

        let pad = self.groove_sel_pad.min(24);
        let pc = PAD_ORDER[pad];
        let note = self
            .groove_snap
            .as_ref()
            .map(|s| s.notes[pc])
            .unwrap_or(36 + pad as u8);

        ui.heading(format!("Pad {} · {}", pad + 1, groove_pad_name(pad)));
        ui.label(
            egui::RichText::new(format!("Pieza {} · nota MIDI {}", pc, note))
                .color(theme().text_dim)
                .size(10.0),
        );
        ui.separator();

        // ── Mezcla de la celda (conectada al GrooveKit) ──
        let kit = shared.kit.clone();
        let cfg = kit.snapshot_cfg();
        let c = cfg[pad].clone();
        let bank_len = shared.caja_store.bank_len[pad].load(std::sync::atomic::Ordering::Relaxed) as usize;
        let pin_missing = shared.caja_store.pin_missing[pad].load(std::sync::atomic::Ordering::Relaxed);
        let uses_synth = bank_len == 0 || pin_missing;
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Mezcla").color(theme().accent).size(12.0));
            if uses_synth {
                ui.add(egui::Label::new(egui::RichText::new("SYNTH").size(10.0).strong().color(theme().accent_gold)).sense(egui::Sense::hover()))
                    .on_hover_text("Esta celda usa el sintetizador interno (sin muestras asignadas)");
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(12.0, 6.0);
            ui.vertical(|ui| {
                ui.set_width(64.0);
                let gain_lin = c.gain_linear();
                let mut gain_norm = (gain_lin / 2.0).clamp(0.0, 1.0);
                if widgets::knob(ui, &mut gain_norm, 0.0, 1.0, 0.5, "Gain") {
                    let lin = gain_norm * 2.0;
                    kit.set_gain(pad, (lin.clamp(0.0, 2.0) * 1000.0).round() as u16);
                }
                let db = if gain_lin <= 0.0001 {
                    "-inf".to_string()
                } else {
                    format!("{:+.1}dB", 20.0 * gain_lin.log10())
                };
                ui.label(
                    egui::RichText::new(db)
                        .size(9.0)
                        .color(theme().text_dim)
                        .monospace(),
                );
            });
            ui.vertical(|ui| {
                ui.set_width(64.0);
                let mut pan = c.pan_norm();
                if widgets::knob(ui, &mut pan, -1.0, 1.0, 0.0, "Pan") {
                    kit.set_pan(pad, (pan.clamp(-1.0, 1.0) * 1000.0).round() as i16);
                }
                ui.label(
                    egui::RichText::new(format!("{:+.0}", pan * 100.0))
                        .size(9.0)
                        .color(theme().text_dim)
                        .monospace(),
                );
            });
        });

        ui.horizontal(|ui| {
            let mut mute = c.mute;
            if ui.checkbox(&mut mute, "Mute").changed() {
                kit.set_mute(pad, mute);
            }
            let mut solo = c.solo;
            if ui.checkbox(&mut solo, "Solo").changed() {
                kit.set_solo(pad, solo);
            }
        });

        if uses_synth {
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(12.0, 6.0);
                ui.vertical(|ui| {
                    ui.set_width(64.0);
                    let mut tone = c.tone.clamp(0.0, 1.0);
                    if widgets::knob(ui, &mut tone, 0.0, 1.0, 0.5, "Tono") {
                        kit.set_tone(pad, tone);
                    }
                    ui.label(egui::RichText::new(format!("{:.0}%", tone * 100.0)).size(9.0).color(theme().text_dim).monospace());
                });
                ui.vertical(|ui| {
                    ui.set_width(64.0);
                    let mut punch = c.punch.clamp(0.0, 1.0);
                    if widgets::knob(ui, &mut punch, 0.0, 1.0, 0.5, "Punch") {
                        kit.set_punch(pad, punch);
                    }
                    ui.label(egui::RichText::new(format!("{:.0}%", punch * 100.0)).size(9.0).color(theme().text_dim).monospace());
                });
            });
        }

        ui.separator();

        // ── Muestra actual / pin / cambio por celda ──
        let (cell, loaded) = {
            let lib = library_state::shared();
            let g = lib.lock().unwrap_or_else(|e| e.into_inner());
            let cell = g.lib.cells.get(pad).cloned().unwrap_or_default();
            let loaded = g.loaded.get(pad).copied().unwrap_or(0);
            (cell, loaded)
        };
        ui.label(
            egui::RichText::new("Muestra actual")
                .color(theme().accent)
                .size(12.0),
        );
        let live = kit.snapshot_live();
        let slot = live.get(pad).map(|l| l.slot as usize).unwrap_or(0);
        ui.label(
            egui::RichText::new(format!("Slot {}/{}", slot + 1, 8))
                .color(theme().text_dim)
                .size(10.0),
        );
        ui.horizontal(|ui| {
            if ui.button("🎲 Dado").clicked() {
                kit.roll_slot(pad);
            }
        });
        egui::Grid::new("gm_slot_grid")
            .spacing(vec2(4.0, 2.0))
            .show(ui, |ui| {
                for s in 0..8u8 {
                    if ui
                        .selectable_label(slot == s as usize, format!("{}", s + 1))
                        .clicked()
                    {
                        kit.set_active_slot(pad, s);
                    }
                    if (s + 1) % 4 == 0 {
                        ui.end_row();
                    }
                }
            });

        ui.label(
            egui::RichText::new("Muestra bloqueada (pin)")
                .color(theme().accent)
                .size(12.0),
        );
        let pin_label = c.pin.as_deref().unwrap_or("(ninguna)").to_string();
        ui.label(
            egui::RichText::new(trunc(&pin_label, 28))
                .color(theme().text_dim)
                .size(10.0),
        );
        if ui.button("Fijar la muestra actual").clicked() {
            if let Some(rel) = cell.get(slot).cloned() {
                kit.set_pin(pad, Some(rel.clone()));
                kit.set_lock(pad, caja_core::kit::P_SAMPLE, true);
                shared.caja_store.pin_idx[pad]
                    .store(slot as i32, std::sync::atomic::Ordering::Relaxed);
                shared.caja_store.pin_missing[pad]
                    .store(false, std::sync::atomic::Ordering::Relaxed);
                let rel_bg = rel.clone();
                std::thread::spawn(move || {
                    let lib = lanzadera_engine::caja_drums::library_state::shared();
                    let mut g = lib.lock().unwrap_or_else(|e| e.into_inner());
                    g.set_pin(pad, Some((slot, rel_bg)));
                    g.save();
                });
                self.msg = format!("Muestra fijada: {}", rel);
            } else {
                self.msg = "No hay muestra actual para fijar".to_string();
            }
        }
        if c.pin.is_some() && ui.button("Desbloquear").clicked() {
            kit.set_pin(pad, None);
            kit.set_lock(pad, caja_core::kit::P_SAMPLE, false);
            shared.caja_store.pin_idx[pad].store(-1, std::sync::atomic::Ordering::Relaxed);
            shared.caja_store.pin_missing[pad].store(false, std::sync::atomic::Ordering::Relaxed);
            std::thread::spawn(move || {
                let lib = lanzadera_engine::caja_drums::library_state::shared();
                let mut g = lib.lock().unwrap_or_else(|e| e.into_inner());
                g.set_pin(pad, None);
                g.save();
            });
            self.msg = "Pin quitado".to_string();
        }

        ui.separator();
        ui.label(
            egui::RichText::new("Cambio de muestra")
                .color(theme().accent)
                .size(12.0),
        );
        ui.horizontal_wrapped(|ui| {
            for (bars, lbl) in [
                (0u8, "Al toque"),
                (1, "1c"),
                (2, "2c"),
                (3, "3c"),
                (4, "4c"),
            ] {
                let on = c.rate == bars;
                if ui
                    .add(egui::Button::new(lbl).fill(if on { theme().accent } else { theme().panel }))
                    .on_hover_text(if bars == 0 {
                        "Cambia en cada golpe".to_string()
                    } else {
                        format!("Cada {} compases", bars)
                    })
                    .clicked()
                {
                    kit.set_rate(pad, bars);
                }
            }
        });

        ui.separator();
        // ── Muestras asignadas (al final, sin síntesis por celda en PARAMS) ──
        ui.label(
            egui::RichText::new(format!("Muestras · {} cargadas de {}", loaded, cell.len()))
                .color(theme().accent)
                .size(12.0),
        );
        egui::ScrollArea::vertical()
            .id_source("gm_cell_samples")
            .max_height(140.0)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for rel in cell.iter().take(120) {
                    let name = std::path::Path::new(rel)
                        .file_name()
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or_else(|| rel.clone());
                    ui.label(egui::RichText::new(trunc(&name, 30)).size(9.0))
                        .on_hover_text(rel);
                }
                if cell.is_empty() {
                    ui.label(
                        egui::RichText::new("Sin muestras asignadas")
                            .color(theme().text_dim)
                            .size(10.0),
                    );
                }
            });
    }
}

/// Paso actual del motor de Groove Machine (0..15, 255 = parado).
///
/// Doble fuente: `caja_sched.current_step` es el canal que publica el hilo
/// de audio del scheduler de Caja; `rt.groove_step()` queda como fallback
/// por compatibilidad. Así el playhead funciona sin depender de que el
/// audio escriba en RtStore.
pub(in crate::view) fn groove_head(shared: &SessionShared) -> u8 {
    let c = shared
        .caja_sched
        .current_step
        .load(std::sync::atomic::Ordering::Relaxed);
    if c != 255 {
        c
    } else {
        shared.rt.groove_step()
    }
}

// ════════════════════════════════════════════════════════════════════════
//  Fase 4D — Modo CHORDS (Library): inspector de celda
//
//  Equivalencias con el MK3:
//    PITCH / MOD / PERFORM FX / NOTES = All roll · All lock · Todos 4c · Todos golpe
//    GROUP / AUTO / LOCK / NOTE REPEAT = locks de Muestra · Pitch · Decay · Filtro
// ════════════════════════════════════════════════════════════════════════
impl SessionView {
    pub(in crate::view) fn inspector_groove_chords(
        &mut self,
        ui: &mut egui::Ui,
        shared: &Arc<SessionShared>,
    ) {
        Self::groove_track_color_picker(ui, shared);
        use caja_core::kit::{is_lock, ParamCfg, P_DECAY, P_FILTER, P_PITCH, P_SAMPLE};
        use caja_core::pieces::{PAD_ORDER, PIECES};
        use lanzadera_engine::caja_drums::engine::{cutoff_hz, decay_seconds, pitch_semitones};

        let pad = self.groove_sel_pad.min(24);
        let kit = shared.kit.clone();
        let cfg = kit.snapshot_cfg();
        let c = cfg[pad].clone();
        let mode = kit.snapshot_live().get(pad).map(|l| l.mode).unwrap_or(0);
        let current = shared.chords_current_sample(pad);
        let _bank = shared.chords_bank(pad);

        ui.heading("SAMPLES · Biblioteca");
        ui.label(
            egui::RichText::new(format!("Pad {} · {}", pad + 1, groove_pad_name(pad)))
                .color(theme().accent)
                .size(11.0),
        );
        ui.separator();

        self.groove_cell_synth(ui, shared);
        ui.separator();

        // ── Banco de la celda (clic = fijar + escuchar) ──
        ui.separator();
        // ── Acciones globales / cambio de muestra de celda (debajo de síntesis) ──
        ui.label(
            egui::RichText::new("Todas las celdas")
                .color(theme().accent)
                .size(12.0),
        );
        ui.horizontal_wrapped(|ui| {
            if ui.button("🎲 All roll").clicked() {
                shared.chords_all_roll();
                self.msg = "All roll: las celdas vuelven a tirar el dado".to_string();
            }
            if ui.button("🔒 All lock").clicked() {
                shared.chords_all_lock();
                self.msg = "All lock: kit congelado".to_string();
            }
            if ui.button("💥 Todos golpe").clicked() {
                for p in 0..lanzadera_engine::groove_kit::NUM_CELLS as u8 {
                    shared.apply_control(ControlCmd::LivePadOn { pad: p, vel: 100 });
                }
            }
        });
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new("Cambio de muestra de la celda")
                .color(theme().accent)
                .size(12.0),
        );
        ui.label(
            egui::RichText::new("Cada cuánto re-tira el dado de muestra (por defecto 4c)")
                .size(10.0)
                .color(theme().text_dim),
        );
        ui.horizontal_wrapped(|ui| {
            for (bars, lbl) in [
                (0u8, "Al toque"),
                (1, "1c"),
                (2, "2c"),
                (3, "3c"),
                (4, "4c"),
            ] {
                let on = c.rate == bars;
                let tip = if bars == 0 {
                    "Cambia la muestra en cada golpe (dado activo)".to_string()
                } else {
                    format!("Re-tirar el dado cada {} compases", bars)
                };
                if ui
                    .add(egui::Button::new(lbl).fill(if on { theme().accent } else { theme().panel }))
                    .on_hover_text(tip)
                    .clicked()
                {
                    shared.kit.set_rate(pad, bars);
                    self.msg = if bars == 0 {
                        "Muestra: al toque".to_string()
                    } else {
                        format!("Muestra: cambia cada {} compases", bars)
                    };
                }
            }
        });

        self.groove_cell_samples(ui, shared);
    }

    /// Síntesis por celda (muestra, pitch, decay, filtro) del pad seleccionado.
    fn groove_cell_synth(&mut self, ui: &mut egui::Ui, shared: &Arc<SessionShared>) {
        use caja_core::kit::{is_lock, ParamCfg, P_DECAY, P_FILTER, P_PITCH, P_SAMPLE};
        use lanzadera_engine::caja_drums::engine::{cutoff_hz, decay_seconds, pitch_semitones};
        let pad = self.groove_sel_pad.min(24);
        let kit = shared.kit.clone();
        let c = kit.snapshot_cfg()[pad].clone();
        let mode = kit.snapshot_live().get(pad).map(|l| l.mode).unwrap_or(0);
        // ── Síntesis por celda (arriba) con locks alrededor de cada parámetro ──
        ui.label(
            egui::RichText::new("Síntesis por celda")
                .color(theme().accent)
                .size(12.0),
        );
        ui.label(
            egui::RichText::new("Lock por parámetro: brillante/bloqueado = no varía; dado = cambia con aleatoriedad")
                .color(theme().text_dim).size(9.0),
        );
        let mut param = c.param;
        let mut changes: Vec<(usize, ParamCfg)> = Vec::new();
        for (idx, lbl) in [
            (P_SAMPLE, "Muestra"),
            (P_PITCH, "Pitch"),
            (P_DECAY, "Decay"),
            (P_FILTER, "Filtro"),
        ] {
            let center = param[idx].base as f32 / 1000.0;
            let readout = match idx {
                P_SAMPLE => format!("recorre el {} % del banco", (param[idx].range / 10).max(1)),
                P_PITCH => format!("{:+.1} semitonos", pitch_semitones(center)),
                P_DECAY => match decay_seconds(center) {
                    Some(s) => format!("{:.0} ms", s * 1000.0),
                    None => "sin recorte".to_string(),
                },
                _ => match cutoff_hz(center) {
                    Some(h) => format!("{:.0} Hz", h),
                    None => "abierto".to_string(),
                },
            };
            ui.horizontal(|ui| {
                let locked = is_lock(mode, idx);
                let lock_txt = if locked { "🔒" } else { "🎲" };
                if ui
                    .selectable_label(locked, lock_txt)
                    .on_hover_text(if locked {
                        format!("{} bloqueado (click para soltar)", lbl)
                    } else {
                        format!("{} en dado (click para bloquear)", lbl)
                    })
                    .clicked()
                {
                    shared.chords_toggle_lock(pad, idx);
                    let target = if idx == P_SAMPLE { 255 } else { idx as u8 };
                    shared
                        .mk3_chords_param
                        .store(target, std::sync::atomic::Ordering::Relaxed);
                }
                ui.label(
                    egui::RichText::new(format!("{} · {}", lbl, readout))
                        .color(theme().text_dim)
                        .size(11.0),
                );
            });
            let mut base = i32::from(param[idx].base);
            let mut range = i32::from(param[idx].range);
            let mut prob = i32::from(param[idx].prob);
            let mut dirty = false;
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                let int_knob = |ui: &mut egui::Ui, label: &str, v: &mut i32| -> bool {
                    let mut changed = false;
                    ui.vertical(|ui| {
                        ui.set_width(48.0);
                        let mut f = *v as f32 / 1000.0;
                        if widgets::knob(ui, &mut f, 0.0, 1.0, 0.0, label) {
                            *v = (f * 1000.0).round().clamp(0.0, 1000.0) as i32;
                            changed = true;
                        }
                        ui.label(
                            egui::RichText::new(format!("{}", *v))
                                .size(9.0)
                                .color(theme().text_dim)
                                .monospace(),
                        );
                    });
                    changed
                };
                dirty |= int_knob(ui, "base", &mut base);
                dirty |= int_knob(ui, "rango", &mut range);
                dirty |= int_knob(ui, "prob‰", &mut prob);
            });
            if dirty {
                param[idx] = ParamCfg {
                    base: base.clamp(0, 1000) as u16,
                    range: range.clamp(0, 1000) as u16,
                    prob: prob.clamp(0, 1000) as u16,
                };
                changes.push((idx, param[idx]));
            }
        }
        for (idx, pc) in changes {
            kit.set_param(pad, idx, pc);
        }

    }

    /// Muestra actual, banco de la celda y favoritos del pad seleccionado.
    fn groove_cell_samples(&mut self, ui: &mut egui::Ui, shared: &Arc<SessionShared>) {
        let pad = self.groove_sel_pad.min(24);
        let c = shared.kit.snapshot_cfg()[pad].clone();
        let current = shared.chords_current_sample(pad);
        ui.separator();
        // ── Muestra actual: dado, fijar, favorito ──
        ui.label(egui::RichText::new("Muestra").color(theme().accent).size(12.0));
        let label = current
            .clone()
            .unwrap_or_else(|| "(sin muestras cargadas)".to_string());
        ui.label(
            egui::RichText::new(trunc(&label, 34))
                .color(theme().text_dim)
                .size(10.0),
        )
        .on_hover_text(&label);
        let pinned = c.pin.clone();
        ui.horizontal_wrapped(|ui| {
            if ui
                .button("🎲 Dado")
                .on_hover_text("Otra muestra de la celda")
                .clicked()
            {
                shared.chords_roll(pad);
                shared.apply_control(ControlCmd::LivePadOn {
                    pad: pad as u8,
                    vel: 100,
                });
            }
            if ui
                .button("📌 Fijar")
                .on_hover_text("Deja sonando esta muestra")
                .clicked()
            {
                self.msg = match shared.chords_pin_current(pad) {
                    Some(rel) => format!("Fijada {}", rel),
                    None => "No hay muestra que fijar".to_string(),
                };
            }
            if pinned.is_some() && ui.button("✕ Quitar pin").clicked() {
                shared.chords_unpin(pad);
            }
            if let Some(rel) = current.clone() {
                let fav = shared.chords_is_favorite(&rel);
                let caption = if fav {
                    "★ Quitar fav"
                } else {
                    "☆ Favorito"
                };
                if ui.button(caption).clicked() {
                    shared.chords_toggle_favorite(&rel);
                }
            }
        });

        let bank = shared.chords_bank(pad);
        egui::CollapsingHeader::new(format!("Banco de la celda ({})", bank.len()))
            .default_open(false)
            .show(ui, |ui| {
                let mut pick: Option<String> = None;
                egui::ScrollArea::vertical()
                    .id_source("gm_chords_bank")
                    .max_height(180.0)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for rel in bank.iter().take(200) {
                            let name = std::path::Path::new(rel)
                                .file_name()
                                .map(|s| s.to_string_lossy().to_string())
                                .unwrap_or_else(|| rel.clone());
                            let is_cur = current.as_deref() == Some(rel.as_str());
                            let fill = if is_cur {
                                theme().accent.gamma_multiply(0.35)
                            } else {
                                theme().panel
                            };
                            if ui
                                .add(
                                    egui::Button::new(
                                        egui::RichText::new(trunc(&name, 30)).size(10.0),
                                    )
                                    .fill(fill),
                                )
                                .on_hover_text(rel)
                                .clicked()
                            {
                                pick = Some(rel.clone());
                            }
                        }
                        if bank.is_empty() {
                            ui.label(
                                egui::RichText::new(
                                    "Sin muestras: usando el sintetizador interno",
                                )
                                .color(theme().text_dim)
                                .size(10.0),
                            );
                        }
                    });
                if let Some(rel) = pick {
                    if shared.chords_pin(pad, &rel) {
                        shared.apply_control(ControlCmd::LivePadOn {
                            pad: pad as u8,
                            vel: 100,
                        });
                        self.msg = format!("Fijada {}", rel);
                    } else {
                        self.msg = "Esa muestra ya no está en el banco".to_string();
                    }
                }
            });

        // ── Favoritos ──
        let favs = shared.chords_favorites();
        egui::CollapsingHeader::new(format!("⭐ Favoritos ({})", favs.len()))
            .default_open(false)
            .show(ui, |ui| {
                let mut remove: Option<String> = None;
                let mut assign: Option<String> = None;
                egui::ScrollArea::vertical()
                    .id_source("gm_chords_favs")
                    .max_height(160.0)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for rel in &favs {
                            let name = std::path::Path::new(rel)
                                .file_name()
                                .map(|s| s.to_string_lossy().to_string())
                                .unwrap_or_else(|| rel.clone());
                            ui.horizontal(|ui| {
                                if ui
                                    .small_button("📌")
                                    .on_hover_text("Fijar en esta celda")
                                    .clicked()
                                {
                                    assign = Some(rel.clone());
                                }
                                ui.label(egui::RichText::new(trunc(&name, 24)).size(10.0))
                                    .on_hover_text(rel);
                                if crate::icons::small_icon_button(
                                    ui,
                                    crate::icons::Icon::Close,
                                    "Quitar",
                                )
                                .clicked()
                                {
                                    remove = Some(rel.clone());
                                }
                            });
                        }
                        if favs.is_empty() {
                            ui.label(
                                egui::RichText::new("Sin favoritos todavía")
                                    .color(theme().text_dim)
                                    .size(10.0),
                            );
                        }
                    });
                if let Some(rel) = remove {
                    shared.chords_toggle_favorite(&rel);
                }
                if let Some(rel) = assign {
                    if shared.chords_pin(pad, &rel) {
                        shared.apply_control(ControlCmd::LivePadOn {
                            pad: pad as u8,
                            vel: 100,
                        });
                        self.msg = format!("Fijada {}", rel);
                    } else {
                        self.msg = "Ese favorito no está en el banco de esta celda".to_string();
                    }
                }
            });
    }

    /// Patrones A1…B16, síntesis y muestras, para el inspector de la pestaña Step.
    pub(in crate::view) fn inspector_groove_step_extras(
        &mut self,
        ui: &mut egui::Ui,
        shared: &Arc<SessionShared>,
    ) {
        let (active, filled, names) = match &self.groove_snap {
            Some(s) => (s.active, s.filled, s.names.clone()),
            None => return,
        };
        egui::CollapsingHeader::new("Patrones")
            .default_open(true)
            .show(ui, |ui| {
                for (bank, letter) in ["A", "B"].iter().enumerate() {
                    egui::Grid::new(("gm_step_patterns", bank))
                        .num_columns(8)
                        .spacing(vec2(2.0, 2.0))
                        .show(ui, |ui| {
                            for i in 0..16 {
                                let slot = bank * 16 + i;
                                let tag = format!("{letter}{}", i + 1);
                                let col = if slot == active {
                                    theme().accent
                                } else if filled[slot] {
                                    theme().surface_3
                                } else {
                                    theme().surface_0
                                };
                                let resp = crate::bitwig::button(
                                    ui,
                                    &tag,
                                    true,
                                    col,
                                    vec2(27.0, 20.0),
                                    true,
                                );
                                let hint = if names[slot].is_empty() {
                                    tag.clone()
                                } else {
                                    format!("{tag} · {}", names[slot])
                                };
                                if resp.on_hover_text(hint).clicked() {
                                    shared.select_groove_pattern(slot);
                                }
                                if i % 8 == 7 {
                                    ui.end_row();
                                }
                            }
                        });
                    ui.add_space(3.0);
                }
            });
        let pad = self.groove_sel_pad.min(24);
        ui.label(
            egui::RichText::new(format!("Pad {} · {}", pad + 1, groove_pad_name(pad)))
                .color(theme().accent)
                .size(11.0),
        );
        egui::CollapsingHeader::new("Síntesis por celda")
            .id_source("gm_step_synth")
            .default_open(false)
            .show(ui, |ui| self.groove_cell_synth(ui, shared));
        egui::CollapsingHeader::new("Muestras")
            .id_source("gm_step_samples")
            .default_open(false)
            .show(ui, |ui| self.groove_cell_samples(ui, shared));
        ui.separator();
    }
}
