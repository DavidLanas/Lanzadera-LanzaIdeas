use super::*;

impl SessionView {
    pub(crate) fn mixer(&mut self, ui: &mut egui::Ui, shared: &SessionShared, audio_on: bool) {
        let n = { shared.state.lock().unwrap().tracks.len() };
        let mut cmds = Vec::new();
        let mut add_track = false;
        let mut remove_track = false;
        let mut hover_track: Option<usize> = None;
        let mut hover_bus: Option<BusFocus> = None;

        let layout = self.mixer_layout;
        let spec = layout.spec();

        // Precompute S/M chip state
        let (any_solo, any_mute) = {
            let st = shared.state.lock().unwrap();
            let any_solo = st.tracks.iter().any(|t| t.solo);
            let any_mute = st.tracks.iter().any(|t| t.mute);
            (any_solo, any_mute)
        };

        ui.vertical(|ui| {
            // ── Título / toolbar del mixer ──
            ui.horizontal(|ui| {
                let title_resp = ui.add(
                    egui::Label::new(
                        egui::RichText::new("MIXER")
                            .size(11.0)
                            .strong()
                            .color(theme().accent_gold),
                    )
                    .sense(egui::Sense::click()),
                );
                title_resp.context_menu(|ui| {
                    ui.label(egui::RichText::new("Mixer").strong());
                    ui.separator();
                    ui.label("Layout");
                    for (i, l) in lanzadera_core::ALL_MIXER_LAYOUTS
                        .iter()
                        .copied()
                        .enumerate()
                    {
                        let sel = self.mixer_layout == l;
                        if ui.selectable_label(sel, l.name()).clicked() {
                            self.mixer_layout = l;
                            let id = l.id().to_string();
                            lanzadera_core::config::update(|c| c.mixer_layout = id);
                            ui.close_menu();
                        }
                        if i == 2 || i == 6 {
                            ui.separator();
                        }
                    }
                    ui.separator();
                    ui.label("Ley de escala");
                    for law in [
                        lanzadera_core::MeterScaleLaw::LinearDb,
                        lanzadera_core::MeterScaleLaw::FlLog,
                    ] {
                        let sel = self.meter_scale == law;
                        if ui.selectable_label(sel, law.name()).clicked() {
                            self.meter_scale = law;
                            let id = law.id().to_string();
                            lanzadera_core::config::update(|c| c.meter_scale = id);
                            ui.close_menu();
                        }
                    }
                    ui.separator();
                    let mut show_io = self.mixer_show_io;
                    if ui
                        .checkbox(&mut show_io, "Mostrar CH / IN / MONO")
                        .changed()
                    {
                        self.mixer_show_io = show_io;
                        lanzadera_core::config::update(|c| c.mixer_show_io = show_io);
                    }
                });

                ui.separator();
                // Selector de layout (caja)
                egui::ComboBox::from_id_source("mixer_layout_combo")
                    .selected_text(self.mixer_layout.name())
                    .width(110.0)
                    .show_ui(ui, |ui| {
                        for (i, l) in lanzadera_core::ALL_MIXER_LAYOUTS
                            .iter()
                            .copied()
                            .enumerate()
                        {
                            if ui
                                .selectable_label(self.mixer_layout == l, l.name())
                                .clicked()
                            {
                                self.mixer_layout = l;
                                let id = l.id().to_string();
                                lanzadera_core::config::update(|c| c.mixer_layout = id);
                            }
                            if i == 2 || i == 6 {
                                ui.separator();
                            }
                        }
                    });

                // Botón +
                let add_resp = ui.add_sized(
                    vec2(24.0, 22.0),
                    egui::Button::new("+").fill(theme().panel_raised),
                );
                let add_resp = add_resp.on_hover_text("Añadir pista de audio/instrumento");
                if add_resp.clicked() {
                    add_track = true;
                }
                if add_resp.hovered() {
                    set_hover_hint_simple(ui.ctx(), "Añadir pista de audio/instrumento");
                }

                // Chips S / M
                let s_active = any_solo;
                let s_mem = !self.mixer_solo_mem.is_empty();
                let s_fill = if s_active {
                    theme().accent_gold.gamma_multiply(0.55)
                } else if s_mem {
                    theme().panel_raised
                } else {
                    theme().panel_raised
                };
                let s_resp = ui.add(
                    egui::Button::new(egui::RichText::new("S").size(10.0).color(if s_active {
                        theme().text_bright
                    } else if s_mem {
                        theme().accent_gold
                    } else {
                        theme().text_dim
                    }))
                    .fill(s_fill)
                    .min_size(vec2(22.0, 20.0)),
                );
                if s_resp
                    .on_hover_text(if s_active {
                        "Hay solos activos: clic para limpiar (y recordar)"
                    } else if s_mem {
                        "Restaurar solos anteriores"
                    } else {
                        "Sin solos activos"
                    })
                    .clicked()
                {
                    if any_solo {
                        let mem = {
                            shared
                                .state
                                .lock()
                                .unwrap()
                                .tracks
                                .iter()
                                .map(|t| t.solo)
                                .collect::<Vec<_>>()
                        };
                        self.mixer_solo_mem = mem;
                        shared.edit(|st| {
                            for t in st.tracks.iter_mut() {
                                t.solo = false;
                            }
                        });
                    } else if !self.mixer_solo_mem.is_empty() {
                        let mem = std::mem::take(&mut self.mixer_solo_mem);
                        shared.edit(|st| {
                            for (t, v) in st.tracks.iter_mut().zip(mem.iter().copied()) {
                                t.solo = v;
                            }
                        });
                    }
                }
                let m_active = any_mute;
                let m_mem = !self.mixer_mute_mem.is_empty();
                let m_fill = if m_active {
                    theme().accent.gamma_multiply(0.35)
                } else {
                    theme().panel_raised
                };
                let m_resp = ui.add(
                    egui::Button::new(egui::RichText::new("M").size(10.0).color(if m_active {
                        theme().text_bright
                    } else if m_mem {
                        theme().accent
                    } else {
                        theme().text_dim
                    }))
                    .fill(m_fill)
                    .min_size(vec2(22.0, 20.0)),
                );
                if m_resp
                    .on_hover_text(if m_active {
                        "Hay mutes activos: clic para limpiar (y recordar)"
                    } else if m_mem {
                        "Restaurar mutes anteriores"
                    } else {
                        "Sin mutes activos"
                    })
                    .clicked()
                {
                    if any_mute {
                        let mem = {
                            shared
                                .state
                                .lock()
                                .unwrap()
                                .tracks
                                .iter()
                                .map(|t| t.mute)
                                .collect::<Vec<_>>()
                        };
                        self.mixer_mute_mem = mem;
                        shared.edit(|st| {
                            for t in st.tracks.iter_mut() {
                                t.mute = false;
                            }
                        });
                    } else if !self.mixer_mute_mem.is_empty() {
                        let mem = std::mem::take(&mut self.mixer_mute_mem);
                        shared.edit(|st| {
                            for (t, v) in st.tracks.iter_mut().zip(mem.iter().copied()) {
                                t.mute = v;
                            }
                        });
                    }
                }

                ui.separator();
                ui.label(
                    egui::RichText::new(format!("{} pistas · {}", n, self.mixer_layout.name()))
                        .size(10.0)
                        .color(theme().text_dim),
                );

                // CH/IN/MONO toggle (keep)
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let ch = ui.selectable_label(self.mixer_show_io, "CH/IN");
                    if ch
                        .on_hover_text("Mostrar u ocultar los controles CH · IN · MONO")
                        .clicked()
                    {
                        self.mixer_show_io = !self.mixer_show_io;
                        lanzadera_core::config::update(|c| c.mixer_show_io = self.mixer_show_io);
                    }
                    // ley de escala quick toggle
                    let law_lbl = match self.meter_scale {
                        lanzadera_core::MeterScaleLaw::LinearDb => "dB",
                        lanzadera_core::MeterScaleLaw::FlLog => "FL",
                    };
                    let law_btn = ui.selectable_label(false, law_lbl);
                    if law_btn
                        .on_hover_text("Ley de escala de medidores (clic para alternar)")
                        .clicked()
                    {
                        self.meter_scale = match self.meter_scale {
                            lanzadera_core::MeterScaleLaw::LinearDb => {
                                lanzadera_core::MeterScaleLaw::FlLog
                            }
                            lanzadera_core::MeterScaleLaw::FlLog => {
                                lanzadera_core::MeterScaleLaw::LinearDb
                            }
                        };
                        let id = self.meter_scale.id().to_string();
                        lanzadera_core::config::update(|c| c.meter_scale = id);
                    }
                });
            });

            ui.add_space(2.0);

            // ── Área principal: escala fija izquierda + scroll de pistas ──
            let content_h = ui.available_height().max(120.0);
            ui.horizontal_top(|ui| {
                // Columna de escala dB fija (no scroll) — 4x más ancha para legibilidad.
                let scale_w = if self.mixer_layout.is_compact() {
                    104.0
                } else {
                    136.0
                };
                self.paint_db_scale_column(ui, shared, scale_w, content_h, hover_bus);

                let tracks_w = (ui.available_width() - 4.0).max(120.0);
                ui.allocate_ui_with_layout(
                    vec2(tracks_w, content_h),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        egui::ScrollArea::horizontal()
                            .id_source("mixer_scroll")
                            .show(ui, |ui| {
                                ui.horizontal_top(|ui| {
                                    ui.spacing_mut().item_spacing.x = spec.gap as f32;
                                    for t in 0..n {
                                        self.strip(
                                            ui,
                                            shared,
                                            Some(t),
                                            audio_on,
                                            &mut cmds,
                                            &mut hover_track,
                                            &mut hover_bus,
                                        );
                                    }
                                    self.strip(
                                        ui,
                                        shared,
                                        None,
                                        audio_on,
                                        &mut cmds,
                                        &mut hover_track,
                                        &mut hover_bus,
                                    );
                                    self.groove_master_strip(ui, shared, &mut cmds, &mut hover_bus);
                                    self.fx_return_strip(ui, shared, &mut cmds);
                                });
                            });
                    },
                );
            });
        });

        if let Some(t) = hover_track {
            let cur = {
                shared
                    .state
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .selected_track
            };
            if cur != t {
                shared.edit(|st| {
                    st.selected_track = t;
                });
            }
            self.inspector_focus = InspectorFocus::Track;
            self.inspector_bus = None;
        }
        // hover_bus: no cambia inspector (solo clic).
        for c in cmds {
            shared.apply_control(c);
        }
        if add_track {
            let ok = add_track_at_end(shared);
            self.msg = if ok {
                "Pista añadida".into()
            } else {
                format!("Máximo {} pistas", lanzadera_core::MAX_TRACKS)
            };
        }
        let _ = remove_track;
    }
}

impl SessionView {
    pub(super) fn paint_db_scale_column(&self, ui: &mut egui::Ui, shared: &SessionShared, width: f32, total_h: f32, hover_bus: Option<BusFocus>) {
        let (rect, _resp) = ui.allocate_exact_size(vec2(width, total_h), Sense::hover());
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 0.0, Color32::TRANSPARENT);

        // Alinear con el área del fader de los strips.
        // El fader en strip() mide 120 px y empieza tras cabecera.
        // Estimamos offset superior según layout (aprox. alineado al fader real).
        let header_h: f32 = if self.mixer_layout.is_compact() {
            118.0
        } else if self.mixer_show_io {
            162.0
        } else {
            138.0
        };
        let fader_h: f32 = 120.0;
        let top = rect.top() + header_h;
        let bottom = (top + fader_h).min(rect.bottom() - 2.0);
        if bottom <= top + 20.0 {
            return;
        }
        let h = bottom - top;

        // Fondo suave para la columna de escala.
        p.rect_filled(
            egui::Rect::from_min_max(
                pos2(rect.left() + 2.0, top - 4.0),
                pos2(rect.right() - 2.0, bottom + 4.0),
            ),
            4.0,
            theme().panel_raised.gamma_multiply(0.55),
        );
        // Título
        p.text(
            pos2(rect.center().x, top - 12.0),
            Align2::CENTER_CENTER,
            "dB",
            egui::FontId::proportional(if self.mixer_layout.is_compact() {
                9.0
            } else {
                10.0
            }),
            theme().text_dim,
        );

        let law = self.meter_scale;
        // Medidor global: sigue hover/foco (master, groove o pista seleccionada).
        let focus_bus = hover_bus.or(self.inspector_bus);
        let (track_name, peak) = if let Some(bus) = focus_bus {
            match bus {
                BusFocus::Master => ("MASTER".to_string(), shared.rt.peak(lanzadera_core::MAX_TRACKS)),
                BusFocus::Groove => ("GROOVE".to_string(), shared.rt.groove_peak()),
            }
        } else {
            let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
            let sel = st.selected_track.min(st.tracks.len().saturating_sub(1));
            let name = st.tracks.get(sel).map(|t| t.name.clone()).unwrap_or_else(|| format!("T{}", sel + 1));
            let pk = shared.rt.peak(sel);
            (name, pk)
        };
        let tick_x0 = rect.right() - 18.0;
        let tick_x1 = rect.right() - 6.0;
        let meter_rect = egui::Rect::from_min_max(
            pos2(rect.left() + 4.0, top),
            pos2(tick_x0 - 4.0, bottom),
        );
        p.rect_filled(meter_rect, 2.0, theme().panel_raised.gamma_multiply(0.7));
        let peak_db = if peak <= 0.0001 { -80.0 } else { 20.0 * peak.log10() };
        let peak_n = lanzadera_core::db_to_norm(peak_db, law).clamp(0.0, 1.0);
        if peak_n > 0.0005 {
            let fill = egui::Rect::from_min_max(
                pos2(meter_rect.left() + 1.0, bottom - peak_n * h),
                pos2(meter_rect.right() - 1.0, bottom),
            );
            let col = if peak >= 0.98 { theme().meter_high } else if peak_n > 0.75 { theme().meter_mid } else { theme().meter_low };
            p.rect_filled(fill, 1.0, col);
        }
        let tname: String = track_name.chars().take(8).collect();
        p.text(pos2(meter_rect.center().x, top - 24.0), Align2::CENTER_CENTER, tname, egui::FontId::proportional(8.0), theme().text_secondary);

        let marks = lanzadera_core::scale_marks_for_law(h, 11.0, self.meter_scale);
        for db in marks {
            let norm = lanzadera_core::db_to_norm(db as f32, law);
            let y = bottom - norm * h;
            let col = if db == 0 { theme().text_bright } else { theme().text_dim };
            p.line_segment([pos2(tick_x0, y), pos2(tick_x1, y)], Stroke::new(1.0, col));
            // guía sutil sobre el medidor
            p.line_segment(
                [pos2(meter_rect.left() + 2.0, y), pos2(meter_rect.right() - 2.0, y)],
                Stroke::new(0.6, col.gamma_multiply(0.18)),
            );
            let label = lanzadera_core::format_db_mark(db);
            let font = egui::FontId::proportional(if self.mixer_layout.is_compact() {
                9.0
            } else {
                10.0
            });
            p.text(
                pos2(tick_x0 - 6.0, y),
                Align2::RIGHT_CENTER,
                label,
                font,
                col,
            );
        }
        // línea 0 dB destacada
        let y0 = bottom - lanzadera_core::db_to_norm(0.0, law) * h;
        p.line_segment(
            [pos2(rect.left() + 6.0, y0), pos2(rect.right() - 4.0, y0)],
            Stroke::new(1.0, theme().text_bright.gamma_multiply(0.35)),
        );
        // borde sutil a la derecha
        p.line_segment(
            [
                pos2(rect.right() - 1.0, top - 4.0),
                pos2(rect.right() - 1.0, bottom + 4.0),
            ],
            Stroke::new(1.0, theme().strip_border.gamma_multiply(0.7)),
        );
    }
}
