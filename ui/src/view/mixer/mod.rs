use super::*;

impl SessionView {
    pub(crate) fn mixer(&mut self, ui: &mut egui::Ui, shared: &SessionShared, audio_on: bool) {
        let n = { shared.state.lock().unwrap().tracks.len() };
        let mut cmds = Vec::new();
        let mut add_track = false;
        let mut remove_track = false;
        let mut hover_track: Option<usize> = None;
        let mut hover_bus: Option<BusFocus> = None;

        ui.horizontal_top(|ui| {
            let col_w = 34.0;
            let content_w = (ui.available_width() - col_w - 6.0).max(160.0);
            let content_h = ui.available_height();
            ui.allocate_ui_with_layout(
                vec2(content_w, content_h),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new("MIXER")
                                .size(11.0)
                                .strong()
                                .color(T.accent_gold),
                        );
                        ui.separator();
                        ui.label(
                            egui::RichText::new(format!(
                                "{} pistas · vista {}",
                                n,
                                if self.mixer_wide { "ancha" } else { "estrecha" }
                            ))
                            .size(10.0)
                            .color(T.text_dim),
                        );
                    });
                    ui.add_space(4.0);

                    egui::ScrollArea::horizontal()
                        .id_source("mixer_scroll")
                        .show(ui, |ui| {
                            ui.horizontal_top(|ui| {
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

            ui.add_space(4.0);
            // Columna de iconos del borde derecho: CH/IN/MONO, vista y pistas.
            ui.vertical(|ui| {
                ui.set_width(30.0);
                let btn = |ui: &mut egui::Ui, label: &str, tip: &str, active: bool| {
                    let r = ui
                        .add_sized(
                            vec2(26.0, 24.0),
                            egui::Button::new(egui::RichText::new(label).size(11.0)).fill(
                                if active {
                                    T.accent.gamma_multiply(0.55)
                                } else {
                                    T.panel_raised
                                },
                            ),
                        )
                        .on_hover_text(tip);
                    if r.hovered() {
                        ui.ctx().data_mut(|d| {
                            d.insert_temp(egui::Id::new("hover_hint"), tip.to_string())
                        });
                    }
                    r.clicked()
                };
                if btn(
                    ui,
                    "CH",
                    "Mostrar u ocultar los controles CH · IN · MONO",
                    self.mixer_show_io,
                ) {
                    self.mixer_show_io = !self.mixer_show_io;
                    lanzadera_core::config::update(|c| c.mixer_show_io = self.mixer_show_io);
                }
                ui.add_space(4.0);
                let view_lbl = if self.mixer_wide { "⇔" } else { "⇥" };
                if btn(
                    ui,
                    view_lbl,
                    if self.mixer_wide {
                        "Vista ancha con medidor en dB · pulsa para vista estrecha"
                    } else {
                        "Vista estrecha · pulsa para vista ancha con medidor en dB"
                    },
                    self.mixer_wide,
                ) {
                    self.mixer_wide = !self.mixer_wide;
                    lanzadera_core::config::update(|c| c.mixer_wide = self.mixer_wide);
                }
                ui.separator();
                if btn(ui, "+", "Añadir pista de audio/instrumento", false) {
                    add_track = true;
                }
                ui.add_space(2.0);
                if btn(ui, "−", "Eliminar la pista seleccionada", false) {
                    remove_track = true;
                }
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
        if let Some(bus) = hover_bus {
            self.inspector_bus = Some(bus);
            self.inspector_focus = InspectorFocus::None;
        }
        for c in cmds {
            shared.apply_control(c);
        }
        if add_track {
            let ok = add_track_at_end(shared);
            self.msg = if ok {
                "Pista añadida".into()
            } else {
                format!("Máximo {} pistas", MAX_TRACKS)
            };
        }
        if remove_track {
            let sel = { shared.state.lock().unwrap().selected_track };
            if !remove_track_at(shared, sel) {
                self.msg = "No se puede eliminar: queda una sola pista".into();
            }
        }
    }
}
