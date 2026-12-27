use super::super::*;

impl SessionView {
    pub(in crate::view) fn inspector_bus_body(
        &mut self,
        ui: &mut egui::Ui,
        shared: &SessionShared,
        bus: BusFocus,
    ) {
        let groove = matches!(bus, BusFocus::Groove);
        let (title, ruta) = if groove {
            ("GROOVE", "Master solo de la batería del Groove Machine")
        } else {
            ("MASTER", "Mezcla completa de pistas, Groove y retorno FX")
        };
        let (mut vol, level, eff) = {
            let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
            if groove {
                (
                    st.groove_master,
                    shared.rt.groove_peak(),
                    Some(shared.rt.mod_groove_master()),
                )
            } else {
                (st.master_volume, shared.rt.peak(MAX_TRACKS), None)
            }
        };

        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(title)
                    .size(14.0)
                    .strong()
                    .color(theme().accent_gold),
            );
            ui.label(egui::RichText::new("· bus").size(10.0).color(theme().text_dim));
        });
        ui.label(egui::RichText::new(ruta).size(9.0).color(theme().text_dim));
        ui.separator();

        let peak_idx = if groove {
            lanzadera_core::MAX_TRACKS + 1
        } else {
            lanzadera_core::MAX_TRACKS
        };
        let (shown, hold, clip) = self.inspector_meter_state(ui.ctx(), peak_idx, level);
        let meter_scale = self.meter_scale;
        let level_db = Self::inspector_db_text(shown);
        let hold_db = Self::inspector_db_text(hold);
        let mut clear_clip = false;
        ui.horizontal(|ui| {
            if widgets::fader_inspector(
                ui,
                &mut vol,
                140.0,
                shown,
                eff,
                meter_scale,
                hold,
                clip,
            ) {
                shared.apply_control(if groove {
                    ControlCmd::SetGrooveMasterVol { value: vol }
                } else {
                    ControlCmd::SetMasterVol { value: vol }
                });
            }
            ui.vertical(|ui| {
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new(format!("Nivel {}", level_db))
                        .monospace()
                        .size(9.0)
                        .color(theme().text_bright),
                );
                ui.label(
                    egui::RichText::new(format!("Pico {}", hold_db))
                        .monospace()
                        .size(9.0)
                        .color(theme().accent_gold),
                );
                let db = if vol <= 0.0001 {
                    "-inf".to_string()
                } else {
                    format!("Fader {:.1} dB", 20.0 * vol.log10())
                };
                ui.label(egui::RichText::new(db).size(9.0).color(theme().text_dim));
                if clip
                    && ui
                        .small_button("CLIP")
                        .on_hover_text("Pico recortado: pulsa para limpiar el indicador")
                        .clicked()
                {
                    clear_clip = true;
                }
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new(if groove { "Bus Groove" } else { "Solo inserciones FX" })
                        .size(9.0)
                        .color(theme().accent),
                );
            });
        });
        if clear_clip {
            self.inspector_clear_clip(peak_idx);
        }

        ui.separator();
        if groove {
            self.inspector_groove_bus_eq(ui, shared);
            ui.separator();
        }
        if !groove {
            ui.label(egui::RichText::new("Espectro (Master)").size(10.0).color(theme().text_dim));
            self.master_spectrum.draw(ui, shared, 110.0, "master");
            ui.separator();
        }
        let chain: Vec<lanzadera_core::track::PluginSlot> = {
            let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
            if groove {
                st.groove_fx_chain.clone()
            } else {
                st.master_fx_chain.clone()
            }
        };
        egui::Frame::none()
            .fill(theme().panel_raised)
            .rounding(egui::Rounding::same(6.0))
            .stroke(egui::Stroke::new(1.0, theme().strip_border))
            .inner_margin(8.0)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("FX · bus")
                            .size(11.0)
                            .strong()
                            .color(theme().text_bright),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if !chain.is_empty()
                            && ui
                                .small_button("🗑")
                                .on_hover_text("Vaciar la cadena")
                                .clicked()
                        {
                            shared.set_bus_fx(groove, None, None);
                        }
                        if ui
                            .button("+ FX")
                            .on_hover_text("Añadir efecto a la cadena del bus")
                            .clicked()
                        {
                            self.windows.browser_visible = true;
                            self.browser_tab = BrowserTab::Fx;
                            self.browser_target = if groove {
                                BrowserTarget::GrooveFx
                            } else {
                                BrowserTarget::MasterFx
                            };
                            self.browser_mode = if lanzadera_engine::CLAP_ENABLED {
                                BrowserMode::Clap
                            } else {
                                BrowserMode::Vst3
                            };
                            self.browser_show_all = false;
                            self.browser_list = None;
                        }
                    });
                });
                ui.add_space(4.0);
                if chain.is_empty() {
                    egui::Frame::none()
                        .fill(theme().bg.gamma_multiply(0.85))
                        .rounding(egui::Rounding::same(4.0))
                        .stroke(egui::Stroke::new(1.0, theme().strip_border.gamma_multiply(0.7)))
                        .inner_margin(egui::vec2(8.0, 6.0))
                        .show(ui, |ui| {
                            ui.label(
                                egui::RichText::new(
                                    "Sin FX — añade un EQ o un analizador de espectro",
                                )
                                .size(10.0)
                                .color(theme().text_dim),
                            );
                        });
                }
                let bus_id = if groove {
                    lanzadera_engine::clap_gui::GROOVE_BUS
                } else {
                    lanzadera_engine::clap_gui::MASTER_BUS
                };
                for (i, slot) in chain.iter().enumerate() {
                    let stem = std::path::Path::new(&slot.path)
                        .file_stem()
                        .and_then(|x| x.to_str())
                        .unwrap_or(&slot.path)
                        .to_string();
                    let slot_fill = if slot.bypass {
                        theme().bg
                    } else {
                        Color32::from_rgb(
                            theme().panel.r().saturating_add(12),
                            theme().panel.g().saturating_add(12),
                            theme().panel.b().saturating_add(14),
                        )
                    };
                    let slot_stroke = if slot.bypass {
                        theme().strip_border.gamma_multiply(0.7)
                    } else {
                        theme().accent.gamma_multiply(0.35)
                    };
                    egui::Frame::none()
                        .fill(slot_fill)
                        .rounding(egui::Rounding::same(4.0))
                        .stroke(egui::Stroke::new(1.0, slot_stroke))
                        .inner_margin(egui::vec2(6.0, 4.0))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let gui_id = lanzadera_engine::clap_gui::fx_gui_id(bus_id, i);
                                let (has_gui, gui_open) = lanzadera_engine::clap_gui::state(gui_id);
                                if ui
                                    .add_enabled(
                                        has_gui,
                                        egui::Button::new(if gui_open {
                                            "🖥 Cerrar"
                                        } else {
                                            "🖥"
                                        })
                                        .min_size(vec2(26.0, 18.0)),
                                    )
                                    .on_hover_text(if has_gui {
                                        "Abrir o cerrar la interfaz de este plugin"
                                    } else {
                                        "Sin interfaz: al pulsar verás aviso"
                                    })
                                    .clicked()
                                {
                                    lanzadera_engine::clap_gui::request_toggle(gui_id);
                                }
                                let mut by = slot.bypass;
                                if ui
                                    .checkbox(&mut by, "")
                                    .on_hover_text("Bypass (se aplica al reiniciar el audio)")
                                    .changed()
                                {
                                    shared.edit(|st| {
                                        let chain = if groove {
                                            &mut st.groove_fx_chain
                                        } else {
                                            &mut st.master_fx_chain
                                        };
                                        if let Some(sl) = chain.get_mut(i) {
                                            sl.bypass = by;
                                        }
                                    });
                                    shared
                                        .audio_restart
                                        .store(true, std::sync::atomic::Ordering::Relaxed);
                                }
                                let name_col = if slot.bypass {
                                    theme().text_dim
                                } else {
                                    theme().text_bright
                                };
                                ui.label(
                                    egui::RichText::new(trunc(&stem, 18))
                                        .size(10.0)
                                        .color(name_col),
                                )
                                .on_hover_text(&slot.path);
                                if slot.state.is_some() {
                                    ui.label(
                                        egui::RichText::new("●").size(9.0).color(theme().accent_green),
                                    )
                                    .on_hover_text("Con parámetros guardados");
                                }
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if crate::icons::small_icon_button(
                                            ui,
                                            crate::icons::Icon::Close,
                                            "Quitar de la cadena",
                                        )
                                        .clicked()
                                        {
                                            shared.remove_bus_fx(groove, i);
                                        }
                                    },
                                );
                            });
                        });
                    ui.add_space(2.0);
                }
            });
    }

    /// Mute, Solo y EQ con analizador del bus Groove.
    fn inspector_groove_bus_eq(&mut self, ui: &mut egui::Ui, shared: &SessionShared) {
        let (mut mute, mut solo, mut eq) = {
            let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
            (st.groove_mute, st.groove_solo, st.groove_eq)
        };
        let mut changed = false;
        ui.horizontal(|ui| {
            for (label, on, col) in [
                ("Mute", &mut mute, theme().state_trigger),
                ("Solo", &mut solo, theme().state_stop),
            ] {
                if crate::bitwig::button(ui, label, *on, col, vec2(56.0, 24.0), true).clicked() {
                    *on = !*on;
                    changed = true;
                }
            }
        });
        ui.separator();
        ui.label(egui::RichText::new("EQ · Groove").size(12.0));
        let mut p = eq_view::EqParams {
            lo: eq.low,
            mid: eq.mid,
            hi: eq.high,
            mid_f: eq.mid_f,
            mid_q: eq.mid_q,
        };
        shared.rt.set_eq_tap(lanzadera_engine::clap_gui::GROOVE_BUS);
        changed |= eq_view::curve_analyzer(ui, &mut p, &shared.rt);
        ui.horizontal_wrapped(|ui| {
            changed |= widgets::knob(ui, &mut p.lo, -15.0, 15.0, 0.0, "Low");
            ui.vertical(|ui| {
                changed |= widgets::knob(ui, &mut p.mid, -15.0, 15.0, 0.0, "Mid");
                changed |= eq_view::q_knob(ui, &mut p.mid_q);
            });
            changed |= widgets::knob(ui, &mut p.hi, -15.0, 15.0, 0.0, "High");
        });
        ui.horizontal(|ui| {
            changed |= ui.checkbox(&mut eq.hpf_on, "HPF").changed();
            changed |= ui
                .add(
                    egui::DragValue::new(&mut eq.hpf_hz)
                        .clamp_range(20.0..=2000.0)
                        .suffix(" Hz"),
                )
                .changed();
        });
        ui.horizontal(|ui| {
            changed |= ui.checkbox(&mut eq.lpf_on, "LPF").changed();
            changed |= ui
                .add(
                    egui::DragValue::new(&mut eq.lpf_hz)
                        .clamp_range(200.0..=20000.0)
                        .suffix(" Hz"),
                )
                .changed();
        });
        if changed {
            eq.low = p.lo;
            eq.mid = p.mid;
            eq.high = p.hi;
            eq.mid_f = p.mid_f;
            eq.mid_q = p.mid_q;
            shared.edit(|st| {
                st.groove_mute = mute;
                st.groove_solo = solo;
                st.groove_eq = eq;
            });
        }
    }
}
