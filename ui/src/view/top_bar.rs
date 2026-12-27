use super::*;

impl SessionView {
    pub(super) fn save_toolbar_layout(&self) {
        let order = self.toolbar_layout.order_to_string();
        let icon = self.toolbar_layout.icon_size.id().to_string();
        let visible = self.toolbar_layout.visible;
        lanzadera_core::config::update(|c| {
            c.toolbar_order = order;
            c.toolbar_icon_size = icon;
            c.toolbar_visible = visible;
        });
    }

    fn toolbar_hint_resting(&self, shared: &SessionShared, audio_on: bool) -> String {
        let mut parts: Vec<String> = Vec::new();
        let name = format!(
            "{}{}",
            self.project_name(),
            if self.dirty { " *" } else { "" }
        );
        parts.push(name);
        if !self.msg.is_empty() {
            parts.push(self.msg.clone());
        } else {
            let status = match &*shared.status.lock().unwrap_or_else(|e| e.into_inner()) {
                LoadStatus::Idle => String::new(),
                LoadStatus::Loading { .. } => "Cargando…".into(),
                LoadStatus::Ready => String::new(),
                LoadStatus::Error(e) => format!("⚠ {}", e),
            };
            if !status.is_empty() {
                parts.push(status);
            } else {
                parts.push(if audio_on {
                    "AUDIO listo".into()
                } else {
                    "Sin audio".into()
                });
            }
        }
        parts.join("  ·  ")
    }

    pub(super) fn top_bar(&mut self, ctx: &egui::Context, shared: &SessionShared, audio_on: bool) {
        self.footer_audio_on = audio_on;
        let mut cmds: Vec<ControlCmd> = Vec::new();
        let mut new_q: Option<Quantize> = None;
        let mut do_undo = false;
        let mut do_redo = false;
        let mut do_cut = false;
        let mut do_copy = false;
        let mut do_paste = false;
        let mut do_dup = false;
        let mut do_del = false;
        let mut layout_changed = false;
        // ¿Hay clip en la ranura seleccionada? Habilita cortar/copiar/duplicar/borrar.
        let has_clip = {
            let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
            let (t, s) = st
                .selected_clip
                .unwrap_or((st.selected_track, st.selected_scene));
            st.tracks
                .get(t)
                .and_then(|tr| tr.clips.get(s))
                .map(|c| c.is_some())
                .unwrap_or(false)
        };
        let can_paste = self.clip_clipboard.is_some();
        let row_h = self.toolbar_layout.icon_size.row_height() as f32;
        let _ = row_h;

        egui::TopBottomPanel::top("top_bar")
            .frame(
                egui::Frame::none()
                    .fill(theme().transport_bg)
                    .inner_margin(egui::Margin::symmetric(8.0, 2.0))
                    .stroke(egui::Stroke::new(1.0, theme().strip_border)),
            )
            .show(ctx, |ui| {
                let sp = self.density.spacing();
                ui.spacing_mut().item_spacing = egui::vec2(sp.sm, sp.xs * 0.5);

                // ── Fila 1: pestañas de proyecto + menú + barra de ayuda (hint) ──
                ui.horizontal(|ui| {
                    // Pestañas de proyecto (estilo Bitwig): solo la activa puede tener motor.
                    let tabs = self.project_tabs.clone();
                    for (i, tab) in tabs.iter().enumerate() {
                        let active = i == self.active_project_tab;
                        let name = if tab.dirty { format!("{} *", tab.name) } else { tab.name.clone() };
                        let label = if active && tab.engine_on {
                            format!("{}  ●", name)
                        } else {
                            name
                        };
                        let fill = if active { theme().panel_raised } else { theme().transport_bg };
                        let text = egui::RichText::new(label).size(11.0).color(if active { theme().text_bright } else { theme().text_dim });
                        let btn = ui.add(egui::Button::new(text).fill(fill).min_size(vec2(0.0, 20.0)));
                        if btn.clicked() {
                            self.pending_tab_action = Some(crate::view::TabAction::Select(i));
                        }
                        if btn.middle_clicked() && tabs.len() > 1 {
                            self.pending_tab_action = Some(crate::view::TabAction::Close(i));
                        }
                        btn.context_menu(|ui| {
                            if ui.button("Cerrar proyecto").clicked() {
                                self.pending_tab_action = Some(crate::view::TabAction::Close(i));
                                ui.close_menu();
                            }
                        });
                    }
                    if ui.small_button("+").on_hover_text("Nuevo proyecto (pestaña)").clicked() {
                        self.pending_tab_action = Some(crate::view::TabAction::New);
                    }
                    ui.separator();

                    // Menú (izquierda, fijo)
                    self.menu_bar(ui, ctx, shared);

                    ui.separator();

                });

                // ── Fila 2: paneles agrupados ──
                if !self.toolbar_layout.visible {
                    // barra oculta (solo menú+hints)
                } else {
                    ui.add_space(1.0);
                    let total_w = ui.available_width();
                    let gap = 8.0_f32;
                    let min_hint: i32 = 120;
                    // Estimación de anchos por grupo (px). Conservador.
                    let est_widths = lanzadera_core::widths_for_groups(|g| match g {
                        lanzadera_core::ToolbarGroup::Transport => 620,
                        lanzadera_core::ToolbarGroup::Master => 140,
                        lanzadera_core::ToolbarGroup::Record => 222,
                        lanzadera_core::ToolbarGroup::Snap => 70,
                        lanzadera_core::ToolbarGroup::Windows => 0,
                        lanzadera_core::ToolbarGroup::File => 210,
                        lanzadera_core::ToolbarGroup::Meters => 220,
                        lanzadera_core::ToolbarGroup::Output => 220,
                    });
                    let vis = lanzadera_core::fit(
                        &self.toolbar_layout,
                        &est_widths,
                        gap as i32,
                        total_w as i32,
                        min_hint,
                    );
                    // calcular spare para extra gap
                    let mut used: i32 = 0;
                    let mut gaps_count: i32 = 0;
                    for e in &self.toolbar_layout.entries {
                        let gi = lanzadera_core::toolbar_layout::group_index(e.group);
                        if vis[gi] {
                            used += est_widths[gi] + gap as i32;
                            gaps_count += 1;
                        }
                    }
                    let spare = (total_w as i32 - used - min_hint).max(0);
                    let extra = lanzadera_core::extra_gap(spare, gaps_count.max(1), 28);
                    let panel_gap = gap + extra as f32;

                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(panel_gap, sp.xs * 0.5);
                        let entries: Vec<_> = self.toolbar_layout.entries.clone();
                        // render left-aligned then right-aligned in order (keep simple: stable order with spacing)
                        // We'll render in order but push right-aligned groups to right using right_to_left layout at end.
                        // Simpler: render in order; right-aligned groups are naturally last in default order.
                        for e in entries {
                            let gi = lanzadera_core::toolbar_layout::group_index(e.group);
                            if !vis[gi] || e.group == lanzadera_core::ToolbarGroup::Windows {
                                continue;
                            }
                            match e.group {
                                lanzadera_core::ToolbarGroup::Transport => {
                                    self.toolbar_group_transport(
                                        ui, ctx, shared, audio_on, &mut cmds, &mut new_q,
                                    );
                                }
                                lanzadera_core::ToolbarGroup::Master => {
                                    self.toolbar_group_master(ui, shared, &mut cmds);
                                }
                                lanzadera_core::ToolbarGroup::Record => {
                                    self.toolbar_group_record(ui, shared, &mut cmds);
                                }
                                lanzadera_core::ToolbarGroup::Snap => {
                                    self.toolbar_group_snap(ui, shared, &mut new_q);
                                }
                                lanzadera_core::ToolbarGroup::Windows => {}
                                lanzadera_core::ToolbarGroup::File => {
                                    self.toolbar_group_file(
                                        ui,
                                        has_clip,
                                        can_paste,
                                        &mut do_undo,
                                        &mut do_redo,
                                        &mut do_cut,
                                        &mut do_copy,
                                        &mut do_paste,
                                        &mut do_dup,
                                        &mut do_del,
                                    );
                                }
                                lanzadera_core::ToolbarGroup::Meters => {
                                    self.toolbar_group_meters(ui, shared, audio_on);
                                }
                                lanzadera_core::ToolbarGroup::Output => {
                                    self.toolbar_group_output(ui, shared);
                                }
                            }
                            ui.separator();
                        }
                    });
                }
            });
        for c in cmds {
            shared.apply_control(c);
        }
        if let Some(q) = new_q {
            shared.edit(|st| st.quantize = q);
        }
        if do_undo {
            self.undo(shared);
        }
        if do_redo {
            self.redo(shared);
        }
        if do_copy {
            self.copy_selected_clip(shared);
        }
        if do_cut {
            self.cut_selected_clip(shared);
        }
        if do_paste {
            self.paste_clip(shared);
        }
        if do_dup {
            self.duplicate_selected_clip(shared);
        }
        if do_del {
            self.delete_selected_clip(shared);
        }
        if layout_changed {
            self.save_toolbar_layout();
        }
    }

    /// Pie estilo Bitwig: vistas a la izquierda, ayuda al centro y paneles a la derecha.
    pub(super) fn footer_bar(&mut self, ctx: &egui::Context, shared: &SessionShared) {
        let audio_on = self.footer_audio_on;
        let mut layout_changed = false;
        let frame = egui::Frame::none()
            .fill(theme().transport_bg)
            .inner_margin(egui::Margin::symmetric(8.0, 3.0))
            .stroke(egui::Stroke::new(1.0, theme().border));
        egui::TopBottomPanel::bottom("footer_bar")
            .frame(frame)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    let arranger = self.app_mode == crate::arranger::AppMode::Arranger;
                    for (label, mode, on) in [
                        ("ARRANGER", crate::arranger::AppMode::Arranger, arranger),
                        ("LAUNCHER", crate::arranger::AppMode::Launcher, !arranger),
                    ] {
                        let color = if on { theme().accent } else { theme().text_secondary };
                        let text = egui::RichText::new(label)
                            .font(crate::theme::semibold_font(12.5))
                            .color(color);
                        let resp = ui.add(egui::Button::new(text).frame(false));
                        if resp.clicked() {
                            self.app_mode = mode;
                        }
                        if resp.hovered() {
                            self.hover_hint = HoverHint::simple("Cambiar vista Launcher/Arranger (MK3: STAR)");
                        }
                        ui.add_space(8.0);
                    }
                    ui.separator();
                    // Paneles en el centro exacto de la barra; la ayuda queda a su izquierda.
                    const TOGGLES_W: f32 = 6.0 * 30.0 + 5.0 * 4.0;
                    let row = ui.max_rect();
                    let left = ui.cursor().left();
                    let toggles = egui::Rect::from_center_size(
                        egui::pos2(ctx.screen_rect().center().x, row.center().y),
                        egui::vec2(TOGGLES_W, 26.0),
                    );
                    let mut tools = ui.child_ui(
                        toggles,
                        egui::Layout::left_to_right(egui::Align::Center),
                        None,
                    );
                    tools.spacing_mut().item_spacing.x = 4.0;
                    self.toolbar_group_windows(&mut tools, shared);
                    let hint_area = egui::Rect::from_min_max(
                        egui::pos2(left, row.top()),
                        egui::pos2((toggles.left() - 12.0).max(left), row.bottom()),
                    );
                    let mut help = ui.child_ui(
                        hint_area,
                        egui::Layout::left_to_right(egui::Align::Center),
                        None,
                    );
                    help.set_clip_rect(hint_area.intersect(ui.clip_rect()));
                    {
                        let ui = &mut help;
                    // Hint / estado (ocupa el resto)
                    let ctx_hint = ctx
                        .data(|d| d.get_temp::<HoverHint>(egui::Id::new("hover_hint")))
                        .or_else(|| ctx.data(|d| d.get_temp::<HoverHint>(egui::Id::new("hover_hint_last"))))
                        .unwrap_or_default();
                    let hint = if !self.hover_hint.is_empty() {
                        self.hover_hint.clone()
                    } else if !ctx_hint.is_empty() {
                        ctx_hint.clone()
                    } else {
                        HoverHint::default()
                    };
                    let active = !hint.is_empty();
                    let resting = self.toolbar_hint_resting(shared, audio_on);
                    // Ancho fijo para el área de ayuda: evita que la barra "salte" al pasar
                    // el mouse por el panel superior, ya que ui.available_width() puede
                    // variar según la posición del puntero y el contexto de layout.
                    let fix_hint_w: f32 = (ui.available_width() - 150.0).max(40.0);
                    // Fila de hint con altura EXACTA (18px): antes se usaba un layout
                    // horizontal cuya altura se calculaba por contenido, por lo que el
                    // panel superior (altura auto-contenido) "saltaba" al cambiar el hint
                    // al pasar el ratón sobre un parámetro.
                    let (hint_rect, _hint_row_resp) = ui.allocate_exact_size(
                        egui::vec2(fix_hint_w, 18.0),
                        egui::Sense::hover(),
                    );
                    let mut hint_ui = ui.child_ui(
                        hint_rect,
                        egui::Layout::left_to_right(egui::Align::Center),
                        None,
                    );
                    let hint_resp = if active {
                        let txt = if hint.text.is_empty() {
                            " ".to_string()
                        } else {
                            hint.text.clone()
                        };
                        let resp = hint_ui.add(
                            egui::Label::new(egui::RichText::new(txt).size(11.5).color(
                                if hint.active {
                                    theme().accent_hot
                                } else {
                                    theme().accent_gold
                                },
                            ))
                            .truncate()
                            .sense(egui::Sense::click()),
                        );
                        // Slot de valor fijo: evita que la barra "salte" al aparecer/desaparecer.
                        let vtxt = hint
                            .value
                            .as_deref()
                            .filter(|v| !v.trim().is_empty())
                            .unwrap_or("");
                        hint_ui.add_space(6.0);
                        hint_ui.add_sized(
                            [140.0, 16.0],
                            egui::Label::new(
                                egui::RichText::new(vtxt)
                                    .size(11.5)
                                    .strong()
                                    .color(theme().accent_gold),
                            )
                            .truncate(),
                        );
                        resp
                    } else {
                        hint_ui.add(
                            egui::Label::new(
                                egui::RichText::new(&resting)
                                    .size(11.5)
                                    .color(theme().text_dim),
                            )
                            .truncate()
                            .sense(egui::Sense::click()),
                        )
                    };
                    // Clic derecho: personalizar barra / copiar hint.
                    hint_resp.context_menu(|ui| {
                        ui.label(egui::RichText::new("Barra superior").strong());
                        if ui.button("Copiar estado").clicked() {
                            ui.output_mut(|o| o.copied_text = resting.clone());
                            ui.close_menu();
                        }
                        if active {
                            if let Some(v) = &hint.value {
                                if !v.trim().is_empty() && ui.button("Copiar valor").clicked() {
                                    ui.output_mut(|o| o.copied_text = v.clone());
                                    ui.close_menu();
                                }
                            }
                            if ui.button("Copiar ayuda").clicked() {
                                let mut s = hint.text.clone();
                                if let Some(v) = &hint.value {
                                    if !v.is_empty() {
                                        if !s.is_empty() {
                                            s.push(' ');
                                        }
                                        s.push_str(v);
                                    }
                                }
                                ui.output_mut(|o| o.copied_text = s);
                                ui.close_menu();
                            }
                        }
                        ui.separator();
                        if ui
                            .checkbox(&mut self.toolbar_layout.visible, "Mostrar barra de paneles")
                            .changed()
                        {
                            layout_changed = true;
                        }
                        ui.separator();
                        ui.label("Grupos visibles");
                        let groups: Vec<_> = self
                            .toolbar_layout
                            .entries
                            .iter()
                            .map(|e| (e.group, e.shown))
                            .collect();
                        for (g, shown) in groups {
                            let mut v = shown;
                            let label = g.name();
                            if ui.checkbox(&mut v, label).changed() {
                                self.toolbar_layout.set_shown(g, v);
                                layout_changed = true;
                            }
                        }
                        ui.separator();
                        ui.label("Orden");
                        let groups2: Vec<_> = self
                            .toolbar_layout
                            .entries
                            .iter()
                            .map(|e| e.group)
                            .collect();
                        for g in groups2 {
                            ui.horizontal(|ui| {
                                ui.label(g.name());
                                if ui.small_button("↑").clicked() {
                                    if self.toolbar_layout.move_by(g, -1) {
                                        layout_changed = true;
                                    }
                                }
                                if ui.small_button("↓").clicked() {
                                    if self.toolbar_layout.move_by(g, 1) {
                                        layout_changed = true;
                                    }
                                }
                            });
                        }
                        ui.separator();
                        ui.label("Tamaño iconos");
                        for (id, label) in [
                            ("small", "Pequeño"),
                            ("medium", "Medio"),
                            ("large", "Grande"),
                        ] {
                            let sel = self.toolbar_layout.icon_size.id() == id;
                            if ui.selectable_label(sel, label).clicked() {
                                self.toolbar_layout.icon_size =
                                    lanzadera_core::ToolbarIconSize::from_id(id);
                                layout_changed = true;
                            }
                        }
                        ui.separator();
                        if ui.button("Restablecer barra").clicked() {
                            self.toolbar_layout = lanzadera_core::ToolbarLayout::make_default();
                            layout_changed = true;
                            ui.close_menu();
                        }
                    });
                    hint_resp.on_hover_text(
                        "Clic derecho: personalizar barra, mostrar/ocultar grupos, copiar",
                    );
                    }
                    ui.allocate_rect(toggles, egui::Sense::hover());
                });
            });
        self.hover_hint.clear();
        ctx.data_mut(|d| d.remove::<HoverHint>(egui::Id::new("hover_hint")));
        if layout_changed {
            self.save_toolbar_layout();
        }
    }

    fn toolbar_group_transport(
        &mut self,
        ui: &mut egui::Ui,
        _ctx: &egui::Context,
        shared: &SessionShared,
        audio_on: bool,
        cmds: &mut Vec<ControlCmd>,
        _new_q: &mut Option<Quantize>,
    ) {
        if !audio_on {
            let activate = ui.add(
                egui::Button::new(egui::RichText::new("▶ Activar motor de audio").size(12.0).strong())
                    .fill(theme().accent_gold.gamma_multiply(0.35))
                    .min_size(vec2(170.0, 26.0)),
            );
            if activate.clicked() {
                lanzadera_engine::state_ctl::skip_capture_on_next_restart();
                shared
                    .audio_restart
                    .store(true, std::sync::atomic::Ordering::Relaxed);
                self.msg = "Activando motor de audio…".into();
            }
            if activate.hovered() {
                self.hover_hint = HoverHint::simple("Activar el motor de audio de este proyecto");
            }
            ui.add_space(6.0);
            self.transport_lcd(ui, shared, audio_on, cmds);
            return;
        }

        let (tempo, playing, recording, _q, rec_armed, metronome) = {
            let st = shared.state.lock().unwrap();
            let (rt, _, _) = st.record_target();
            let armed = st.tracks.get(rt).map(|tr| tr.arm).unwrap_or(false);
            (
                st.tempo,
                st.playing,
                st.recording,
                st.quantize,
                armed,
                st.metronome,
            )
        };

        let transport_btn =
            |ui: &mut egui::Ui, label: &str, active: bool, col: Color32| -> egui::Response {
                crate::bitwig::button(ui, label, active, col, vec2(34.0, 28.0), true)
            };

        ui.spacing_mut().item_spacing.x = 1.0;
        let play_resp = transport_btn(
            ui,
            if playing { "II" } else { "▶" },
            playing,
            theme().accent,
        );
        if play_resp.clicked() {
            cmds.push(if playing {
                ControlCmd::Stop
            } else {
                ControlCmd::Play
            });
        }
        if play_resp.hovered() {
            self.hover_hint = HoverHint::simple(if playing {
                "Pausar reproducción (Space)"
            } else {
                "Reproducir (Space)"
            });
        }
        let stop_resp = transport_btn(ui, "■", false, theme().text_dim);
        if stop_resp.clicked() {
            lanzadera_engine::audio_io::STOP_ALL_REQ
                .store(true, std::sync::atomic::Ordering::Relaxed);
            cmds.push(ControlCmd::StopAll);
        }
        if stop_resp.hovered() {
            self.hover_hint = HoverHint::simple("Detener todo y resetear transporte");
        }
        let rec_resp = crate::bitwig::button(
            ui,
            "●",
            recording,
            theme().clip_rec,
            vec2(34.0, 28.0),
            rec_armed || recording,
        );
        if rec_resp.clicked() {
            cmds.push(ControlCmd::Record);
        }
        if rec_resp.hovered() {
            self.hover_hint = HoverHint::simple("Grabar clip en pista armada (modo Clip Launch)");
        }

        // Overdub
        let overdub = {
            shared
                .state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .overdub
        };
        let od_resp =
            crate::bitwig::button(ui, "⟳", overdub, theme().accent, vec2(34.0, 28.0), true);
        if od_resp.clicked() {
            shared.edit(|st| st.overdub = !st.overdub);
        }
        let od_tip = if overdub {
            "Overdub ON: graba en loop fijo (sobreescribe al ciclar)"
        } else {
            "Overdub OFF: grabación libre, el largo lo decide el músico"
        };
        let od_resp = od_resp.on_hover_text(od_tip);
        if od_resp.hovered() {
            self.hover_hint = HoverHint::simple(od_tip);
        }

        ui.add_space(6.0);
        self.transport_lcd(ui, shared, audio_on, cmds);
    }

    /// Visor LCD: DSP, tempo/compás, posición/tiempo y metrónomo.
    fn transport_lcd(
        &mut self,
        ui: &mut egui::Ui,
        shared: &SessionShared,
        audio_on: bool,
        cmds: &mut Vec<ControlCmd>,
    ) {
        use crate::lcd;
        let (tempo, metronome, metro_mode_cur, metro_sub_cur) = {
            let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
            (st.tempo, st.metronome, st.metronome_mode, st.metronome_subdiv)
        };
        let ticks = shared
            .transport_ticks
            .load(std::sync::atomic::Ordering::Relaxed);
        let load = shared
            .dsp_load_permille
            .load(std::sync::atomic::Ordering::Relaxed) as f32
            / 1000.0;
        let [c_dsp, c_bpm, c_pos, c_metro] = lcd::bezel(ui);

        lcd::dsp(ui.painter(), c_dsp, load, audio_on);
        let dsp_resp = ui.interact(c_dsp, ui.id().with("lcd_dsp"), Sense::hover());
        if dsp_resp.hovered() {
            self.hover_hint = HoverHint::simple("Carga DSP y estado de entrada/salida de audio");
        }

        // Tempo: arrastrar para cambiar, clic para escribirlo.
        let mut bpm = tempo as f32;
        let top = egui::Rect::from_min_max(c_bpm.min, egui::pos2(c_bpm.max.x, c_bpm.center().y));
        let mut child = ui.child_ui(top, egui::Layout::right_to_left(egui::Align::Center), None);
        child.add_space(3.0);
        {
            let style = child.style_mut();
            style.override_font_id = Some(lcd::font(14.0));
            style.spacing.button_padding = vec2(2.0, 0.0);
            style.spacing.interact_size = vec2(46.0, 15.0);
            for w in [
                &mut style.visuals.widgets.inactive,
                &mut style.visuals.widgets.hovered,
                &mut style.visuals.widgets.active,
            ] {
                w.weak_bg_fill = Color32::TRANSPARENT;
                w.bg_stroke = Stroke::NONE;
                w.expansion = 0.0;
                w.fg_stroke.color = lcd::CYAN;
            }
            style.visuals.widgets.hovered.fg_stroke.color = Color32::WHITE;
        }
        let bpm_resp = child.add(
            egui::DragValue::new(&mut bpm)
                .clamp_range(20.0..=666.0)
                .speed(0.25)
                .fixed_decimals(2),
        );
        if bpm_resp.changed() {
            cmds.push(ControlCmd::SetTempo { bpm });
        }
        if bpm_resp.hovered() {
            self.hover_hint = HoverHint::simple("Tempo: arrastrar para cambiar · clic para escribir");
        }
        let right = c_bpm.right() - 6.0;
        ui.painter().text(
            egui::pos2(right, c_bpm.bottom() - 8.5),
            Align2::RIGHT_CENTER,
            "4/4",
            lcd::font(12.0),
            lcd::CYAN,
        );

        let right = c_pos.right() - 7.0;
        ui.painter().text(
            egui::pos2(right, c_pos.top() + 9.0),
            Align2::RIGHT_CENTER,
            lcd::position(ticks),
            lcd::font(14.0),
            lcd::CYAN,
        );
        ui.painter().text(
            egui::pos2(right, c_pos.bottom() - 8.5),
            Align2::RIGHT_CENTER,
            lcd::timecode(ticks, tempo),
            lcd::font(12.0),
            lcd::CYAN,
        );
        let pos_resp = ui.interact(c_pos, ui.id().with("lcd_pos"), Sense::hover());
        if pos_resp.hovered() {
            self.hover_hint = HoverHint::simple("Posición (compás.tiempo.semicorchea) y tiempo");
        }

        let metro_resp = ui.interact(c_metro, ui.id().with("lcd_metro"), Sense::click());
        let col = if metronome {
            if metro_mode_cur == 1 { theme().accent } else { lcd::CYAN }
        } else if metro_resp.hovered() {
            Color32::WHITE
        } else {
            lcd::IDLE
        };
        lcd::metronome_icon(ui.painter(), c_metro.shrink2(vec2(4.0, 5.0)), col);
        if metro_resp.clicked() {
            cmds.push(ControlCmd::ToggleMetronome);
        }
        if metro_resp.hovered() {
            let sub = match metro_sub_cur { 1 => "1/8", 2 => "1/16", 3 => "1/32", _ => "1/4" };
            let mode = if !metronome {
                "apagado"
            } else if metro_mode_cur == 1 {
                "solo count-in"
            } else {
                "encendido"
            };
            self.hover_hint = HoverHint::simple(&format!(
                "Metrónomo {mode} · {sub} · clic izq on/off, clic der opciones"
            ));
        }
        metro_resp.context_menu(|ui| {
            let (mut mode, mut subdiv) = {
                let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
                (st.metronome_mode, st.metronome_subdiv)
            };
            ui.label(egui::RichText::new("Metrónomo").strong());
            ui.separator();
            ui.label("Modo");
            ui.radio_value(&mut mode, 0, "Siempre");
            ui.radio_value(&mut mode, 1, "Solo count-in de grabación");
            ui.radio_value(&mut mode, 2, "Apagado");
            ui.separator();
            ui.label("Subdivisión");
            ui.radio_value(&mut subdiv, 0, "1/4");
            ui.radio_value(&mut subdiv, 1, "1/8");
            ui.radio_value(&mut subdiv, 2, "1/16");
            ui.radio_value(&mut subdiv, 3, "1/32");
            let (cur_mode, cur_sub) = {
                let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
                (st.metronome_mode, st.metronome_subdiv)
            };
            if mode != cur_mode || subdiv != cur_sub {
                shared.edit(|st| {
                    st.metronome_mode = mode;
                    st.metronome_subdiv = subdiv;
                    st.metronome = mode != 2;
                });
            }
        });
    }

    fn toolbar_group_record(
        &mut self,
        ui: &mut egui::Ui,
        shared: &SessionShared,
        cmds: &mut Vec<ControlCmd>,
    ) {
        let (playing, _recording) = {
            let st = shared.state.lock().unwrap();
            (st.playing, st.recording)
        };
        let arranger = self.app_mode == crate::arranger::AppMode::Arranger;
        let master_rec = shared
            .master_rec_active
            .load(std::sync::atomic::Ordering::Relaxed);
        let arrange_armed = shared
            .arranger_capture
            .load(std::sync::atomic::Ordering::Relaxed);
        let rec_active = if arranger { master_rec } else { arrange_armed };
        // Accesos directos a las opciones de grabación (también en Preferencias).
        {
            use lanzadera_core::prefs;
            for (flag, icon, on_text, off_text) in [
                (
                    &prefs::ARM_ON_CREATE,
                    "+●",
                    "Crear clip vacío ARMA la pista · clic para desactivar",
                    "Crear clip vacío NO arma la pista · clic para activar",
                ),
                (
                    &prefs::RECORD_ON_SCENE,
                    "▶●",
                    "Lanzar escena GRABA en la pista armada · clic para solo lanzar",
                    "Lanzar escena SOLO reproduce · clic para que también grabe",
                ),
            ] {
                let on = prefs::get(flag);
                let resp = crate::bitwig::button(ui, icon, on, theme().accent, vec2(32.0, 28.0), true);
                if resp.clicked() {
                    super::set_flow_pref(flag, !on);
                }
                if resp.hovered() {
                    self.hover_hint = HoverHint::simple(if on { on_text } else { off_text });
                }
            }
        }
        ui.add_space(4.0);
        let section_label = "Rec Arrange";
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.label(egui::RichText::new(section_label).size(8.5).color(theme().accent_gold));
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                let rec_label = egui::RichText::new(if !arranger && arrange_armed {
                    "●"
                } else {
                    "REC"
                })
                .size(11.0)
                .strong()
                .color(if rec_active { Color32::WHITE } else { theme().text_dim });
                let rec_btn = ui.add(
                    egui::Button::new(rec_label)
                        .fill(if rec_active { theme().clip_rec.gamma_multiply(0.72) } else { theme().panel_raised })
                        .min_size(vec2(34.0, 22.0)),
                );
                if rec_btn.clicked() {
                    if arranger {
                        if master_rec {
                            shared.master_rec_stop.store(true, std::sync::atomic::Ordering::Relaxed);
                        } else {
                            let path = self.master_rec_target();
                            if let Ok(mut p) = shared.master_rec_path.lock() { *p = path.clone(); }
                            shared.master_rec_start.store(true, std::sync::atomic::Ordering::Relaxed);
                            self.master_rec_started_at = self.now;
                            self.master_rec_path = path;
                        }
                    } else if arrange_armed {
                        shared.finish_arranger_capture();
                        shared.arranger_capture.store(false, std::sync::atomic::Ordering::Relaxed);
                        self.msg = "Captura al arranger desarmada".into();
                    } else {
                        shared.arranger_capture.store(true, std::sync::atomic::Ordering::Relaxed);
                        let now_tick = shared.capture_tick.load(std::sync::atomic::Ordering::Relaxed);
                        let n_tracks = { shared.state.lock().unwrap().tracks.len() };
                        for t in 0..n_tracks {
                            let scene = shared.rt.active_scene(t);
                            if let Some(sc) = scene {
                                let playing_now = matches!(shared.rt.clip_state(t, sc as usize), lanzadera_core::ClipState::Playing);
                                if playing_now {
                                    shared.apply_arranger_capture(lanzadera_engine::capture::CaptureEvent {
                                        track: t as u8, scene: sc as u8, at_tick: now_tick, kind: lanzadera_engine::capture::CAPTURE_START,
                                    });
                                }
                            }
                        }
                        self.msg = if playing { "Captura al arranger armada (grabando lo que ya suena)".into() } else { "Captura al arranger armada (inicia con Play o lanzando escena)".into() };
                    }
                }
                let rec_tip = if arranger {
                    if master_rec { "Detener y guardar la captura en WAV estéreo" } else { "REC global: graba la mezcla en vivo (estéreo) a un archivo WAV" }
                } else if arrange_armed { "Desarmar captura de improvisación al arranger" } else { "Armar captura: grabará lanzamientos de escenas de Clip Launch en el Arranger (inicia con Play o al lanzar escena)" };
                if rec_btn.hovered() { self.hover_hint = HoverHint::simple(rec_tip); }
                rec_btn.on_hover_text(rec_tip);

                let to_arr = ui.add(egui::Button::new(egui::RichText::new("→A").size(11.0)).fill(theme().panel_raised).min_size(vec2(28.0, 22.0)))
                    .on_hover_text("Cambiar la reproducción de todas las pistas al Arranger");
                if to_arr.clicked() {
                    shared.edit(|st| { for tr in st.tracks.iter_mut() { tr.source_mode = lanzadera_core::TrackSourceMode::Arranger; } });
                    self.msg = "Reproducción devuelta al Arranger".into();
                }
                if to_arr.hovered() { self.hover_hint = HoverHint::simple("Switch playback to Arranger (todas las pistas)"); }
            });
        });
        if arranger && master_rec {
            let secs = (self.now - self.master_rec_started_at).max(0.0);
            ui.label(
                egui::RichText::new(format!(
                    "{:02}:{:02}",
                    (secs as u64) / 60,
                    (secs as u64) % 60
                ))
                .size(10.0)
                .color(theme().clip_rec),
            );
        } else if !arranger && arrange_armed {
            ui.label(egui::RichText::new("ARM").size(10.0).color(theme().clip_rec));
        }
        let _ = cmds;
    }

    fn toolbar_group_snap(
        &mut self,
        ui: &mut egui::Ui,
        shared: &SessionShared,
        new_q: &mut Option<Quantize>,
    ) {
        let q = {
            shared
                .state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .quantize
        };
        ui.allocate_ui_with_layout(
            vec2(0.0, 30.0),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let mut q_mut = q;
                egui::ComboBox::from_id_source("quantize_global")
                    .width(58.0)
                    .selected_text(q_label_compact(q))
                    .show_ui(ui, |ui| {
                        for (qq, lbl) in Q_LIST {
                            ui.selectable_value(&mut q_mut, qq, lbl);
                        }
                    });
                if q_mut != q {
                    *new_q = Some(q_mut);
                }
            },
        );
    }

    fn toolbar_group_master(
        &mut self,
        ui: &mut egui::Ui,
        shared: &SessionShared,
        cmds: &mut Vec<ControlCmd>,
    ) {
        let (mut master, mut groove_vol) = {
            let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
            (st.master_volume, st.groove_master)
        };
        if widgets::knob_compact(ui, &mut master, 0.0, 1.0, 0.8, "MASTER") {
            cmds.push(ControlCmd::SetMasterVol { value: master });
        }
        if widgets::knob_compact(ui, &mut groove_vol, 0.0, 1.0, 1.0, "GROOVE") {
            cmds.push(ControlCmd::SetGrooveMasterVol { value: groove_vol });
        }
    }

    fn toolbar_group_windows(&mut self, ui: &mut egui::Ui, shared: &SessionShared) {
        if window_toggle(
            ui,
            WindowGlyph::Inspector,
            "Inspector: muestra detalles del clip/pista/bus seleccionado",
            self.windows.inspector_visible,
            &mut self.hover_hint,
        ) {
            self.windows.inspector_visible = !self.windows.inspector_visible;
        }
        if window_toggle(
            ui,
            WindowGlyph::ClipLaunch,
            "Clip Launch: grilla de escenas y clips de sesión",
            self.windows.clip_launch_visible,
            &mut self.hover_hint,
        ) {
            self.windows.clip_launch_visible = !self.windows.clip_launch_visible;
        }
        if window_toggle(
            ui,
            WindowGlyph::Mixer,
            "Mixer: volúmenes, pan, envíos y medidores por pista",
            self.windows.mixer_visible,
            &mut self.hover_hint,
        ) {
            self.windows.mixer_visible = !self.windows.mixer_visible;
        }
        let groove_on = shared
            .caja_sched
            .enabled
            .load(std::sync::atomic::Ordering::Relaxed);
        let groove_tip = if groove_on {
            "Groove Machine (ON): abrir/cerrar ventana de batería/samples"
        } else {
            "Groove Machine: abrir/cerrar ventana de batería/samples"
        };
        if window_toggle(
            ui,
            WindowGlyph::Groove,
            groove_tip,
            self.windows.groove_machine_visible,
            &mut self.hover_hint,
        ) {
            let v = !self.windows.groove_machine_visible;
            self.set_groove_machine_visible(v, shared);
            if v {
                shared
                    .caja_sched
                    .enabled
                    .store(true, std::sync::atomic::Ordering::Relaxed);
            }
        }
        if window_toggle(
            ui,
            WindowGlyph::Browser,
            "Browser: navegar muestras/plugins y carpetas del proyecto",
            self.windows.browser_visible,
            &mut self.hover_hint,
        ) {
            self.windows.browser_visible = !self.windows.browser_visible;
        }
        if window_toggle(
            ui,
            WindowGlyph::PianoRoll,
            "Piano Roll",
            self.roll.open,
            &mut self.hover_hint,
        ) {
            if self.roll.open {
                self.roll.open = false;
            } else {
                let (t, s) = match self.roll.target {
                    Some(ts) => ts,
                    None => {
                        let (t, s, _) = shared.state.lock().unwrap().record_target();
                        (t, s)
                    }
                };
                self.roll.open_for(t, s);
            }
        }
    }

    fn toolbar_group_file(
        &mut self,
        ui: &mut egui::Ui,
        has_clip: bool,
        can_paste: bool,
        do_undo: &mut bool,
        do_redo: &mut bool,
        do_cut: &mut bool,
        do_copy: &mut bool,
        do_paste: &mut bool,
        do_dup: &mut bool,
        do_del: &mut bool,
    ) {
        let can_undo = !self.undo_stack.is_empty() || self.sample_editor.pieces_can_undo();
        let can_redo = !self.redo_stack.is_empty() || self.sample_editor.pieces_can_redo();
        if op_button(ui, OpGlyph::Undo, can_undo, "Deshacer (Ctrl+Z)") {
            *do_undo = true;
        }
        if op_button(
            ui,
            OpGlyph::Redo,
            can_redo,
            "Rehacer (Ctrl+Y / Ctrl+Mayús+Z)",
        ) {
            *do_redo = true;
        }
        if op_button(ui, OpGlyph::Cut, has_clip, "Cortar clip (Ctrl+X)") {
            *do_cut = true;
        }
        if op_button(ui, OpGlyph::Copy, has_clip, "Copiar clip (Ctrl+C)") {
            *do_copy = true;
        }
        if op_button(ui, OpGlyph::Paste, can_paste, "Pegar clip (Ctrl+V)") {
            *do_paste = true;
        }
        if op_button(ui, OpGlyph::Duplicate, has_clip, "Duplicar clip (Ctrl+D)") {
            *do_dup = true;
        }
        if op_button(ui, OpGlyph::Delete, has_clip, "Eliminar clip (Supr)") {
            *do_del = true;
        }
    }

    fn toolbar_group_meters(&mut self, ui: &mut egui::Ui, shared: &SessionShared, audio_on: bool) {
        let xruns = shared.xruns.load(std::sync::atomic::Ordering::Relaxed);
        let dsp = shared
            .dsp_load_permille
            .load(std::sync::atomic::Ordering::Relaxed) as f32
            / 10.0;
        let pdc = shared
            .pdc_samples
            .load(std::sync::atomic::Ordering::Relaxed);
        let pdc_applied = shared
            .pdc_applied_samples
            .load(std::sync::atomic::Ordering::Relaxed);
        // Verde / ámbar / rojo fijos (no el color del tema): ver `theme::dsp_status_color`.
        let dsp_col = crate::theme::dsp_status_color(dsp);

        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.style_mut().override_font_id = Some(egui::FontId::proportional(9.5));

            ui.add(
                egui::Label::new(
                    egui::RichText::new(if audio_on { "● AUDIO" } else { "○ SIN AUDIO" })
                        .size(9.5)
                        .color(if audio_on { crate::theme::STATUS_OK } else { theme().text_dim }),
                )
                .truncate(),
            );

            ui.add(
                egui::Label::new(
                    egui::RichText::new(format!("DSP {:.0}%", dsp))
                        .size(9.5)
                        .color(dsp_col),
                )
                .truncate(),
            )
            .on_hover_text("Carga DSP estimada (tiempo de proceso / tiempo de bloque)");

            let pdc_txt = if pdc != pdc_applied {
                format!("PDC {}!{}", pdc_applied, pdc)
            } else {
                format!("PDC {}", pdc)
            };
            let pdc_col = if pdc != pdc_applied {
                crate::theme::STATUS_CRIT
            } else if pdc > 0 {
                crate::theme::STATUS_WARN
            } else {
                theme().text_dim
            };
            ui.add(egui::Label::new(egui::RichText::new(pdc_txt).size(9.5).color(pdc_col)).truncate())
                .on_hover_text("Compensación de latencia (samples). Si muestra A!B, la latencia reportada cambió y hay que reiniciar audio para aplicar PDC real.");

            if xruns > 0 {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(format!("XRUN {}", xruns))
                            .size(9.5)
                            .color(crate::theme::STATUS_CRIT),
                    )
                    .truncate(),
                )
                .on_hover_text("Conteo de errores/xruns reportados por el backend de audio");
            }
        });
    }

    fn toolbar_group_output(&mut self, ui: &mut egui::Ui, shared: &SessionShared) {
        // Master REC (WAV estéreo de mezcla) - "Live Jam".
        let master_rec = shared
            .master_rec_active
            .load(std::sync::atomic::Ordering::Relaxed);
        let rec_col = if master_rec { theme().state_rec } else { theme().panel_raised };
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.label(egui::RichText::new("Live Jam").size(8.5).color(theme().accent_gold));
            let rec_btn = ui.add(
                egui::Button::new(egui::RichText::new("● REC").size(9.0).color(if master_rec { egui::Color32::WHITE } else { theme().text_dim }))
                    .fill(rec_col)
                    .min_size(egui::vec2(38.0, 18.0)),
            );
            let rec_btn = rec_btn.on_hover_text("Grabar mezcla estéreo (WAV) de la improvisación (Live Jam)");
            if rec_btn.clicked() {
                if master_rec {
                    shared.master_rec_stop.store(true, std::sync::atomic::Ordering::Relaxed);
                    self.msg = format!("Grabación guardada: {}", self.master_rec_path);
                } else {
                    let path = self.master_rec_target();
                    if let Ok(mut p) = shared.master_rec_path.lock() { *p = path.clone(); }
                    shared.master_rec_start.store(true, std::sync::atomic::Ordering::Relaxed);
                    self.master_rec_started_at = self.now;
                    self.master_rec_path = path.clone();
                    self.msg = format!("Grabando WAV: {}", path);
                }
            }
            if rec_btn.hovered() {
                self.hover_hint = HoverHint::simple("Grabar mezcla estéreo (WAV) de la improvisación (Live Jam)");
            }
        });
        if master_rec {
            let secs = (self.now - self.master_rec_started_at).max(0.0);
            ui.label(
                egui::RichText::new(format!(
                    "{:02}:{:02}",
                    (secs as u64) / 60,
                    (secs as u64) % 60
                ))
                .size(9.0)
                .color(theme().clip_rec),
            );
            ui.label(
                egui::RichText::new(
                    self.master_rec_path
                        .rsplit('/')
                        .next()
                        .unwrap_or(&self.master_rec_path),
                )
                .size(9.0)
                .color(theme().text_dim),
            )
            .on_hover_text(format!("Ruta WAV: {}", self.master_rec_path));
        }

    }
}
