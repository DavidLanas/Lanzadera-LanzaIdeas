use super::super::*;

impl SessionView {
    /// Selecciona un pad del Groove Machine desde la UI y lo publica en
    /// `shared.groove_sel_pad` para que el foco sobreviva al siguiente frame
    /// (el encoder del MK3 usa esa misma fuente) y el Inspector lo refleje.
    fn groove_select_pad(&mut self, shared: &SessionShared, pad: usize) {
        let pad = pad.min(24);
        self.groove_sel_pad = pad;
        shared
            .groove_sel_pad
            .store(pad as u8, std::sync::atomic::Ordering::Relaxed);
    }

    pub(in crate::view) fn groove_master_strip(
        &mut self,
        ui: &mut egui::Ui,
        shared: &SessionShared,
        cmds: &mut Vec<ControlCmd>,
        hover_bus: &mut Option<BusFocus>,
    ) {
        let mut vol = shared.state.lock().unwrap().groove_master;
        let level = shared.rt.groove_peak();
        let resp = egui::Frame::none()
            .fill(Color32::from_rgb(18, 18, 20))
            .rounding(Rounding::same(6.0))
            .stroke(egui::Stroke::new(1.0, theme().clip_rec.gamma_multiply(0.9)))
            .inner_margin(6.0)
            .show(ui, |ui| {
                ui.vertical(|ui| {
                    ui.set_width(if self.mixer_layout.is_compact() {
                        68.0
                    } else {
                        88.0
                    });
                    ui.label(
                        egui::RichText::new("GROOVE")
                            .size(11.0)
                            .color(theme().clip_rec)
                            .strong(),
                    )
                    .on_hover_text("Master del Groove Machine (slider del MK3)");
                    ui.add_space(50.0);
                    if widgets::fader_mixer(
                        ui,
                        &mut vol,
                        120.0,
                        level,
                        Some(shared.rt.mod_groove_master()),
                        !self.mixer_layout.is_compact(),
                        self.meter_scale,
                        level,
                        level >= 0.98,
                    ) {
                        cmds.push(ControlCmd::SetGrooveMasterVol { value: vol });
                    }
                    let db = if vol <= 0.0001 {
                        "-inf".to_string()
                    } else {
                        format!("{:.1}", 20.0 * vol.log10())
                    };
                    ui.label(egui::RichText::new(db).size(9.0).color(theme().text_dim));
                });
            });
        if resp.response.hovered() {
            *hover_bus = Some(BusFocus::Groove);
            self.hover_hint = HoverHint::simple("Volumen master de Groove Machine");
        }
        // El marco no recibe clics por sí solo: se mira el puntero sobre toda la tira.
        let pressed = ui.rect_contains_pointer(resp.response.rect)
            && ui.input(|i| i.pointer.primary_pressed());
        if pressed {
            self.inspector_bus = Some(BusFocus::Groove);
            self.inspector_focus = InspectorFocus::None;
        }
    }

    pub(in crate::view) fn groove_main_tab(
        &mut self,
        ui: &mut egui::Ui,
        shared: &Arc<SessionShared>,
    ) {
        // El browser de samples vive exclusivamente en el panel lateral derecho
        // (Browser > Groove). Aquí se reparte la altura entre SOURCE, los 4
        // renglones de pads y RACK / PATRÓN para que todo se vea sin rueda.
        let avail = ui.available_height();
        if avail >= 500.0 {
            self.groove_main_tab_body(ui, shared, avail);
        } else {
            // Ventana excesivamente baja: scroll de respaldo para no perder nada.
            egui::ScrollArea::vertical()
                .id_source("gm_main_tab_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| self.groove_main_tab_body(ui, shared, 500.0));
        }
    }

    fn groove_main_tab_body(
        &mut self,
        ui: &mut egui::Ui,
        shared: &Arc<SessionShared>,
        total_h: f32,
    ) {
        let total_w = ui.available_width();
        let rack_h = 58.0;
        ui.vertical(|ui| {
            ui.set_max_width(total_w);
            ui.horizontal_wrapped(|ui| {
                let samples_on = self.groove_detail_tab == GrooveDetailTab::Chord;
                let params_on = self.groove_detail_tab == GrooveDetailTab::Params;
                if ui.selectable_label(samples_on, "SAMPLES").on_hover_text("Inspector: biblioteca, bloqueo/dado por parámetro y muestra del pad").clicked() {
                    self.groove_detail_tab = GrooveDetailTab::Chord;
                    self.inspector_focus = InspectorFocus::GroovePad;
                    self.inspector_bus = None;
                }
                if ui.selectable_label(params_on, "PARAMS").on_hover_text("Inspector: mezcla del pad (gain, pan, mute, solo, tono, punch)").clicked() {
                    self.groove_detail_tab = GrooveDetailTab::Params;
                    self.inspector_focus = InspectorFocus::GrooveMixer;
                    self.inspector_bus = None;
                }
                ui.separator();
                if ui
                    .button("📂 Cambiar samples")
                    .on_hover_text("Abrir el Browser lateral en la pestaña Groove")
                    .clicked()
                {
                    let root = lanzadera_engine::caja_drums::library_state::shared()
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .root
                        .clone();
                    if !root.is_empty() {
                        self.browser_path = std::path::PathBuf::from(root);
                    }
                    self.browser_tab = BrowserTab::Groove;
                    self.windows.browser_visible = true;
                }
                if ui
                    .button("✎ Abrir editor de muestras")
                    .on_hover_text("Abrir el editor de muestras (como en Clip/Arrange) para el sample del pad seleccionado")
                    .clicked()
                {
                    let pad = self.groove_sel_pad.min(24);
                    let lib = lanzadera_engine::caja_drums::library_state::shared();
                    let g = lib.lock().unwrap_or_else(|e| e.into_inner());
                    let root = g.root.clone();
                    let rel = g.pins.get(pad).and_then(|p| p.as_ref().map(|(_, r)| r.clone()))
                        .or_else(|| g.lib.cells.get(pad).and_then(|c| c.first().cloned()));
                    drop(g);
                    if let Some(rel) = rel {
                        let pth = std::path::Path::new(&rel);
                        let full = if pth.is_absolute() { pth.to_path_buf() } else { std::path::PathBuf::from(&root).join(&rel) };
                        self.sample_editor.open_for_path(&full.to_string_lossy());
                    } else {
                        self.msg = "El pad seleccionado no tiene muestra cargada.".into();
                    }
                }
            });
            ui.add_space(3.0);
            self.groove_header_bar(ui, shared);
            ui.add_space(2.0);
            ui.separator();
            self.groove_source_strip(ui, shared);
            let used_top = ui.min_rect().height();

            ui.add_space(2.0);
            ui.separator();
            ui.add_space(2.0);

            // Pads (cuadrados) a la izquierda + editor de muestra a la derecha.
            let remaining = (total_h - used_top - rack_h - 12.0).max(160.0);
            let max_pad = ((remaining - 96.0) / 4.0).clamp(40.0, 84.0);
            ui.horizontal_top(|ui| {
                let pads_w = (ui.available_width() * 0.42).clamp(300.0, 460.0);
                ui.allocate_ui_with_layout(
                    vec2(pads_w, remaining),
                    egui::Layout::top_down(egui::Align::LEFT),
                    |ui| {
                        ui.set_max_width(pads_w);
                        self.groove_pad_grid_unified(ui, shared, max_pad);
                    },
                );
                ui.add_space(6.0);
                ui.vertical(|ui| {
                    ui.set_min_width(220.0);
                    self.groove_embedded_sample_editor(ui, shared);
                });
            });

            ui.add_space(2.0);
            ui.separator();
            ui.allocate_ui_with_layout(
                vec2(ui.available_width(), rack_h),
                egui::Layout::top_down(egui::Align::LEFT),
                |ui| {
                    ui.set_max_width(total_w);
                    self.groove_rack_strip(ui, shared);
                },
            );
        });
    }

    pub(in crate::view) fn groove_header_bar(
        &mut self,
        ui: &mut egui::Ui,
        shared: &Arc<SessionShared>,
    ) {
        let frame = egui::Frame::none()
            .fill(theme().surface_2)
            .stroke(Stroke::new(1.0, theme().border))
            .rounding(Rounding::same(6.0))
            .inner_margin(egui::Margin::symmetric(10.0, 8.0));
        frame.show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    egui::RichText::new("GROOVE SAMPLER")
                        .size(11.0)
                        .color(theme().accent_gold)
                        .strong()
                        .monospace(),
                );
                ui.separator();
                ui.label(
                    egui::RichText::new("PRESET")
                        .size(9.0)
                        .color(theme().text_dim)
                        .strong(),
                );
                let presets = shared.list_groove_presets();
                egui::ComboBox::from_id_source("gm_preset_combo_main")
                    .selected_text(if self.groove_preset_selected.is_empty() {
                        "elegir…".to_string()
                    } else {
                        self.groove_preset_selected.clone()
                    })
                    .width(170.0)
                    .show_ui(ui, |ui| {
                        for p in &presets {
                            ui.selectable_value(
                                &mut self.groove_preset_selected,
                                p.clone(),
                                p.as_str(),
                            );
                        }
                    });
                if ui.small_button("Cargar").clicked() && !self.groove_preset_selected.is_empty() {
                    match shared.load_groove_preset(&self.groove_preset_selected) {
                        Ok(()) => {
                            self.msg = format!("Preset cargado: {}", self.groove_preset_selected)
                        }
                        Err(e) => self.msg = e,
                    }
                }
                ui.add(
                    egui::TextEdit::singleline(&mut self.groove_preset_name)
                        .desired_width(110.0)
                        .hint_text("nombre…"),
                );
                if ui.small_button("Guardar").clicked() {
                    if self.groove_preset_name.trim().is_empty() {
                        self.groove_preset_name = format!("Groove {}", presets.len() + 1);
                    }
                    match shared.save_groove_preset(&self.groove_preset_name) {
                        Ok(()) => {
                            self.groove_preset_selected =
                                self.groove_preset_name.trim().to_string();
                            self.msg = format!("Preset guardado: {}", self.groove_preset_selected);
                        }
                        Err(e) => self.msg = e,
                    }
                }
                if ui.small_button("Export").clicked() {
                    let n = self.groove_preset_name.trim().to_string();
                    if n.is_empty() {
                        self.msg = "Escribe un nombre para exportar.".into();
                    } else {
                        let path = format!("{}.groovepreset", n.replace('/', "_"));
                        match shared.export_groove_preset(&path) {
                            Ok(()) => self.msg = format!("Exportado {}", path),
                            Err(e) => self.msg = e,
                        }
                    }
                }
                if ui.small_button("Import").clicked() {
                    let n = self.groove_preset_name.trim().to_string();
                    if n.is_empty() {
                        self.msg =
                            "Escribe el nombre del archivo a importar (sin extensión).".into();
                    } else {
                        let path = format!("{}.groovepreset", n.replace('/', "_"));
                        match shared.import_groove_preset(&path, &n) {
                            Ok(()) => {
                                self.groove_preset_selected = n;
                                self.msg = format!("Importado {}", path);
                            }
                            Err(e) => self.msg = e,
                        }
                    }
                }
            });

            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                let enabled = shared
                    .caja_sched
                    .enabled
                    .load(std::sync::atomic::Ordering::Relaxed);
                let motor = ui.add(
                    egui::Button::new(
                        egui::RichText::new(if enabled {
                            "● MOTOR ON"
                        } else {
                            "○ MOTOR OFF"
                        })
                        .size(11.0)
                        .strong(),
                    )
                    .fill(if enabled {
                        Color32::from_rgba_unmultiplied(
                            theme().state_play.r(),
                            theme().state_play.g(),
                            theme().state_play.b(),
                            90,
                        )
                    } else {
                        theme().surface_2
                    })
                    .stroke(Stroke::new(
                        1.0,
                        if enabled {
                            theme().accent_green
                        } else {
                            theme().border_strong
                        },
                    )),
                );
                if motor.clicked() {
                    shared.caja_sched.toggle();
                }

                let step = groove_head(shared);
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new(if enabled && step != 255 {
                        format!("STEP {:02}/16", step + 1)
                    } else {
                        "STEP --/16".into()
                    })
                    .size(10.0)
                    .color(if enabled { theme().accent_green } else { theme().text_dim })
                    .monospace(),
                );
                let (rect, _) = ui.allocate_exact_size(vec2(170.0, 14.0), Sense::hover());
                let p = ui.painter_at(rect);
                p.rect_filled(rect, 3.0, theme().surface_0);
                let cw = rect.width() / 16.0;
                for i in 0..16 {
                    let r = Rect::from_min_size(
                        pos2(rect.left() + i as f32 * cw + 1.0, rect.top() + 2.0),
                        vec2(cw - 2.0, rect.height() - 4.0),
                    );
                    let on = enabled && i as u8 == step;
                    let beat = i % 4 == 0;
                    p.rect_filled(
                        r,
                        1.0,
                        if on {
                            theme().accent_green
                        } else if beat {
                            theme().border
                        } else {
                            theme().surface_2
                        },
                    );
                }

                ui.separator();
                let (mut gmaster, gpeak) = {
                    let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
                    (st.groove_master, shared.rt.groove_peak())
                };
                ui.label(
                    egui::RichText::new("OUT")
                        .size(9.0)
                        .color(theme().accent_gold)
                        .strong(),
                );
                let meter_rect = ui.allocate_exact_size(vec2(100.0, 12.0), Sense::hover()).0;
                let mp = ui.painter_at(meter_rect);
                mp.rect_filled(meter_rect, 2.0, theme().surface_0);
                let lvl = gpeak.clamp(0.0, 1.0).sqrt();
                let fill = Rect::from_min_size(
                    meter_rect.min,
                    vec2(meter_rect.width() * lvl, meter_rect.height()),
                );
                mp.rect_filled(
                    fill,
                    2.0,
                    if lvl > 0.9 {
                        theme().meter_high
                    } else if lvl > 0.7 {
                        theme().meter_mid
                    } else {
                        theme().accent_green
                    },
                );
                ui.label(
                    egui::RichText::new(format!("{:>5.1} dB", 20.0 * gpeak.max(1e-5).log10()))
                        .size(9.0)
                        .color(theme().text_dim)
                        .monospace(),
                );
                let r = ui.add(
                    egui::Slider::new(&mut gmaster, 0.0..=1.5)
                        .text("GM")
                        .show_value(false),
                );
                if r.changed() {
                    shared.apply_control(ControlCmd::SetGrooveMasterVol { value: gmaster });
                }
            });
        });
    }

    pub(in crate::view) fn groove_source_strip(
        &mut self,
        ui: &mut egui::Ui,
        shared: &Arc<SessionShared>,
    ) {
        let (mut p, genre_name, reading, genre_names) = match &self.groove_snap {
            Some(s) => (
                s.p,
                s.genre_name.clone(),
                s.reading.clone(),
                s.genre_names.clone(),
            ),
            None => {
                ui.label(egui::RichText::new("Cargando Groove Machine…").color(theme().text_dim));
                return;
            }
        };
        let kit = shared.kit.clone();
        let sel_pad = self.groove_sel_pad.min(24);
        let cur_rate = kit.snapshot_cfg().get(sel_pad).map(|c| c.rate).unwrap_or(4);

        egui::Frame::none()
            .fill(theme().surface_1)
            .stroke(Stroke::new(1.0, theme().border))
            .rounding(Rounding::same(6.0))
            .inner_margin(egui::Margin::symmetric(8.0, 4.0))
            .show(ui, |ui| {
                let total = ui.available_width();
                let info_w = (total * 0.28).clamp(220.0, 360.0);
                let left_w = (total - info_w - 10.0).max(320.0);
                ui.horizontal_top(|ui| {
                    ui.allocate_ui_with_layout(
                        vec2(left_w, ui.available_height().max(120.0)),
                        egui::Layout::top_down(egui::Align::LEFT),
                        |ui| {
                            ui.set_max_width(left_w);
                            let mut hovered_help: Option<&'static str> = None;
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    egui::RichText::new("SOURCE")
                                        .size(9.0)
                                        .color(theme().accent_gold)
                                        .strong(),
                                );
                                let r = crate::icons::small_icon_button(
                                    ui,
                                    crate::icons::Icon::ChevronLeft,
                                    "Anterior",
                                );
                                if r.hovered() { hovered_help = Some("GÉNERO: cambia el estilo/género del patrón generado (anterior)."); }
                                if r.clicked() { shared.groove.cycle_genre(-1); }
                                let combo = egui::ComboBox::from_id_source("gm_genre_main")
                                    .selected_text(&genre_name)
                                    .width(150.0)
                                    .show_ui(ui, |ui| {
                                        for (i, n) in genre_names.iter().enumerate() {
                                            if ui.selectable_label(n == &genre_name, n).clicked() {
                                                shared.groove.set_genre(i);
                                            }
                                        }
                                    });
                                if combo.response.hovered() { hovered_help = Some("GÉNERO: define el carácter rítmico (hip hop, techno, etc.)."); }
                                let r = crate::icons::small_icon_button(
                                    ui,
                                    crate::icons::Icon::ChevronRight,
                                    "Siguiente",
                                );
                                if r.hovered() { hovered_help = Some("GÉNERO: cambia el estilo/género del patrón generado (siguiente)."); }
                                if r.clicked() { shared.groove.cycle_genre(1); }
                                let te = ui.add(
                                    egui::TextEdit::singleline(&mut self.groove_phrase)
                                        .desired_width(220.0)
                                        .hint_text("frase / idea…"),
                                );
                                if te.hovered() { hovered_help = Some("FRASE/IDEA: texto opcional para orientar la generación del patrón."); }
                                let r = ui.add(egui::Button::new("Generar").fill(theme().surface_3));
                                if r.hovered() { hovered_help = Some("GENERAR: crea un patrón nuevo usando género, frase y parámetros actuales."); }
                                if r.clicked() { shared.groove.generate(&self.groove_phrase); }
                                let r = ui.button("↻ Regenerar");
                                if r.hovered() { hovered_help = Some("REGENERAR: rehace el patrón con la misma idea pero nueva variación (seed)."); }
                                if r.clicked() { shared.groove.reroll(true); }
                            });

                            ui.add_space(2.0);
                            ui.label(
                                egui::RichText::new(&reading)
                                    .size(10.0)
                                    .color(theme().text_secondary),
                            );

                            ui.add_space(4.0);
                            ui.horizontal_wrapped(|ui| {
                                fn gm_knob(ui: &mut egui::Ui, label: &str, v: &mut i32, suffix: &str) -> (bool, bool) {
                                    let mut changed = false;
                                    let mut hovered = false;
                                    let resp = ui.vertical(|ui| {
                                        ui.set_width(56.0);
                                        let mut f = *v as f32 / 100.0;
                                        let kr = widgets::knob_compact(ui, &mut f, 0.0, 1.0, 0.0, label);
                                        if kr { *v = (f * 100.0).round().clamp(0.0, 100.0) as i32; changed = true; }
                                        ui.label(
                                            egui::RichText::new(format!("{}{}", *v, suffix))
                                                .size(9.0)
                                                .color(theme().text_bright)
                                                .monospace(),
                                        );
                                    });
                                    hovered = resp.response.hovered() || ui.rect_contains_pointer(resp.response.rect);
                                    (changed, hovered)
                                }
                                let (ch, hov) = gm_knob(ui, "SWING", &mut p.swing, "%");
                                if hov { hovered_help = Some("SWING: desplaza los contratiempos para dar groove humano/relajado."); }
                                if ch { shared.groove.set_swing(p.swing); }
                                let (ch, hov) = gm_knob(ui, "ACCENT", &mut p.accent, "%");
                                if hov { hovered_help = Some("ACCENT: intensifica golpes fuertes vs. débiles (dinámica)."); }
                                if ch { shared.groove.set_accent(p.accent); }
                                let (ch, hov) = gm_knob(ui, "HUMAN", &mut p.human, "%");
                                if hov { hovered_help = Some("HUMAN: añade pequeñas variaciones de tiempo/velocidad (menos robótico)."); }
                                if ch { shared.groove.set_human(p.human); }
                                let (ch, hov) = gm_knob(ui, "DENSITY", &mut p.density, "%");
                                if hov { hovered_help = Some("DENSITY: cantidad de golpes/notas en el patrón (más o menos lleno)."); }
                                if ch { shared.groove.set_density(p.density); }

                                ui.separator();
                                ui.vertical(|ui| {
                                    ui.label(egui::RichText::new("BARS").size(9.0).color(theme().text_dim));
                                    const GM_BARS_LOCAL: [&str; 4] = ["1", "2", "4", "8"];
                                    let bars_idx = p.bars_idx.max(0) as usize;
                                    let br = egui::ComboBox::from_id_source("gm_bars_main")
                                        .selected_text(caja_core::session::bars_from_idx(p.bars_idx).to_string())
                                        .width(48.0)
                                        .show_ui(ui, |ui| {
                                            for (i, lbl) in GM_BARS_LOCAL.iter().enumerate() {
                                                if ui.selectable_label(bars_idx == i, *lbl).clicked() {
                                                    shared.groove.set_bars_idx(i as i32);
                                                }
                                            }
                                        });
                                    if br.response.hovered() { hovered_help = Some("BARS: longitud del patrón en compases (1/2/4/8)."); }
                                });
                                ui.vertical(|ui| {
                                    ui.label(egui::RichText::new("SEED").size(9.0).color(theme().text_dim));
                                    ui.horizontal(|ui| {
                                        let mut seed = p.seed as i32;
                                        let dr = ui.add(egui::DragValue::new(&mut seed).range(0..=9999));
                                        if dr.hovered() { hovered_help = Some("SEED: número base de la variación. El mismo seed reproduce el mismo patrón."); }
                                        if dr.changed() { shared.groove.set_seed(seed.clamp(0, 9999)); }
                                        let rr = ui.small_button("🎲");
                                        if rr.hovered() { hovered_help = Some("SEED aleatorio: genera una nueva variación del patrón."); }
                                        if rr.clicked() { shared.groove.randomize_seed(); }
                                    });
                                });
                            });

                            ui.add_space(4.0);
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    egui::RichText::new("CAMBIO MUESTRA")
                                        .size(9.0)
                                        .color(theme().accent_gold)
                                        .strong(),
                                );
                                for (bars, lbl) in [
                                    (0u8, "Al toque"),
                                    (1, "1c"),
                                    (2, "2c"),
                                    (3, "3c"),
                                    (4, "4c"),
                                ] {
                                    let on = cur_rate == bars;
                                    let r = ui.add(egui::Button::new(egui::RichText::new(lbl).size(10.0)).fill(
                                        if on { theme().accent_gold.gamma_multiply(0.85) } else { theme().surface_2 },
                                    ));
                                    if r.hovered() { hovered_help = Some("CAMBIO MUESTRA: cada cuántos compases el pad rota a la siguiente muestra del rack."); }
                                    if r.clicked() { kit.set_rate(sel_pad, bars); }
                                }
                                ui.separator();
                                ui.label(
                                    egui::RichText::new("FX GLOBAL")
                                        .size(9.0)
                                        .color(theme().text_dim)
                                        .strong(),
                                );
                                let (mut fx_pitch, mut fx_filter, mut fx_perform) = {
                                    let st = shared.state.lock().unwrap();
                                    (st.groove_fx_pitch, st.groove_fx_filter, st.groove_fx_perform)
                                };
                                let mut cmds: Vec<ControlCmd> = Vec::new();
                                let pitch_r = ui.vertical(|ui| {
                                    ui.set_width(56.0);
                                    let changed = widgets::knob_compact(ui, &mut fx_pitch, 0.0, 1.0, 0.5, "PITCH");
                                    if changed { cmds.push(ControlCmd::SetGrooveFxPitch { value: fx_pitch }); }
                                });
                                if pitch_r.response.hovered() || ui.rect_contains_pointer(pitch_r.response.rect) {
                                    hovered_help = Some("PITCH (FX global): ajuste global de tono para la Groove Machine.");
                                }
                                let mod_r = ui.vertical(|ui| {
                                    ui.set_width(56.0);
                                    let changed = widgets::knob_compact(ui, &mut fx_filter, 0.0, 1.0, 0.5, "MOD");
                                    if changed { cmds.push(ControlCmd::SetGrooveFxFilter { value: fx_filter }); }
                                });
                                if mod_r.response.hovered() || ui.rect_contains_pointer(mod_r.response.rect) {
                                    hovered_help = Some("MOD (FX global): modulación/filtro global aplicado al groove.");
                                }
                                let perf_r = ui.vertical(|ui| {
                                    ui.set_width(56.0);
                                    let changed = widgets::knob_compact(ui, &mut fx_perform, 0.0, 1.0, 0.0, "PERFORM");
                                    if changed { cmds.push(ControlCmd::SetGrooveFxPerform { value: fx_perform }); }
                                });
                                if perf_r.response.hovered() || ui.rect_contains_pointer(perf_r.response.rect) {
                                    hovered_help = Some("PERFORM (FX global): control de performance para variación en vivo.");
                                }
                                for c in cmds { shared.apply_control(c); }
                            });

                            if let Some(h) = hovered_help {
                                self.groove_help_text = h.to_string();
                            }
                        },
                    );

                    ui.add_space(6.0);
                    // Pantalla informativa
                    let help = if self.groove_help_text.is_empty() {
                        "Flujo Groove Machine:\n1) Elige GÉNERO y pulsa Generar.\n2) Ajusta SWING/ACCENT/HUMAN/DENSITY.\n3) Toca pads y edita el patrón en RACK/Step.\n4) Usa CAMBIO MUESTRA para rotar samples por compás.\n5) Guarda en un slot rápido o envíalo A Clip Launch.\nPasa el mouse por un control para ver su ayuda aquí.".to_string()
                    } else {
                        self.groove_help_text.clone()
                    };
                    egui::Frame::none()
                        .fill(theme().surface_2)
                        .stroke(Stroke::new(1.0, theme().border))
                        .rounding(Rounding::same(6.0))
                        .inner_margin(egui::Margin::symmetric(10.0, 8.0))
                        .show(ui, |ui| {
                            ui.set_min_height(96.0);
                            ui.set_max_width(info_w - 6.0);
                            ui.label(egui::RichText::new("INFO / FLUJO").size(9.0).color(theme().accent_gold).strong());
                            ui.add_space(4.0);
                            ui.label(egui::RichText::new(help).size(10.0).color(theme().text_secondary));
                            ui.add_space(4.0);
                            if ui.small_button("❓ Ver guía completa").clicked() {
                                self.open_groove_help();
                            }
                        });
                });
            });
    }

    pub(in crate::view) fn groove_pad_grid_unified(
        &mut self,
        ui: &mut egui::Ui,
        shared: &Arc<SessionShared>,
        pad_h_max: f32,
    ) {
        use caja_core::pieces::{PAD_ORDER, PIECES};
        let (active, filled, names) = match &self.groove_snap {
            Some(s) => (s.active, s.filled, s.names.clone()),
            None => (
                0,
                [false; 32],
                std::array::from_fn::<String, 32, _>(|_| String::new()),
            ),
        };
        let pattern_mode = shared
            .mk3_pattern_mode
            .load(std::sync::atomic::Ordering::Relaxed);
        let kit = shared.kit.clone();
        let cfg = kit.snapshot_cfg();
        let live = kit.snapshot_live();

        egui::Frame::none()
            .fill(theme().surface_1)
            .stroke(Stroke::new(1.0, theme().border))
            .rounding(Rounding::same(6.0))
            .inner_margin(egui::Margin::symmetric(8.0, 6.0))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        egui::RichText::new("PADS")
                            .size(11.0)
                            .strong()
                            .color(theme().accent_gold)
                            .monospace(),
                    );
                    ui.label(
                        egui::RichText::new(if pattern_mode {
                            "PATTERN MODE"
                        } else {
                            "DRUM PADS"
                        })
                        .size(9.0)
                        .color(theme().text_dim),
                    );
                    ui.separator();
                    if ui.selectable_label(self.groove_bank == 0, "A").clicked() {
                        self.groove_bank = 0;
                    }
                    if ui.selectable_label(self.groove_bank == 1, "B").clicked() {
                        self.groove_bank = 1;
                    }
                    ui.label(egui::RichText::new("RACK").size(9.0).color(theme().text_dim));
                    if ui
                        .selectable_label(pattern_mode, egui::RichText::new("PATRÓN").size(9.0))
                        .clicked()
                    {
                        shared
                            .mk3_pattern_mode
                            .store(!pattern_mode, std::sync::atomic::Ordering::Relaxed);
                    }
                });
                ui.add_space(4.0);

                let grid_w = ui.available_width().max(240.0);
                let max_by_w = ((grid_w - 24.0) / 4.0).floor();
                let pad_side = max_by_w.min(pad_h_max).floor().clamp(48.0, 64.0);
                let pad_w = pad_side;
                let pad_h = pad_side; // cuadrados, estilo MPC/maschine
                egui::Grid::new("gm_pads_unified")
                    .num_columns(4)
                    .spacing(vec2(6.0, 4.0))
                    .show(ui, |ui| {
                        for i in 0..16 {
                            let slot = self.groove_bank * 16 + i;
                            let selected = if pattern_mode {
                                slot == active
                            } else {
                                self.groove_sel_pad == i
                            };
                            let pc = PAD_ORDER[i];
                            let note = self
                                .groove_snap
                                .as_ref()
                                .map(|s| s.notes[pc])
                                .unwrap_or(36 + i as u8);
                            let name = if pattern_mode {
                                let nm = &names[slot];
                                if nm.is_empty() {
                                    format!(
                                        "{}{}",
                                        if slot < 16 { "A" } else { "B" },
                                        slot % 16 + 1
                                    )
                                } else {
                                    trunc(nm, 10)
                                }
                            } else {
                                trunc(groove_pad_name(i), 11)
                            };

                            let (rect, resp) =
                                ui.allocate_exact_size(vec2(pad_w, pad_h), Sense::click());
                            if resp.hovered() {
                                self.groove_help_text = "PAD: clic = seleccionar, doble clic = disparar. Para cargarle una muestra, selecciónalo y haz doble clic en ella en el Browser (pestaña Groove).".into();
                            }

                            // Drop de muestra desde Browser -> pad (B)
                            if !pattern_mode {
                                let dragging_file = egui::DragAndDrop::has_payload_of_type::<crate::view::BrowserFile>(ui.ctx());
                                if dragging_file && ui.rect_contains_pointer(rect) {
                                    let stroke_col = theme().accent;
                                    ui.painter().rect_stroke(rect.shrink(1.0), 5.0, Stroke::new(2.0, stroke_col));
                                    ui.painter().text(
                                        rect.center(),
                                        Align2::CENTER_CENTER,
                                        "Cargar",
                                        FontId::proportional(10.0),
                                        stroke_col,
                                    );
                                    if ui.input(|i| i.pointer.any_released()) {
                                        if let Some(payload) = egui::DragAndDrop::take_payload::<crate::view::BrowserFile>(ui.ctx()) {
                                            let path = payload.0.clone();
                                            self.history_push_now(shared);
                                            if let Some(sample) = lanzadera_engine::caja_drums::loader::decode_sample_path(std::path::Path::new(&path)) {
                                                let arc = std::sync::Arc::new(sample);
                                                shared.caja_store.store_sample(i, 0, arc);
                                                shared.caja_store.set_bank_len(i, 1);
                                                shared.kit.set_active_slot(i, 0);
                                                shared.kit.set_pin(i, None);
                                                shared.set_pad_sample(i, Some(path.clone()));
                                                // Invalidar cache de waveform del pad.
                                                self.groove_wave_cache_pad[i] = usize::MAX;
                                                self.groove_wave_cache[i] = None;
                                                self.dirty = true;
                                                self.msg = format!("Sample cargado en pad {}", i + 1);
                                            } else {
                                                self.msg = format!("No se pudo cargar muestra: {}", path);
                                            }
                                        }
                                    }
                                }
                            }
                            let p = ui.painter_at(rect);
                            let base = if pattern_mode && filled[slot] {
                                theme().surface_2
                            } else {
                                theme().surface_2
                            };
                            let bg = if selected { theme().border } else { base };
                            p.rect_filled(rect, 5.0, bg);
                            let hue = PAD_PALETTE[i % PAD_PALETTE.len()];
                            let border_col = if selected { hue } else { theme().border_strong };
                            p.rect_stroke(
                                rect,
                                5.0,
                                Stroke::new(if selected { 2.0 } else { 1.0 }, border_col),
                            );
                            p.rect_filled(
                                Rect::from_min_size(
                                    rect.min + vec2(0.0, 4.0),
                                    vec2(4.0, rect.height() - 8.0),
                                ),
                                2.0,
                                hue.gamma_multiply(0.95),
                            );

                            let wf_rect = Rect::from_min_max(
                                pos2(rect.min.x + 10.0, rect.min.y + 16.0),
                                pos2(
                                    rect.max.x - 8.0,
                                    (rect.max.y - 14.0).max(rect.min.y + 20.0),
                                ),
                            );
                            if !pattern_mode {
                                let peaks = self.groove_pad_wave_peaks(shared, i);
                                if peaks.is_empty() {
                                    p.rect_stroke(wf_rect, 3.0, Stroke::new(1.0, theme().border));
                                    p.text(
                                        wf_rect.center(),
                                        Align2::CENTER_CENTER,
                                        "+",
                                        FontId::proportional(18.0),
                                        hue.gamma_multiply(0.45),
                                    );
                                } else {
                                    crate::waveform::paint(
                                        &p,
                                        wf_rect,
                                        &peaks,
                                        None,
                                        &crate::waveform::WaveStyle {
                                            bg: theme().surface_0,
                                            wave: hue.gamma_multiply(0.95),
                                            center: theme().border,
                                            head: theme().accent_green,
                                        },
                                    );
                                }
                            } else {
                                let tag = if filled[slot] { "●" } else { "○" };
                                p.text(
                                    wf_rect.center(),
                                    Align2::CENTER_CENTER,
                                    tag,
                                    FontId::proportional(22.0),
                                    if filled[slot] { hue } else { theme().text_dim },
                                );
                            }

                            p.text(
                                pos2(rect.min.x + 10.0, rect.min.y + 5.0),
                                Align2::LEFT_TOP,
                                &name,
                                FontId::proportional(10.0),
                                if selected {
                                    theme().text_primary
                                } else {
                                    theme().text_secondary
                                },
                            );
                            let sub = if pattern_mode {
                                format!("slot {}", slot + 1)
                            } else {
                                format!("n{}", note)
                            };
                            p.text(
                                pos2(rect.max.x - 8.0, rect.max.y - 5.0),
                                Align2::RIGHT_BOTTOM,
                                sub,
                                FontId::proportional(9.0),
                                theme().text_dim,
                            );
                            if !pattern_mode {
                                let c = &cfg[i.min(cfg.len() - 1)];
                                if c.mute {
                                    p.text(
                                        pos2(rect.max.x - 8.0, rect.min.y + 5.0),
                                        Align2::RIGHT_TOP,
                                        "M",
                                        FontId::proportional(9.0),
                                        theme().clip_rec,
                                    );
                                } else if c.solo {
                                    p.text(
                                        pos2(rect.max.x - 8.0, rect.min.y + 5.0),
                                        Align2::RIGHT_TOP,
                                        "S",
                                        FontId::proportional(9.0),
                                        theme().accent_gold,
                                    );
                                }
                            }

                            if resp.clicked() {
                                self.groove_main_focus = GrooveMainFocus::Pads;
                                if pattern_mode {
                                    shared.select_groove_pattern(slot);
                                } else {
                                    self.groove_select_pad(shared, i);
                                }
                            }
                            if resp.double_clicked() && !pattern_mode {
                                let cmd = ControlCmd::LivePadOn {
                                    pad: i as u8,
                                    vel: 100,
                                };
                                let _ = shared.trig_rx.push(cmd.encode());
                            }
                            if (i + 1) % 4 == 0 {
                                ui.end_row();
                            }
                        }
                    });
            });

        let _ = (active, live);
    }

    pub(in crate::view) fn groove_pad_wave_peaks(
        &mut self,
        shared: &Arc<SessionShared>,
        pad: usize,
    ) -> Vec<f32> {
        let pad = pad.min(24);
        let slot = shared
            .kit
            .snapshot_live()
            .get(pad)
            .map(|l| l.slot as usize)
            .unwrap_or(0);
        if self.groove_wave_cache_pad[pad] == slot {
            if let Some(c) = &self.groove_wave_cache[pad] {
                return (**c).clone();
            }
        }
        let peaks = shared
            .caja_store
            .load_sample(pad, slot)
            .map(|s| s.overview(96))
            .unwrap_or_default();
        self.groove_wave_cache_pad[pad] = slot;
        self.groove_wave_cache[pad] = Some(std::sync::Arc::new(peaks.clone()));
        peaks
    }

    pub(in crate::view) fn groove_embedded_sample_editor(
        &mut self,
        ui: &mut egui::Ui,
        shared: &Arc<SessionShared>,
    ) {
        use caja_core::pieces::{PAD_ORDER, PIECES};
        use lanzadera_engine::sample_edit::SampleOp;
        let pad = self.groove_sel_pad.min(24);
        let pc = PAD_ORDER[pad];
        let slot = shared
            .kit
            .snapshot_live()
            .get(pad)
            .map(|l| l.slot as usize)
            .unwrap_or(0)
            .min(7);
        if self.groove_sample_pad != pad || self.groove_sample_slot != slot {
            self.groove_sample_pad = pad;
            self.groove_sample_slot = slot;
            self.groove_sample_zoom = 1.0;
            self.groove_sample_scroll = 0.0;
            self.groove_sample_sel = None;
            self.groove_sample_msg.clear();
        }

        // Cabecera en horizontal_wrapped: con una columna estrecha el texto hace
        // wrap en vez de imponer un ancho mínimo que agrandaría la ventana.
        ui.horizontal_wrapped(|ui| {
            ui.label(
                egui::RichText::new("EDITOR DE MUESTRA")
                    .size(11.0)
                    .strong()
                    .color(theme().accent_gold),
            );
            ui.label(
                egui::RichText::new(format!("{} · slot {}/8", groove_pad_name(pad), slot + 1))
                    .size(10.0)
                    .color(theme().text_dim),
            );
        });
        ui.add_space(4.0);

        let sample = shared.caja_store.load_sample(pad, slot);
        let Some(sd) = sample else {
            ui.label(egui::RichText::new("No hay muestra cargada en este slot.").color(theme().text_dim));
            ui.label(
                egui::RichText::new("Usa SAMPLES para asignar/cargar muestras en este pad.")
                    .size(10.0)
                    .color(theme().text_dim),
            );
            return;
        };

        let _ch = if sd.right.is_some() { 2usize } else { 1usize };
        let frames = sd.len();
        if frames == 0 {
            ui.label("Muestra vacía.");
            return;
        }
        // Los samples de caja no guardan sample_rate; asumimos 44100 para UI.
        let sample_rate = 44100.0f64;
        let secs = frames as f64 / sample_rate;

        let mut op: Option<SampleOp> = None;
        ui.horizontal_wrapped(|ui| {
            ui.label("Zoom");
            ui.add_sized(
                vec2(90.0, 18.0),
                egui::Slider::new(&mut self.groove_sample_zoom, 1.0..=64.0)
                    .logarithmic(true)
                    .show_value(false),
            );
            if ui.button("Ver todo").clicked() {
                self.groove_sample_zoom = 1.0;
                self.groove_sample_scroll = 0.0;
            }
            ui.separator();
            ui.vertical(|ui| {
                ui.set_width(52.0);
                widgets::knob(
                    ui,
                    &mut self.groove_sample_gain_db,
                    -24.0,
                    24.0,
                    0.0,
                    "Gain",
                );
                ui.label(
                    egui::RichText::new(format!("{:+.1} dB", self.groove_sample_gain_db))
                        .size(9.0)
                        .color(theme().text_dim)
                        .monospace(),
                );
            });
            if ui.button("Aplicar").clicked() {
                op = Some(SampleOp::Gain(
                    (10.0f32).powf(self.groove_sample_gain_db / 20.0),
                ));
            }
            if ui.button("Norm").clicked() {
                op = Some(SampleOp::Normalize);
            }
            if ui.button("Rev").clicked() {
                op = Some(SampleOp::Reverse);
            }
        });

        let sel_range = self
            .groove_sample_sel
            .map(|(a, b)| (a.min(b), a.max(b)))
            .filter(|(a, b)| b - a > 0.001);
        ui.horizontal_wrapped(|ui| match sel_range {
            Some((lo, hi)) => {
                ui.label(
                    egui::RichText::new(format!(
                        "{:.2}-{:.2}s",
                        lo * secs as f32,
                        hi * secs as f32
                    ))
                    .size(10.0)
                    .color(theme().text_dim),
                );
                if ui.button("Silenciar").clicked() {
                    op = Some(SampleOp::Silence(lo, hi));
                }
                if ui.button("Fade in").clicked() {
                    op = Some(SampleOp::FadeIn(lo, hi));
                }
                if ui.button("Fade out").clicked() {
                    op = Some(SampleOp::FadeOut(lo, hi));
                }
                if ui.button("Loop start").clicked() {
                    self.groove_sample_msg = format!(
                        "Selección inicio: {:.3}s (loop clip solo en Clip Launch)",
                        lo * secs as f32
                    );
                }
            }
            None => {
                ui.label(
                    egui::RichText::new("Arrastra sobre la onda para seleccionar")
                        .size(10.0)
                        .color(theme().text_dim),
                );
            }
        });

        let zoom = self.groove_sample_zoom.clamp(1.0, 64.0);
        let span = 1.0 / zoom;
        self.groove_sample_scroll = self.groove_sample_scroll.clamp(0.0, (1.0 - span).max(0.0));
        let a = self.groove_sample_scroll;
        let b = (a + span).min(1.0);
        // Compacto para caber junto a los pads.
        let w = ui.available_width().max(80.0);
        let h = (w * 0.45).clamp(90.0, 180.0);
        let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click_and_drag());
        if resp.hovered() {
            let dy = ui.input(|i| i.raw_scroll_delta.y);
            if dy.abs() > 0.5 {
                let px = resp
                    .hover_pos()
                    .map(|p| ((p.x - rect.left()) / rect.width()).clamp(0.0, 1.0))
                    .unwrap_or(0.5);
                let focus = a + px * span;
                let nz = (zoom * (1.0 + dy * 0.002)).clamp(1.0, 64.0);
                let nspan = 1.0 / nz;
                self.groove_sample_zoom = nz;
                self.groove_sample_scroll = (focus - px * nspan).clamp(0.0, (1.0 - nspan).max(0.0));
            }
        }
        let frac = |x: f32| {
            (a + ((x - rect.left()) / rect.width()).clamp(0.0, 1.0) * span).clamp(0.0, 1.0)
        };
        if resp.drag_started() {
            if let Some(p) = resp.interact_pointer_pos() {
                let f = frac(p.x);
                self.groove_sample_sel = Some((f, f));
            }
        }
        if resp.dragged() {
            if let (Some(p), Some((s0, _))) = (resp.interact_pointer_pos(), self.groove_sample_sel)
            {
                self.groove_sample_sel = Some((s0, frac(p.x)));
            }
        }
        if resp.double_clicked() {
            self.groove_sample_sel = None;
        }

        let f0 = ((a * frames as f32) as usize).min(frames.saturating_sub(1));
        let f1 = (((b * frames as f32) as usize).max(f0 + 1)).min(frames);
        let cols = (rect.width() as usize).clamp(1, 2048);
        let mut peaks = vec![0.0f32; cols];
        let view_frames = (f1 - f0).max(1);
        let right = sd.right.as_deref();
        for i in 0..cols {
            let sa = f0 + i * view_frames / cols;
            let sb = (f0 + (i + 1) * view_frames / cols).max(sa + 1).min(f1);
            let mut m = 0.0f32;
            for j in sa..sb {
                let mut v = sd.left.get(j).copied().unwrap_or(0.0).abs();
                if let Some(r) = right {
                    v = v.max(r.get(j).copied().unwrap_or(0.0).abs());
                }
                if v > m {
                    m = v;
                }
            }
            peaks[i] = m.clamp(0.0, 1.0);
        }
        let p = ui.painter_at(rect);
        crate::waveform::paint(
            &p,
            rect,
            &peaks,
            None,
            &crate::waveform::WaveStyle::default(),
        );
        if let Some((s0, s1)) = self.groove_sample_sel {
            let lo = s0.min(s1);
            let hi = s0.max(s1);
            let x0 = rect.left() + ((lo - a) / span).clamp(0.0, 1.0) * rect.width();
            let x1 = rect.left() + ((hi - a) / span).clamp(0.0, 1.0) * rect.width();
            if x1 > x0 {
                p.rect_filled(
                    Rect::from_min_max(pos2(x0, rect.top()), pos2(x1, rect.bottom())),
                    0.0,
                    Color32::from_rgba_unmultiplied(
                        theme().selection.r(),
                        theme().selection.g(),
                        theme().selection.b(),
                        45,
                    ),
                );
            }
        }

        if zoom > 1.01 {
            ui.add(
                egui::Slider::new(
                    &mut self.groove_sample_scroll,
                    0.0..=(1.0 - span).max(0.001),
                )
                .show_value(false),
            );
        }
        if !self.groove_sample_msg.is_empty() {
            ui.label(
                egui::RichText::new(&self.groove_sample_msg)
                    .size(10.0)
                    .color(theme().accent),
            );
        }

        if let Some(op) = op {
            self.groove_sample_msg =
                match self.apply_groove_sample_op(shared, pad, slot, op, sample_rate as u32) {
                    Ok(m) => m,
                    Err(e) => format!("⚠ {}", e),
                };
        }
    }

    pub(in crate::view) fn groove_rack_strip(
        &mut self,
        ui: &mut egui::Ui,
        shared: &Arc<SessionShared>,
    ) {
        use lanzadera_core::groove::GROOVE_STEPS_PER_BAR;
        use caja_core::pieces::{PAD_ORDER, PIECES};
        let (pattern, notes, active, bars) = match &self.groove_snap {
            Some(s) => (s.pattern.clone(), s.notes, s.active, s.pattern.bars.max(1)),
            None => return,
        };
        let total_steps = pattern.steps();
        let per_page = 1usize;
        let pages = bars.div_ceil(per_page).max(1);
        self.groove_bar = self.groove_bar.min(pages.saturating_sub(1));
        let abs_step_now = shared
            .caja_sched
            .current_abs_step
            .load(std::sync::atomic::Ordering::Relaxed);
        let playing = groove_head(shared) != 255;
        if self.groove_follow_playhead && playing && abs_step_now != u32::MAX {
            self.groove_bar = (abs_step_now as usize / GROOVE_STEPS_PER_BAR).min(pages.saturating_sub(1));
        }
        let first = (self.groove_bar * per_page * GROOVE_STEPS_PER_BAR).min(total_steps.saturating_sub(1));
        let cols = GROOVE_STEPS_PER_BAR.min(total_steps.saturating_sub(first));

        self.groove_bar = self.groove_bar.min(pages.saturating_sub(1));
        shared
            .groove_bar
            .store(self.groove_bar, std::sync::atomic::Ordering::Relaxed);
        shared.groove_follow_playhead.store(
            self.groove_follow_playhead,
            std::sync::atomic::Ordering::Relaxed,
        );
        shared.mk3_follow_playhead.store(
            self.groove_follow_playhead,
            std::sync::atomic::Ordering::Relaxed,
        );

        ui.horizontal_wrapped(|ui| {
            ui.label(
                egui::RichText::new("RACK / PATRÓN")
                    .size(11.0)
                    .strong()
                    .color(theme().accent_gold),
            );
            ui.label(
                egui::RichText::new(format!("Slot {}", active + 1))
                    .size(10.0)
                    .color(theme().text_dim),
            );
            ui.separator();
            if ui
                .selectable_label(self.groove_follow_playhead, "Seguir")
                .on_hover_text("La vista avanza con la reproducción")
                .clicked()
            {
                self.groove_follow_playhead = true;
            }
            if ui
                .selectable_label(!self.groove_follow_playhead, "Editar")
                .on_hover_text("La vista se queda en el compás que elijas")
                .clicked()
            {
                self.groove_follow_playhead = false;
            }
            ui.add_enabled_ui(!self.groove_follow_playhead, |ui| {
                if crate::icons::small_icon_button(ui, crate::icons::Icon::ChevronLeft, "Anterior")
                    .clicked()
                {
                    self.groove_bar = self.groove_bar.saturating_sub(1);
                    shared
                        .groove_bar
                        .store(self.groove_bar, std::sync::atomic::Ordering::Relaxed);
                }
                ui.label(
                    egui::RichText::new(format!("Bar {}/{}", self.groove_bar + 1, pages))
                        .size(10.0),
                );
                if crate::icons::small_icon_button(
                    ui,
                    crate::icons::Icon::ChevronRight,
                    "Siguiente",
                )
                .clicked()
                {
                    self.groove_bar = (self.groove_bar + 1).min(pages - 1);
                    shared
                        .groove_bar
                        .store(self.groove_bar, std::sync::atomic::Ordering::Relaxed);
                }
            });
            if ui
                .small_button("↻")
                .on_hover_text("Ir al compás actual")
                .clicked()
            {
                let abs_step_now = shared
                    .caja_sched
                    .current_abs_step
                    .load(std::sync::atomic::Ordering::Relaxed);
                if abs_step_now != u32::MAX {
                    self.groove_bar =
                        (abs_step_now as usize / GROOVE_STEPS_PER_BAR).min(pages.saturating_sub(1));
                    shared
                        .groove_bar
                        .store(self.groove_bar, std::sync::atomic::Ordering::Relaxed);
                }
            }
            ui.separator();
            let sel_pad = self.groove_sel_pad.min(PAD_ORDER.len() - 1);
            ui.label(
                egui::RichText::new(groove_pad_name(sel_pad))
                    .size(10.0)
                    .color(PAD_PALETTE[sel_pad % PAD_PALETTE.len()]),
            );
            if ui.button("Abrir Step").clicked() {
                self.groove_tab = GrooveScreenTab::Step;
                self.groove_main_focus = GrooveMainFocus::Rack;
            }
        });

        let sel_pad = self.groove_sel_pad.min(PAD_ORDER.len() - 1);
        let row_h = 34.0f32;
        let name_w = 64.0;
        let avail_w = (ui.available_width() - name_w - 10.0).max(80.0);
        let cw = ((avail_w / cols.max(1) as f32).floor()).clamp(12.0, 58.0);
        let row_w = (name_w + cw * cols as f32 + 2.0).min(ui.available_width());
        let (outer, resp) = ui.allocate_exact_size(vec2(row_w, row_h + 4.0), Sense::click_and_drag());
        if resp.hovered() {
            self.groove_help_text = "RACK / PATRÓN: clic pone o quita un paso, arrastrar cambia la velocidad, clic derecho marca ghost, rueda central edita solo esa repetición. Altura = velocidad.".into();
        }
        let paint = ui.painter_at(outer);
        let x0 = outer.min.x + name_w;
        let y0 = outer.min.y;
        let pc = PAD_ORDER[sel_pad];
        let hue = PAD_PALETTE[sel_pad % PAD_PALETTE.len()];
        paint.text(
            pos2(outer.min.x + 4.0, y0 + row_h * 0.5),
            Align2::LEFT_CENTER,
            trunc(groove_pad_name(sel_pad), 7),
            FontId::proportional(10.0),
            hue,
        );
        paint.text(
            pos2(outer.min.x + name_w - 4.0, y0 + row_h * 0.5),
            Align2::RIGHT_CENTER,
            format!("{}", notes[pc]),
            FontId::proportional(9.0),
            theme().text_dim,
        );
        for c in 0..cols {
            let st = first + c;
            if st >= total_steps {
                break;
            }
            let cell = pattern.cell[pc][st];
            let slot = Rect::from_min_size(
                pos2(x0 + c as f32 * cw + 1.0, y0 + 1.0),
                vec2(cw - 2.0, row_h - 2.0),
            );
            let is_active = playing && abs_step_now != u32::MAX && abs_step_now as usize == st;
            paint.rect_filled(
                slot,
                2.0,
                if is_active {
                    theme().accent.gamma_multiply(0.18)
                } else {
                    theme().panel
                },
            );
            if cell.on() {
                let h = (slot.height() * f32::from(cell.vel) / 127.0).max(3.0);
                let bar = Rect::from_min_max(pos2(slot.min.x, slot.max.y - h), slot.max);
                if cell.ghost {
                    paint.rect_stroke(bar, 2.0, Stroke::new(1.5, hue));
                } else {
                    paint.rect_filled(bar, 2.0, hue);
                }
            }
            if st % GROOVE_STEPS_PER_BAR == 0 {
                paint.rect_filled(
                    Rect::from_min_size(pos2(x0 + c as f32 * cw - 1.0, y0), vec2(2.0, row_h)),
                    0.0,
                    theme().text_dim.gamma_multiply(0.6),
                );
            }
        }
        if playing && abs_step_now != u32::MAX {
            let abs = abs_step_now as usize;
            if abs >= first && abs < first + cols {
                let hx = x0 + (abs - first) as f32 * cw;
                paint.rect_filled(
                    Rect::from_min_size(pos2(hx, y0), vec2(cw, row_h)),
                    0.0,
                    theme().accent_green.gamma_multiply(0.10),
                );
            }
        }

        // ── Edición directa en la fila (mismos gestos que la pestaña Step) ──
        let cell_at = |pos: Pos2| -> Option<usize> {
            if pos.x < x0 || pos.y < y0 || pos.y > y0 + row_h {
                return None;
            }
            let c = ((pos.x - x0) / cw) as usize;
            (c < cols && first + c < total_steps).then_some(first + c)
        };
        let origin = ui.input(|i| i.pointer.press_origin());
        // Al empezar a editar la vista deja de seguir, para que no se mueva el compás.
        if resp.is_pointer_button_down_on() && origin.and_then(cell_at).is_some() {
            self.groove_follow_playhead = false;
        }
        if resp.drag_started_by(egui::PointerButton::Primary) {
            if let Some(st) = origin.and_then(cell_at) {
                let cell = pattern.cell[pc][st];
                self.groove_drag = Some((pc, st, i32::from(cell.vel), cell.on()));
            }
        }
        if resp.dragged_by(egui::PointerButton::Primary) {
            if let (Some(d), Some(pos), Some(o)) =
                (self.groove_drag, resp.interact_pointer_pos(), origin)
            {
                if d.3 {
                    shared
                        .groove
                        .set_cell_vel(d.0, d.1, d.2 + ((o.y - pos.y) * 1.3) as i32);
                }
            }
        }
        if resp.drag_stopped() {
            self.groove_drag = None;
        }
        if resp.clicked_by(egui::PointerButton::Primary) {
            if let Some(st) = resp.interact_pointer_pos().and_then(cell_at) {
                shared.groove.toggle_cell(pc, st);
            }
        }
        if resp.secondary_clicked() {
            if let Some(st) = resp.interact_pointer_pos().and_then(cell_at) {
                shared.groove.toggle_ghost(pc, st);
            }
        }
        if resp.clicked_by(egui::PointerButton::Middle) {
            if let Some(st) = resp.interact_pointer_pos().and_then(cell_at) {
                match self.groove_edit_clip {
                    Some((tr, sc)) => {
                        let (pid, step) = groove_make_unique_for_clip_step(shared, tr, sc, pc, st);
                        cycle_groove_cell_shared(shared, pid, pc, step);
                    }
                    None => shared.groove.toggle_cell(pc, st),
                }
            }
        }
    }

    pub(in crate::view) fn groove_mixer_tab(
        &mut self,
        ui: &mut egui::Ui,
        shared: &Arc<SessionShared>,
    ) {
        use caja_core::pieces::{PAD_ORDER, PIECES};

        // Misma fuente de verdad que el MK3 y el hilo de audio.
        let kit = shared.kit.clone();
        let cfg = kit.snapshot_cfg();

        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("GROOVE MIXER")
                    .color(theme().accent_gold)
                    .size(12.0)
                    .strong(),
            );
            ui.label(
                egui::RichText::new("· estilo consola analógica")
                    .color(theme().text_dim)
                    .size(10.0),
            );
        });
        ui.label(
            egui::RichText::new("MK3: pad selecciona · ENCODER = pan · touchstrip = volumen")
                .color(theme().text_dim)
                .size(10.0),
        );
        ui.add_space(6.0);

        // Strips verticales (mismo lenguaje visual que el mixer principal)
        egui::ScrollArea::horizontal()
            .id_source("gm_mixer_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    for i in 0..cfg.len() {
                        let pc = PAD_ORDER[i.min(PAD_ORDER.len() - 1)];
                        let sel = self.groove_sel_pad == i;
                        let border = if sel {
                            egui::Stroke::new(1.5, theme().accent_gold)
                        } else {
                            egui::Stroke::new(1.0, theme().strip_border)
                        };

                        egui::Frame::none()
                            .fill(theme().strip_bg)
                            .rounding(Rounding::same(5.0))
                            .stroke(border)
                            .inner_margin(4.0)
                            .show(ui, |ui| {
                                ui.vertical(|ui| {
                                    ui.set_width(56.0);

                                    // Nombre de la celda (click = seleccionar)
                                    let name = trunc(groove_pad_name(i.min(PAD_ORDER.len() - 1)), 7);
                                    let col = if sel { theme().accent_gold } else { theme().text_bright };
                                    let head = ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(format!("{} {}", i + 1, name))
                                                .size(10.0)
                                                .color(col)
                                                .strong(),
                                        )
                                        .sense(egui::Sense::click()),
                                    );
                                    if head.clicked() {
                                        self.groove_select_pad(shared, i);
                                        self.inspector_focus = InspectorFocus::GrooveMixer;
                                        self.inspector_bus = None;
                                    }

                                    // Pan knob
                                    let mut pan = cfg[i].pan_norm();
                                    if widgets::knob(ui, &mut pan, -1.0, 1.0, 0.0, "Pan") {
                                        self.groove_select_pad(shared, i);
                                        kit.set_pan(
                                            i,
                                            (pan.clamp(-1.0, 1.0) * 1000.0).round() as i16,
                                        );
                                    }

                                    // Gain como fader (0..2 → normalizado visual 0..1)
                                    let mut gain = cfg[i].gain_linear();
                                    let mut gain_norm = (gain / 2.0).clamp(0.0, 1.0);
                                    if widgets::fader(ui, &mut gain_norm, 90.0, 0.0) {
                                        gain = gain_norm * 2.0;
                                        self.groove_select_pad(shared, i);
                                        kit.set_gain(
                                            i,
                                            (gain.clamp(0.0, 2.0) * 1000.0).round() as u16,
                                        );
                                    }
                                    let db = if gain <= 0.0001 {
                                        "-inf".into()
                                    } else {
                                        format!("{:+.1}", 20.0 * gain.log10())
                                    };
                                    ui.label(egui::RichText::new(db).size(9.0).color(theme().text_dim));

                                    // M / S
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 2.0;
                                        let mut mute = cfg[i].mute;
                                        if ui
                                            .add(
                                                egui::Button::new(
                                                    egui::RichText::new("M").size(10.0),
                                                )
                                                .fill(if mute {
                                                    theme().state_trigger.gamma_multiply(0.85)
                                                } else {
                                                    theme().panel_raised
                                                })
                                                .min_size(vec2(18.0, 16.0)),
                                            )
                                            .clicked()
                                        {
                                            mute = !mute;
                                            self.groove_select_pad(shared, i);
                                            kit.set_mute(i, mute);
                                        }
                                        let mut solo = cfg[i].solo;
                                        if ui
                                            .add(
                                                egui::Button::new(
                                                    egui::RichText::new("S").size(10.0),
                                                )
                                                .fill(if solo {
                                                    theme().state_stop.gamma_multiply(0.85)
                                                } else {
                                                    theme().panel_raised
                                                })
                                                .min_size(vec2(18.0, 16.0)),
                                            )
                                            .clicked()
                                        {
                                            solo = !solo;
                                            self.groove_select_pad(shared, i);
                                            kit.set_solo(i, solo);
                                        }
                                    });

                                    ui.label(
                                        egui::RichText::new(format!("n{}", 36 + i))
                                            .size(9.0)
                                            .color(theme().text_dim),
                                    );
                                });
                            });
                    }
                });
            });
    }

    pub(in crate::view) fn groove_step_tab(
        &mut self,
        ui: &mut egui::Ui,
        shared: &Arc<SessionShared>,
    ) {
        use lanzadera_core::groove::GROOVE_STEPS_PER_BAR;
        use caja_core::pieces::{PAD_ORDER, PIECES};

        // Si está vinculado a un clip Groove, mostrar/reflejar su secuencia y compases.
        self.groove_clip_sequence_panel(ui, shared);

        let (pattern, notes) = match &self.groove_snap {
            Some(s) => (s.pattern.clone(), s.notes),
            None => {
                ui.label("Cargando patrón…");
                return;
            }
        };

        // Si hay clip Groove vinculado, mostrar los compases reales del clip (aunque el patrón se repita).
        let clip_bars_override: Option<usize> = if self.groove_edit_bind_clip {
            self.groove_edit_clip.and_then(|(track, scene)| {
                let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
                st.tracks.get(track).and_then(|tr| tr.clips.get(scene)).and_then(|c| c.as_ref())
                    .and_then(|c| c.groove_sequence.as_ref())
                    .map(|seq| ((seq.length_ticks_total() as f32 / lanzadera_core::TICKS_PER_BAR as f32).ceil().max(1.0) as usize))
            })
        } else { None };
        let bars = clip_bars_override.unwrap_or(pattern.bars.max(1));
        let total_steps = bars * lanzadera_core::groove::GROOVE_STEPS_PER_BAR;
        let rack_like = self.groove_view == 1 || self.groove_event;
        // EVENT y Rack: 1 compás · Piano Roll: 2 compases por página
        let per_page = if rack_like { 1usize } else { 2usize };
        let pages = bars.div_ceil(per_page).max(1);

        // Seguir el compás/página que está sonando.
        let abs_step_now = shared
            .caja_sched
            .current_abs_step
            .load(std::sync::atomic::Ordering::Relaxed);
        let playing = shared
            .caja_sched
            .enabled
            .load(std::sync::atomic::Ordering::Relaxed);

        if self.groove_follow_playhead && playing && abs_step_now != u32::MAX {
            let abs_bar = (abs_step_now as usize / GROOVE_STEPS_PER_BAR).min(bars.saturating_sub(1));

            if rack_like {
                self.groove_bar = abs_bar;
            } else {
                self.groove_page = (abs_bar / per_page).min(pages.saturating_sub(1));
            }
        }

        shared
            .groove_bar
            .store(self.groove_bar, std::sync::atomic::Ordering::Relaxed);
        shared
            .groove_page
            .store(self.groove_page, std::sync::atomic::Ordering::Relaxed);
        shared
            .groove_view
            .store(self.groove_view as u8, std::sync::atomic::Ordering::Relaxed);
        self.groove_bar = self.groove_bar.min(bars - 1);
        self.groove_page = self.groove_page.min(pages - 1);

        let first = if rack_like {
            self.groove_bar * GROOVE_STEPS_PER_BAR
        } else {
            self.groove_page * per_page * GROOVE_STEPS_PER_BAR
        };
        let cols = (per_page * GROOVE_STEPS_PER_BAR).min(total_steps.saturating_sub(first));

        let abs_step_now = shared
            .caja_sched
            .current_abs_step
            .load(std::sync::atomic::Ordering::Relaxed);
        let playing = shared
            .caja_sched
            .enabled
            .load(std::sync::atomic::Ordering::Relaxed);

        // ── Cabecera ──
        let visible = super::step_tools::visible_pattern_steps(first, cols, pattern.steps());
        ui.horizontal_wrapped(|ui| {
            if ui
                .selectable_label(self.groove_view == 0 && !self.groove_event, "Piano Roll")
                .clicked()
            {
                self.groove_view = 0;
                shared
                    .groove_view
                    .store(0, std::sync::atomic::Ordering::Relaxed);
                shared
                    .mk3_event_mode
                    .store(false, std::sync::atomic::Ordering::Relaxed);
            }
            if ui.selectable_label(rack_like, "Rack").clicked() {
                self.groove_view = 1;
                shared
                    .groove_view
                    .store(1, std::sync::atomic::Ordering::Relaxed);
            }
            if self.groove_event {
                ui.label(
                    egui::RichText::new("EVENT")
                        .color(theme().accent)
                        .strong()
                        .size(11.0),
                );
            }
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Modo").color(theme().text_dim).size(10.0));
                if ui
                    .selectable_label(self.groove_follow_playhead, "Seguir")
                    .on_hover_text("La vista avanza con la reproducción")
                    .clicked()
                {
                    self.groove_follow_playhead = true;
                    shared
                        .groove_follow_playhead
                        .store(true, std::sync::atomic::Ordering::Relaxed);
                    shared
                        .mk3_follow_playhead
                        .store(true, std::sync::atomic::Ordering::Relaxed);
                    let abs_step_now = shared
                        .caja_sched
                        .current_abs_step
                        .load(std::sync::atomic::Ordering::Relaxed);
                    let playing = shared
                        .caja_sched
                        .enabled
                        .load(std::sync::atomic::Ordering::Relaxed);
                    if playing && abs_step_now != u32::MAX {
                        let bars = self
                            .groove_snap
                            .as_ref()
                            .map(|s| s.pattern.bars)
                            .unwrap_or(1)
                            .max(1);
                        let per_page = if self.groove_view == 1 || self.groove_event {
                            1usize
                        } else {
                            2usize
                        };
                        let pages = bars.div_ceil(per_page).max(1);
                        let abs_bar =
                            (abs_step_now as usize / GROOVE_STEPS_PER_BAR).min(bars.saturating_sub(1));
                        if self.groove_view == 1 || self.groove_event {
                            self.groove_bar = abs_bar;
                        } else {
                            self.groove_page = (abs_bar / per_page).min(pages.saturating_sub(1));
                        }
                    }
                }
                if ui
                    .selectable_label(!self.groove_follow_playhead, "Editar")
                    .on_hover_text("La vista se queda en el compás que elijas")
                    .clicked()
                {
                    self.groove_follow_playhead = false;
                    shared
                        .groove_follow_playhead
                        .store(false, std::sync::atomic::Ordering::Relaxed);
                    shared
                        .mk3_follow_playhead
                        .store(false, std::sync::atomic::Ordering::Relaxed);
                }
            });
            ui.separator();
            if crate::icons::icon_button(ui, crate::icons::Icon::ChevronLeft, false, "Anterior")
                .clicked()
            {
                if rack_like {
                    self.groove_bar = self.groove_bar.saturating_sub(1);
                    shared
                        .groove_bar
                        .store(self.groove_bar, std::sync::atomic::Ordering::Relaxed);
                    shared
                        .groove_page
                        .store(self.groove_page, std::sync::atomic::Ordering::Relaxed);
                    shared
                        .groove_view
                        .store(self.groove_view as u8, std::sync::atomic::Ordering::Relaxed);
                } else {
                    self.groove_page = self.groove_page.saturating_sub(1);
                    shared
                        .groove_bar
                        .store(self.groove_bar, std::sync::atomic::Ordering::Relaxed);
                    shared
                        .groove_page
                        .store(self.groove_page, std::sync::atomic::Ordering::Relaxed);
                    shared
                        .groove_view
                        .store(self.groove_view as u8, std::sync::atomic::Ordering::Relaxed);
                }
            }
            if rack_like {
                ui.label(format!("Compás {}/{}", self.groove_bar + 1, bars));
            } else {
                let a = self.groove_page * per_page + 1;
                let b = (a + per_page - 1).min(bars);
                ui.label(format!(
                    "Compases {}-{} / {} · pág {}/{}",
                    a,
                    b,
                    bars,
                    self.groove_page + 1,
                    pages
                ));
            }
            if crate::icons::icon_button(ui, crate::icons::Icon::ChevronRight, false, "Siguiente")
                .clicked()
            {
                if rack_like {
                    self.groove_bar = (self.groove_bar + 1).min(bars - 1);
                    shared
                        .groove_bar
                        .store(self.groove_bar, std::sync::atomic::Ordering::Relaxed);
                    shared
                        .groove_page
                        .store(self.groove_page, std::sync::atomic::Ordering::Relaxed);
                    shared
                        .groove_view
                        .store(self.groove_view as u8, std::sync::atomic::Ordering::Relaxed);
                } else {
                    self.groove_page = (self.groove_page + 1).min(pages - 1);
                    shared
                        .groove_bar
                        .store(self.groove_bar, std::sync::atomic::Ordering::Relaxed);
                    shared
                        .groove_page
                        .store(self.groove_page, std::sync::atomic::Ordering::Relaxed);
                    shared
                        .groove_view
                        .store(self.groove_view as u8, std::sync::atomic::Ordering::Relaxed);
                }
            }
            if ui
                .button("↻")
                .on_hover_text("Ir al compás actual")
                .clicked()
            {
                let abs_step_now = shared
                    .caja_sched
                    .current_abs_step
                    .load(std::sync::atomic::Ordering::Relaxed);
                if abs_step_now != u32::MAX {
                    let abs_bar =
                        (abs_step_now as usize / GROOVE_STEPS_PER_BAR).min(bars.saturating_sub(1));
                    if rack_like {
                        self.groove_bar = abs_bar;
                    } else {
                        self.groove_page = (abs_bar / per_page).min(pages.saturating_sub(1));
                    }
                }
            }
            ui.separator();
            if !rack_like {
                if ui.selectable_label(self.groove_show_all, "Todas").clicked() {
                    self.groove_show_all = !self.groove_show_all;
                }
            }
            if ui.button("🔄").on_hover_text("Regenerar").clicked() {
                shared.groove.reroll(true);
            }
            ui.separator();
            self.groove_step_toolbar(ui, shared, visible);
        });
        ui.label(egui::RichText::new(
            "Clic: golpe (repetido) · Rueda central: golpe único (no repetido) · Arrastre vertical: velocidad · Clic derecho: ghost · SHIFT+◀▶ en MK3: cambiar vista · Arrastra el nombre de la fila (o SHIFT+arrastre) para mover sus golpes; con CTRL al soltar, copiar"
        ).color(theme().text_dim).size(10.0));
        ui.add_space(4.0);

        // ── Filas: en Rack/EVENT solo la celda elegida; en Roll todas ──
        let used = |pc: usize| (0..total_steps).any(|s| pattern.cell[pc][s].on());
        let mut rows: Vec<usize> = if rack_like {
            vec![self.groove_sel_pad.min(PAD_ORDER.len() - 1)]
        } else {
            (0..PAD_ORDER.len())
                .filter(|&r| self.groove_show_all || used(PAD_ORDER[r]) || r == self.groove_sel_pad)
                .collect()
        };

        // Mientras se arrastra una fila, las demás aparecen al final como destino.
        if self.groove_row_drag.is_some() {
            for r in 0..PAD_ORDER.len() {
                if !rows.contains(&r) {
                    rows.push(r);
                }
            }
        }

        let name_w = 104.0;
        let rh = if rack_like { 46.0 } else { 17.0 };
        let avail_w = (ui.available_width() - name_w - 12.0).max(80.0);
        let cw = (avail_w / cols.max(1) as f32)
            .floor()
            .max(if rack_like { 18.0 } else { 7.0 });

        let scroll_id = if rack_like { "gm_rack" } else { "gm_roll" };
        egui::ScrollArea::both()
            .id_source(scroll_id)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let head_h = 16.0;
                let grid_h = rows.len() as f32 * rh;
                let grid_w = cw * cols as f32;
                let total = vec2(name_w + grid_w + 4.0, head_h + grid_h + 4.0);
                let (outer, _) = ui.allocate_exact_size(total, egui::Sense::hover());
                let paint = ui.painter_at(outer);
                let x0 = outer.min.x + name_w;
                let y0 = outer.min.y + head_h;
                let grid = Rect::from_min_size(pos2(x0, y0), vec2(grid_w, grid_h));

                for c in 0..cols {
                    let st = first + c;
                    let is_bar = st % GROOVE_STEPS_PER_BAR == 0;
                    let is_beat = st % 4 == 0;
                    let lbl = if is_bar {
                        format!("▸{}", st / GROOVE_STEPS_PER_BAR + 1)
                    } else if is_beat {
                        format!("{}", st % GROOVE_STEPS_PER_BAR + 1)
                    } else {
                        "·".into()
                    };
                    let col = if is_bar {
                        egui::Color32::WHITE
                    } else if is_beat {
                        theme().text_dim
                    } else {
                        theme().text_dim.gamma_multiply(0.5)
                    };
                    paint.text(
                        pos2(x0 + c as f32 * cw + cw * 0.5, outer.min.y + head_h * 0.5),
                        Align2::CENTER_CENTER,
                        lbl,
                        FontId::proportional(9.0),
                        col,
                    );
                }

                // Fila bajo el cursor: sus golpes visibles quedan seleccionados.
                let row_at = |pos: Pos2| -> Option<usize> {
                    if !paint.clip_rect().contains(pos) || pos.y < y0 || pos.x < outer.min.x || pos.x > x0 + grid_w {
                        return None;
                    }
                    rows.get(((pos.y - y0) / rh) as usize).map(|&pad| PAD_ORDER[pad])
                };
                let pointer = ui.input(|i| i.pointer.latest_pos());
                let hover_pc = pointer.filter(|_| ui.ui_contains_pointer()).and_then(row_at);
                let focus_pc = self.groove_row_drag.or(hover_pc);

                for (r, &pad) in rows.iter().enumerate() {
                    let pc = PAD_ORDER[pad];
                    let ry = y0 + r as f32 * rh;
                    let sel = pad == self.groove_sel_pad;
                    let row_rect =
                        Rect::from_min_size(pos2(outer.min.x, ry), vec2(name_w - 2.0, rh));
                    if r % 2 == 1 {
                        paint.rect_filled(
                            Rect::from_min_size(pos2(x0, ry), vec2(grid_w, rh)),
                            0.0,
                            theme().panel.gamma_multiply(0.35),
                        );
                    }
                    if sel {
                        paint.rect_filled(row_rect, 2.0, theme().accent.gamma_multiply(0.22));
                    }
                    let hue = PAD_PALETTE[pad % PAD_PALETTE.len()];
                    paint.rect_filled(
                        Rect::from_min_size(pos2(outer.min.x, ry + 2.0), vec2(3.0, rh - 4.0)),
                        1.0,
                        hue,
                    );
                    paint.text(
                        pos2(outer.min.x + 7.0, ry + rh * 0.5),
                        Align2::LEFT_CENTER,
                        trunc(groove_pad_name(pad), 13),
                        FontId::proportional(10.0),
                        if sel {
                            theme().accent
                        } else {
                            lighten(theme().text_dim, 0.45)
                        },
                    );
                    paint.text(
                        pos2(outer.min.x + name_w - 6.0, ry + rh * 0.5),
                        Align2::RIGHT_CENTER,
                        format!("{}", notes[pc]),
                        FontId::proportional(9.0),
                        theme().text_dim,
                    );

                    for c in 0..cols {
                        let st = first + c;
                        if st >= total_steps {
                            break;
                        }
                        let pat_steps = pattern.steps().max(1);
                        // Si hay clip vinculado, resolver celda desde la secuencia del clip (refleja únicos/repeticiones reales).
                        let (cell, is_repeat) = if let (true, Some((tr, sc))) = (self.groove_edit_bind_clip, self.groove_edit_clip) {
                            let st_state = shared.state.lock().unwrap_or_else(|e| e.into_inner());
                            if let Some(seq) = st_state.tracks.get(tr).and_then(|trr| trr.clips.get(sc)).and_then(|c| c.as_ref()).and_then(|c| c.groove_sequence.as_ref()) {
                                let tick = st as u64 * lanzadera_core::groove::GROOVE_TICKS_PER_STEP;
                                let mut found: Option<(lanzadera_core::groove::GrooveCell, bool)> = None;
                                for b in &seq.blocks {
                                    if b.muted { continue; }
                                    let span = b.length_ticks_total();
                                    if tick < b.start_tick || tick >= b.start_tick.saturating_add(span) { continue; }
                                    if let Some(pat) = st_state.groove_pattern_bank.pattern(b.pattern_id) {
                                        let pat_len = pat.length_ticks().max(1);
                                        let repeat = ((tick.saturating_sub(b.start_tick)) / pat_len) as u32;
                                        let base = b.start_tick + repeat as u64 * pat_len;
                                        let step_in = (((tick.saturating_sub(base)) / lanzadera_core::groove::GROOVE_TICKS_PER_STEP) % pat.steps().max(1) as u64) as usize;
                                        found = Some((pat.cell_at(pc, step_in), repeat > 0 || b.repeats > 1));
                                        break;
                                    }
                                }
                                found.unwrap_or_else(|| {
                                    let c = pattern.cell[pc][st % pat_steps];
                                    (lanzadera_core::groove::GrooveCell { vel: c.vel, ghost: c.ghost }, st / pat_steps > 0)
                                })
                            } else {
                                let c = pattern.cell[pc][st % pat_steps];
                                (lanzadera_core::groove::GrooveCell { vel: c.vel, ghost: c.ghost }, st / pat_steps > 0)
                            }
                        } else {
                            let c = pattern.cell[pc][st % pat_steps];
                            (lanzadera_core::groove::GrooveCell { vel: c.vel, ghost: c.ghost }, st / pat_steps > 0)
                        };
                        let slot = Rect::from_min_size(
                            pos2(x0 + c as f32 * cw + 1.0, ry + 1.0),
                            vec2(cw - 2.0, rh - 2.0),
                        );
                        let is_active = playing
                            && abs_step_now != u32::MAX
                            && abs_step_now as usize == st;
                        let slot_fill = if is_active {
                            theme().accent.gamma_multiply(0.18)
                        } else {
                            theme().panel
                        };
                        paint.rect_filled(slot, 2.0, slot_fill);
                        if cell.on() {
                            let h = (slot.height() * f32::from(cell.vel) / 127.0).max(3.0);
                            let bar =
                                Rect::from_min_max(pos2(slot.min.x, slot.max.y - h), slot.max);
                            // atenuar repeticiones para indicar que son "espejo"
                            let alpha_mul = if is_repeat { 0.55 } else { 1.0 };
                            let hue2 = if is_repeat { hue.gamma_multiply(alpha_mul) } else { hue };
                            if cell.ghost {
                                paint.rect_stroke(bar, 2.0, Stroke::new(1.5, hue2));
                            } else {
                                paint.rect_filled(bar, 2.0, hue2);
                            }
                        }
                        if is_active {
                            paint.rect_stroke(slot, 2.0, Stroke::new(1.5, theme().accent));
                        }
                        if focus_pc == Some(pc) && cell.on() {
                            paint.rect_stroke(slot, 2.0, Stroke::new(1.5, egui::Color32::WHITE));
                        }
                    }
                    for c in 0..=cols {
                        let st = first + c;
                        if st % GROOVE_STEPS_PER_BAR == 0 {
                            paint.rect_filled(
                                Rect::from_min_size(
                                    pos2(x0 + c as f32 * cw - 1.0, y0),
                                    vec2(2.0, grid_h),
                                ),
                                0.0,
                                theme().text_dim.gamma_multiply(0.7),
                            );
                        } else if st % 4 == 0 {
                            paint.rect_filled(
                                Rect::from_min_size(
                                    pos2(x0 + c as f32 * cw, y0),
                                    vec2(1.0, grid_h),
                                ),
                                0.0,
                                theme().text_dim.gamma_multiply(0.3),
                            );
                        }
                    }
                }

                if playing && rack_like && abs_step_now != u32::MAX {
                    let abs_step = abs_step_now as usize;
                    if abs_step >= first && abs_step < first + cols {
                        let hx = x0 + (abs_step - first) as f32 * cw;
                        paint.rect_filled(
                            Rect::from_min_size(pos2(hx, outer.min.y), vec2(cw, head_h + grid_h)),
                            0.0,
                            theme().accent.gamma_multiply(0.13),
                        );
                        paint.rect_filled(
                            Rect::from_min_size(pos2(hx, outer.min.y), vec2(2.0, head_h + grid_h)),
                            0.0,
                            theme().accent,
                        );
                    }
                }

                let cell_at = |pos: Pos2| -> Option<(usize, usize)> {
                    if !grid.contains(pos) {
                        return None;
                    }
                    let c = ((pos.x - x0) / cw) as usize;
                    let r = ((pos.y - y0) / rh) as usize;
                    let pad = *rows.get(r)?;
                    let st = first + c;
                    if st >= total_steps {
                        return None;
                    }
                    Some((PAD_ORDER[pad], st))
                };
                let resp = ui.interact(grid, ui.id().with("gm_grid"), Sense::click_and_drag());
                let names = Rect::from_min_size(outer.min, vec2(name_w, head_h + grid_h));
                let nresp = ui.interact(names, ui.id().with("gm_names"), Sense::click_and_drag());
                let shift = ui.input(|i| i.modifiers.shift);
                let row_drag_start = (nresp.drag_started_by(egui::PointerButton::Primary)
                    || (shift && resp.drag_started_by(egui::PointerButton::Primary)))
                .then(|| ui.input(|i| i.pointer.press_origin()).and_then(row_at))
                .flatten();
                if let Some(pc) = row_drag_start {
                    self.groove_row_drag = Some(pc);
                    let pad = PAD_ORDER.iter().position(|&x| x == pc).unwrap_or(0);
                    self.groove_select_pad(shared, pad);
                }
                if let Some(src) = self.groove_row_drag {
                    let dst = pointer.and_then(row_at);
                    let (released, down, copy) = ui.input(|i| {
                        (i.pointer.any_released(), i.pointer.primary_down(), i.modifiers.command)
                    });
                    if let (Some(pos), Some(dst)) = (pointer, dst) {
                        let name = |pc| groove_pad_name(PAD_ORDER.iter().position(|&x| x == pc).unwrap_or(0));
                        ui.painter().text(
                            pos + vec2(14.0, -10.0),
                            Align2::LEFT_BOTTOM,
                            format!("{} {} → {}", if copy { "Copiar" } else { "Mover" }, name(src), name(dst)),
                            FontId::proportional(12.0),
                            egui::Color32::WHITE,
                        );
                    }
                    if released || !down {
                        if let Some(dst) = dst.filter(|_| released) {
                            self.step_move_row(shared, (src, dst), visible, copy);
                        }
                        self.groove_row_drag = None;
                    }
                }
                if nresp.clicked() {
                    if let Some(pos) = nresp.interact_pointer_pos() {
                        if pos.y >= y0 {
                            let r = ((pos.y - y0) / rh) as usize;
                            if let Some(&pad) = rows.get(r) {
                                self.groove_select_pad(shared, pad);
                            }
                        }
                    }
                }
                let pat_steps = pattern.steps().max(1);
                if !shift && resp.drag_started_by(egui::PointerButton::Primary) {
                    if let Some((pc, st)) = ui.input(|i| i.pointer.press_origin()).and_then(cell_at)
                    {
                        let stp = st % pat_steps;
                        let cell = pattern.cell[pc][stp];
                        self.groove_drag = Some((pc, stp, i32::from(cell.vel), cell.on()));
                        let pad = PAD_ORDER.iter().position(|&x| x == pc).unwrap_or(0);
                        self.groove_select_pad(shared, pad);
                    }
                }
                if resp.dragged_by(egui::PointerButton::Primary) {
                    if let (Some(d), Some(pos), Some(o)) = (
                        self.groove_drag,
                        resp.interact_pointer_pos(),
                        ui.input(|i| i.pointer.press_origin()),
                    ) {
                        if d.3 {
                            shared.groove.set_cell_vel(
                                d.0,
                                d.1,
                                d.2 + ((o.y - pos.y) * 1.3) as i32,
                            );
                        }
                    }
                }
                if resp.drag_stopped() {
                    self.groove_drag = None;
                }
                if resp.clicked_by(egui::PointerButton::Primary) {
                    if let Some((pc, st)) = resp.interact_pointer_pos().and_then(cell_at) {
                        shared.groove.toggle_cell(pc, st % pat_steps);
                        let pad = PAD_ORDER.iter().position(|&x| x == pc).unwrap_or(0);
                        self.groove_select_pad(shared, pad);
                    }
                }
                if resp.secondary_clicked() {
                    if let Some((pc, st)) = resp.interact_pointer_pos().and_then(cell_at) {
                        shared.groove.toggle_ghost(pc, st % pat_steps);
                    }
                }
                // Clic rueda central: edición única en el clip vinculado (si aplica) sin afectar repeticiones.
                let mid_id = ui.id().with("groove_mid_drag");
                if resp.drag_started_by(egui::PointerButton::Middle) {
                    if let Some((pc, st)) = ui.input(|i| i.pointer.press_origin()).and_then(cell_at) {
                        let pat_steps = pattern.steps().max(1);
                        let stp = st % pat_steps;
                        let cell = pattern.cell[pc][stp];
                        // Si hay clip groove vinculado, clonar patrón y editar esa ocurrencia.
                        if let Some((tr, sc)) = self.groove_edit_clip {
                            let (pid, step) = groove_make_unique_for_clip_step(shared, tr, sc, pc, st);
                            ui.ctx().data_mut(|d| d.insert_temp(mid_id, (pid, pc, step, i32::from(cell.vel), cell.on(), true)));
                        } else {
                            // sin clip vinculado: edición directa sobre el patrón (repetición = mismo patrón)
                            ui.ctx().data_mut(|d| d.insert_temp(mid_id, (u64::MAX, pc, stp, i32::from(cell.vel), cell.on(), false)));
                        }
                        let pad = PAD_ORDER.iter().position(|&x| x == pc).unwrap_or(0);
                        self.groove_select_pad(shared, pad);
                    }
                }
                if resp.dragged_by(egui::PointerButton::Middle) {
                    let d = ui.ctx().data(|d| d.get_temp::<(u64, usize, usize, i32, bool, bool)>(mid_id));
                    if let (Some(d), Some(pos), Some(o)) = (d, resp.interact_pointer_pos(), ui.input(|i| i.pointer.press_origin())) {
                        if d.4 {
                            if d.5 { set_groove_cell_vel_shared(shared, d.0, d.1, d.2, d.3 + ((o.y - pos.y) * 1.3) as i32); }
                            else { shared.groove.set_cell_vel(d.1, d.2, d.3 + ((o.y - pos.y) * 1.3) as i32); }
                        }
                    }
                }
                if resp.drag_stopped_by(egui::PointerButton::Middle) {
                    let d = ui.ctx().data(|d| d.get_temp::<(u64, usize, usize, i32, bool, bool)>(mid_id));
                    if let Some(d) = d {
                        let dragged = ui.input(|i| i.pointer.press_origin().zip(i.pointer.interact_pos()).map(|(a,b)|(a.y-b.y).abs() > 3.0).unwrap_or(false));
                        if !dragged {
                            if d.5 { cycle_groove_cell_shared(shared, d.0, d.1, d.2); }
                            else { shared.groove.toggle_cell(d.1, d.2); }
                        }
                        ui.ctx().data_mut(|dm| dm.remove::<(u64, usize, usize, i32, bool, bool)>(mid_id));
                    }
                }
            });
    }
}

fn cycle_groove_cell_shared(shared: &SessionShared, pattern_id: u64, pad: usize, step: usize) {
    if pad >= 25 { return; }
    let (cur, slot) = {
        let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
        let cur = st.groove_pattern_bank.pattern(pattern_id).map(|p| p.cell_at(pad, step)).unwrap_or_default();
        let slot = st.groove_pattern_bank.caja_slots.iter().position(|&id| id == pattern_id);
        (cur, slot)
    };
    let new_cell = if !cur.on() { lanzadera_core::groove::GrooveCell { vel: 100, ghost: false } }
        else if !cur.ghost && cur.vel > 80 { lanzadera_core::groove::GrooveCell { vel: 60, ghost: false } }
        else if !cur.ghost { lanzadera_core::groove::GrooveCell { vel: 35, ghost: true } }
        else { lanzadera_core::groove::GrooveCell { vel: 0, ghost: false } };
    shared.edit(|st| { if let Some(p) = st.groove_pattern_bank.pattern_mut(pattern_id) { p.set_cell(pad, step, new_cell); } });
    if let Some(slot) = slot { shared.groove.edit_caja_cell(slot, pad, step, new_cell.vel, new_cell.ghost); }
}

fn set_groove_cell_vel_shared(shared: &SessionShared, pattern_id: u64, pad: usize, step: usize, vel: i32) {
    if pad >= 25 { return; }
    let vel = vel.clamp(1, 127) as u8;
    let (slot, ghost, on) = {
        let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
        let slot = st.groove_pattern_bank.caja_slots.iter().position(|&id| id == pattern_id);
        let cur = st.groove_pattern_bank.pattern(pattern_id).map(|p| p.cell_at(pad, step)).unwrap_or_default();
        (slot, cur.ghost, cur.on())
    };
    if !on { return; }
    shared.edit(|st| {
        if let Some(p) = st.groove_pattern_bank.pattern_mut(pattern_id) {
            let mut c = p.cell_at(pad, step);
            c.vel = vel;
            p.set_cell(pad, step, c);
        }
    });
    if let Some(slot) = slot { shared.groove.edit_caja_cell(slot, pad, step, vel, ghost); }
}

/// Para el editor interno de Groove: si hay clip vinculado, hace única la ocurrencia del patrón
/// correspondiente al paso `step_abs` (paso absoluto en el patrón) y devuelve (pattern_id, step).
/// Si no puede determinar ocurrencia, devuelve (pattern_id actual, step_abs).
fn groove_make_unique_for_clip_step(shared: &SessionShared, track: usize, scene: usize, _pad: usize, step_abs: usize) -> (u64, usize) {
    let mut out = (0u64, step_abs);
    shared.edit(|st| {
        let mut bank = std::mem::take(&mut st.groove_pattern_bank);
        let Some(seq) = st.tracks.get_mut(track).and_then(|tr| tr.clips.get_mut(scene)).and_then(|c| c.as_mut()).and_then(|c| c.groove_sequence.as_mut()) else {
            // fallback: use active pattern
            let pid = bank.caja_slots.get(0).copied().unwrap_or(0);
            out = (pid, step_abs);
            st.groove_pattern_bank = bank;
            return;
        };
        // find block that contains this step (by tick)
        let tick = step_abs as u64 * lanzadera_core::groove::GROOVE_TICKS_PER_STEP;
        let bi = seq.blocks.iter().position(|b| tick >= b.start_tick && tick < b.start_tick.saturating_add(b.length_ticks_total()));
        let Some(bi) = bi else {
            let pid = seq.blocks.first().map(|b| b.pattern_id).unwrap_or(0);
            out = (pid, step_abs % 16);
            st.groove_pattern_bank = bank;
            return;
        };
        let b = seq.blocks[bi].clone();
        let Some(pat) = bank.pattern(b.pattern_id).cloned() else { st.groove_pattern_bank = bank; return; };
        let pat_len = pat.length_ticks().max(1);
        let span = b.length_ticks_total();
        let total_reps = (span / pat_len).max(1) as u32;
        let repeat = ((tick.saturating_sub(b.start_tick)) / pat_len) as u32;
        let step_in_pat = (((tick.saturating_sub(b.start_tick)) % pat_len) / lanzadera_core::groove::GROOVE_TICKS_PER_STEP) as usize;
        if total_reps <= 1 && b.repeats <= 1 {
            out = (b.pattern_id, step_in_pat);
            st.groove_pattern_bank = bank;
            return;
        }
        let rep = repeat.min(total_reps.saturating_sub(1));
        let occ_start = b.start_tick + rep as u64 * pat_len;
        let occ_len = pat_len.min(span.saturating_sub(rep as u64 * pat_len)).max(1);
        let new_id = bank.next_id.max(1);
        bank.next_id = new_id.saturating_add(1);
        let mut p2 = pat.clone();
        p2.id = new_id;
        p2.name = format!("{} unique", p2.name);
        bank.patterns.push(p2);
        let mut new_blocks: Vec<lanzadera_core::groove::PatternBlock> = Vec::new();
        if rep > 0 { let mut before = b.clone(); before.repeats = rep; before.length_ticks = pat_len; new_blocks.push(before); }
        let mut mid = b.clone(); mid.pattern_id = new_id; mid.start_tick = occ_start; mid.length_ticks = occ_len; mid.repeats = 1; new_blocks.push(mid);
        let after_reps = total_reps.saturating_sub(rep + 1);
        if after_reps > 0 { let mut after = b.clone(); after.start_tick = occ_start + occ_len; after.repeats = after_reps; after.length_ticks = pat_len; new_blocks.push(after); }
        seq.blocks.remove(bi);
        let insert_at = bi.min(seq.blocks.len());
        for (i, nb) in new_blocks.into_iter().enumerate() { seq.blocks.insert(insert_at + i, nb); }
        out = (new_id, step_in_pat);
        st.groove_pattern_bank = bank;
    });
    if out.0 == 0 {
        // fallback to active pattern
        let pid = shared.state.lock().unwrap_or_else(|e| e.into_inner()).groove_pattern_bank.caja_slots.get(0).copied().unwrap_or(0);
        out.0 = pid;
    }
    out
}

impl SessionView {
    pub(in crate::view) fn groove_pad_copy(&mut self, shared: &Arc<SessionShared>) {
        let pad = self.groove_sel_pad.min(24);
        let slot = shared.kit.snapshot_live().get(pad).map(|l| l.slot as usize).unwrap_or(0);
        if let Some(sample) = shared.caja_store.load_sample(pad, slot) {
            self.groove_pad_clipboard = Some(sample);
            self.groove_pad_clipboard_path = shared.pad_sample_path(pad, slot);
            self.msg = format!("Pad {} copiado", pad + 1);
        } else {
            self.msg = "Pad vacío (nada que copiar)".into();
        }
    }

    pub(in crate::view) fn groove_pad_cut(&mut self, shared: &Arc<SessionShared>) {
        let pad = self.groove_sel_pad.min(24);
        let slot = shared.kit.snapshot_live().get(pad).map(|l| l.slot as usize).unwrap_or(0);
        let sample = shared.caja_store.load_sample(pad, slot);
        if sample.is_none() {
            self.msg = "Pad vacío (nada que cortar)".into();
            return;
        }
        self.history_push_now(shared);
        self.groove_pad_clipboard = sample;
        self.groove_pad_clipboard_path = shared.pad_sample_path(pad, slot);
        shared.set_pad_sample(pad, None);
        shared.caja_store.set_bank_len(pad, 0);
        shared.kit.set_pin(pad, None);
        self.groove_wave_cache_pad[pad] = usize::MAX;
        self.groove_wave_cache[pad] = None;
        self.dirty = true;
        self.msg = format!("Pad {} cortado", pad + 1);
    }

    pub(in crate::view) fn groove_pad_paste(&mut self, shared: &Arc<SessionShared>) {
        let Some(sample) = self.groove_pad_clipboard.clone() else {
            self.msg = "No hay pad copiado".into();
            return;
        };
        let pad = self.groove_sel_pad.min(24);
        self.history_push_now(shared);
        shared.caja_store.store_sample(pad, 0, sample);
        shared.caja_store.set_bank_len(pad, 1);
        shared.kit.set_active_slot(pad, 0);
        shared.kit.set_pin(pad, None);
        if let Some(path) = self.groove_pad_clipboard_path.clone() {
            shared.set_pad_sample(pad, Some(path));
        }
        self.groove_wave_cache_pad[pad] = usize::MAX;
        self.groove_wave_cache[pad] = None;
        self.dirty = true;
        self.msg = format!("Sample pegado en pad {}", pad + 1);
    }

    pub(in crate::view) fn groove_pad_duplicate(&mut self, shared: &Arc<SessionShared>) {
        let pad = self.groove_sel_pad.min(24);
        let slot = shared.kit.snapshot_live().get(pad).map(|l| l.slot as usize).unwrap_or(0);
        let Some(sample) = shared.caja_store.load_sample(pad, slot) else {
            self.msg = "Pad vacío (nada que duplicar)".into();
            return;
        };
        let dst = (pad + 1) % 16;
        let path = shared.pad_sample_path(pad, slot);
        self.history_push_now(shared);
        shared.caja_store.store_sample(dst, 0, sample);
        shared.caja_store.set_bank_len(dst, 1);
        shared.kit.set_active_slot(dst, 0);
        shared.kit.set_pin(dst, None);
        if path.is_some() {
            shared.set_pad_sample(dst, path);
        }
        self.groove_wave_cache_pad[dst] = usize::MAX;
        self.groove_wave_cache[dst] = None;
        self.dirty = true;
        self.msg = format!("Pad {} duplicado en {}", pad + 1, dst + 1);
    }
}

impl SessionView {
    pub(in crate::view) fn groove_clip_sequence_panel(
        &mut self,
        ui: &mut egui::Ui,
        shared: &Arc<SessionShared>,
    ) {
        if !self.groove_edit_bind_clip { return; }
        let Some((track, scene)) = self.groove_edit_clip else { return; };
        let (name, mut bars, blocks_info, seq_len_ticks) = {
            let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
            let Some(c) = st.tracks.get(track).and_then(|tr| tr.clips.get(scene)).and_then(|c| c.as_ref()) else { return; };
            if !c.groove_sequence.is_some() { return; }
            let bars = (c.effective_loop_ticks() as f32 / lanzadera_core::TICKS_PER_BAR as f32).ceil().max(1.0) as u32;
            let mut infos: Vec<(u64, u64, u64, bool, i32)> = Vec::new();
            if let Some(seq) = c.groove_sequence.as_ref() {
                for b in &seq.blocks {
                    infos.push((b.pattern_id, b.start_tick, b.length_ticks_total(), b.muted, b.transpose));
                }
            }
            let seq_len = c.groove_sequence.as_ref().map(|g| g.length_ticks).unwrap_or(c.effective_loop_ticks());
            (c.name.clone(), bars, infos, seq_len)
        };

        egui::Frame::none()
            .fill(theme().panel)
            .stroke(egui::Stroke::new(1.0, theme().border))
            .rounding(egui::Rounding::same(4.0))
            .inner_margin(egui::Margin::symmetric(8.0, 6.0))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new(format!("Clip Groove: {}", name)).strong().color(theme().accent_gold).size(11.0));
                    ui.separator();
                    ui.label("Compases");
                    let mut b = bars as i32;
                    if ui.add(egui::DragValue::new(&mut b).range(1..=64)).changed() {
                        let new_bars = b.clamp(1, 64) as u64;
                        let new_ticks = new_bars * lanzadera_core::TICKS_PER_BAR;
                        self.history_push_now(shared);
                        shared.edit(|st| {
                            if let Some(c) = st.tracks.get_mut(track).and_then(|tr| tr.clips.get_mut(scene)).and_then(|c| c.as_mut()) {
                                c.loop_bars = new_bars.min(255) as u8;
                                if let Some(seq) = c.groove_sequence.as_mut() {
                                    seq.length_ticks = new_ticks;
                                }
                            }
                        });
                        self.dirty = true;
                    }
                    ui.separator();
                    ui.label(egui::RichText::new(format!("Variaciones/bloques: {}", blocks_info.len())).size(10.0).color(theme().text_dim));
                    if ui.small_button("Hacer único").on_hover_text("Clona patrones del clip para edición independiente").clicked() {
                        self.groove_make_clip_unique(shared, track, scene);
                    }
                });
                if !blocks_info.is_empty() {
                    ui.add_space(2.0);
                    egui::ScrollArea::horizontal().max_height(44.0).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            for (i, (pid, start, len, muted, trp)) in blocks_info.iter().enumerate() {
                                let start_bar = (*start as f32 / lanzadera_core::TICKS_PER_BAR as f32) + 1.0;
                                let len_bars = (*len as f32 / lanzadera_core::TICKS_PER_BAR as f32).max(0.25);
                                let label = format!("#{} P{} · b{:.1} · {:.1}c{}{}", i+1, pid, start_bar, len_bars, if *trp != 0 { format!(" t{}", trp) } else { "".into() }, if *muted { " M" } else { "" });
                                let col = if *muted { theme().text_dim } else { theme().text_primary };
                                ui.label(egui::RichText::new(label).size(10.0).color(col));
                                ui.separator();
                            }
                        });
                    });
                } else {
                    ui.label(egui::RichText::new("Sin bloques de variación (patrón único). Las ediciones de pasos afectan el patrón en el banco; usa “Hacer único” si está compartido.").size(10.0).color(theme().text_dim));
                }
            });
        ui.add_space(4.0);
    }
}

