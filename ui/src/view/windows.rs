use super::*;

impl SessionView {
    /// Abre o cierra Groove Machine coordinando el resto de paneles:
    /// al abrir, oculta Clip Launch y Mixer (recordando cuáles estaban visibles)
    /// y deja el Browser lateral expuesto en la pestaña Groove, para que
    /// Inspector + Groove Machine + Browser ocupen todo el espacio.
    /// Al cerrar, restaura Clip Launch y Mixer a su visibilidad previa.
    pub(super) fn set_groove_machine_visible(
        &mut self,
        visible: bool,
        shared: &SessionShared,
    ) {
        if visible {
            if !self.windows.groove_machine_visible {
                self.groove_restored_views = Some((
                    self.windows.clip_launch_visible,
                    self.windows.mixer_visible,
                ));
                self.windows.clip_launch_visible = false;
                self.windows.mixer_visible = false;
            }
            self.windows.browser_visible = true;
            self.browser_tab = BrowserTab::Groove;
        } else if self.windows.groove_machine_visible {
            if let Some((clip_launch, mixer)) = self.groove_restored_views.take() {
                self.windows.clip_launch_visible = clip_launch;
                self.windows.mixer_visible = mixer;
            }
        }
        self.windows.groove_machine_visible = visible;
        shared
            .groove_machine_visible
            .store(visible, std::sync::atomic::Ordering::Relaxed);
    }

    pub(super) fn window_frame() -> egui::Frame {
        egui::Frame::none()
            .fill(theme().surface_0)
            .stroke(Stroke::new(1.0, theme().border))
            .rounding(crate::theme::RADIUS.md)
    }

    pub(super) fn window_frame_inspector_browser() -> egui::Frame {
        let mut fill = theme().surface_0;
        if lanzadera_core::config::get().theme_mode == "lynx_ocean" {
            // Unos tonos más claro que el resto en Lynx Ocean
            fill = egui::Color32::from_rgb(
                fill.r().saturating_add(14),
                fill.g().saturating_add(15),
                fill.b().saturating_add(20),
            );
        }
        egui::Frame::none()
            .fill(fill)
            .stroke(Stroke::new(1.0, theme().border))
            .rounding(crate::theme::RADIUS.md)
    }

    /// Área útil para las ventanas flotantes: debajo de la barra superior y
    /// dentro del borde visible de la pantalla.
    pub(super) fn floating_area(ctx: &egui::Context) -> egui::Rect {
        ctx.available_rect()
    }

    /// Encaja una ventana en el área: recorta el tamaño si no cabe y la mueve
    /// para que su borde inferior no pase del límite de la pantalla.
    pub(super) fn fit_window(
        pos: egui::Pos2,
        size: egui::Vec2,
        area: egui::Rect,
    ) -> (egui::Pos2, egui::Vec2) {
        let size = egui::vec2(size.x.min(area.width()), size.y.min(area.height()));
        let x = pos
            .x
            .clamp(area.min.x, (area.max.x - size.x).max(area.min.x));
        let y = pos
            .y
            .clamp(area.min.y, (area.max.y - size.y).max(area.min.y));
        (egui::pos2(x, y), size)
    }

    pub(super) fn clip_launch_window(
        &mut self,
        ctx: &egui::Context,
        shared: &Arc<SessionShared>,
        audio_on: bool,
    ) {
        let visible = self.windows.clip_launch_visible;
        let frame = egui::Frame::none()
            .fill(theme().bg)
            .inner_margin(egui::Margin::symmetric(4.0, 2.0));
        egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
            if !visible {
                return;
            }
            // Cabecera del grid: añadir/quitar pistas vive en el vértice
            // superior izquierdo del Clip Launch, así que aquí solo queda
            // la etiqueta y el recuento.
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new("SESSION")
                        .size(11.0)
                        .strong()
                        .color(theme().accent_gold),
                );
                ui.separator();
                let (nt, ns) = {
                    let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
                    (st.tracks.len(), st.scenes.len())
                };
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        egui::RichText::new(format!("{nt} pistas · {ns} escenas"))
                            .size(10.0)
                            .color(theme().text_dim),
                    );
                });
            });
            ui.add_space(2.0);
            let sz = ui.available_size();
            ui.allocate_ui_with_layout(sz, egui::Layout::top_down(egui::Align::LEFT), |ui| {
                self.clip_grid(ui, ctx, shared, audio_on);
            });
        });
    }

    pub(super) fn export_groove_to_clip_launch(&mut self, shared: &SessionShared, scene: usize) {
        // Exporta Groove a MIDI temporal y lo importa como clip en una pista Groove dedicada.
        let mid_path = match shared.groove.export_midi(false, true) {
            Ok(p) => p,
            Err(e) => {
                self.msg = format!("⚠ No se pudo exportar Groove: {}", e);
                return;
            }
        };
        let (mut notes, bars) =
            match lanzadera_engine::midi_file::parse_midi(&mid_path.to_string_lossy()) {
                Ok(n) => n,
                Err(e) => {
                    self.msg = format!("⚠ No se pudo leer MIDI de Groove: {}", e);
                    return;
                }
            };
        if notes.is_empty() {
            self.msg = "⚠ El patrón Groove no tiene notas para exportar".into();
            return;
        }
        let loop_bars = bars.max(
            self.groove_snap
                .as_ref()
                .map(|s| s.pattern.bars.max(1) as u8)
                .unwrap_or(4),
        );
        notes.sort_by_key(|n| (n.tick_start, n.note));

        let (track, sc) = shared.edit(|st| {
            let idx = if let Some(i) = st.tracks.iter().position(|t| t.name == "Groove") {
                i
            } else {
                let mut tr = lanzadera_core::Track::default();
                tr.name = "Groove".into();
                tr.kind = lanzadera_core::TrackKind::Instrument;
                tr.color = [240, 170, 60];
                let _ = st.push_track(tr);
                st.tracks.len().saturating_sub(1)
            };
            let mut sc = scene;
            if let Some(tr) = st.tracks.get_mut(idx) {
                sc = scene.min(tr.clips.len().saturating_sub(1));
                let mut c = lanzadera_core::Clip::default();
                c.name = format!("Groove S{}", sc + 1);
                c.loop_bars = loop_bars;
                c.midi_notes = notes;
                c.color = [240, 170, 60];
                if let Some(slot) = tr.clips.get_mut(sc) {
                    *slot = Some(c);
                }
            }
            st.selected_track = idx;
            st.selected_scene = sc;
            st.selected_clip = Some((idx, sc));
            (idx, sc)
        });
        shared.sync_midi(track, sc);
        shared.samples.clear(track, sc);
        self.inspector_focus = InspectorFocus::Clip;
        self.msg = format!("Groove exportado a Clip Launch: P{}·E{}", track + 1, sc + 1);
    }

    pub(super) fn apply_groove_sample_op(
        &mut self,
        shared: &Arc<SessionShared>,
        pad: usize,
        slot: usize,
        op: lanzadera_engine::sample_edit::SampleOp,
        sample_rate: u32,
    ) -> Result<String, String> {
        use lanzadera_engine::sample_edit::SampleOp;
        let sd = shared
            .caja_store
            .load_sample(pad, slot)
            .ok_or("No hay muestra cargada")?;
        let ch = if sd.right.is_some() { 2usize } else { 1usize };
        let frames = sd.len();
        if frames == 0 {
            return Err("Muestra vacía".into());
        }
        let mut data = Vec::with_capacity(frames * ch);
        for i in 0..frames {
            data.push(sd.left.get(i).copied().unwrap_or(0.0));
            if ch == 2 {
                data.push(
                    sd.right
                        .as_ref()
                        .and_then(|r| r.get(i).copied())
                        .unwrap_or(0.0),
                );
            }
        }
        fn range_frames(lo: f32, hi: f32, frames: usize) -> (usize, usize) {
            let a = (lo.clamp(0.0, 1.0) * frames as f32) as usize;
            let b = (hi.clamp(0.0, 1.0) * frames as f32) as usize;
            (a.min(b), b.max(a))
        }
        match op {
            SampleOp::Gain(g) => {
                for v in &mut data {
                    *v *= g;
                }
            }
            SampleOp::Normalize => {
                let peak = data.iter().fold(0.0f32, |m, v| m.max(v.abs()));
                if peak < 1e-6 {
                    return Err("La muestra es silencio".into());
                }
                let g = 0.99 / peak;
                for v in &mut data {
                    *v *= g;
                }
            }
            SampleOp::Reverse => {
                for f in 0..frames / 2 {
                    let a = f * ch;
                    let b = (frames - 1 - f) * ch;
                    for c in 0..ch {
                        data.swap(a + c, b + c);
                    }
                }
            }
            SampleOp::ReverseRange(_, _) => {
                return Err(
                    "Reversa de selección no disponible en editor embebido de Groove".into(),
                )
            }
            SampleOp::Silence(lo, hi) => {
                let (a, b) = range_frames(lo, hi, frames);
                if b <= a {
                    return Err("Selección vacía".into());
                }
                for f in a..b {
                    for c in 0..ch {
                        data[f * ch + c] = 0.0;
                    }
                }
            }
            SampleOp::FadeIn(lo, hi) => {
                let (a, b) = range_frames(lo, hi, frames);
                if b <= a {
                    return Err("Selección vacía".into());
                }
                let n = (b - a) as f32;
                for f in a..b {
                    let g = (f - a) as f32 / n;
                    for c in 0..ch {
                        data[f * ch + c] *= g;
                    }
                }
            }
            SampleOp::FadeOut(lo, hi) => {
                let (a, b) = range_frames(lo, hi, frames);
                if b <= a {
                    return Err("Selección vacía".into());
                }
                let n = (b - a) as f32;
                for f in a..b {
                    let g = 1.0 - (f - a) as f32 / n;
                    for c in 0..ch {
                        data[f * ch + c] *= g;
                    }
                }
            }
            SampleOp::Trim(_, _) => {
                return Err("Trim no disponible en editor embebido de Groove".into())
            }
        }

        let dir = std::path::PathBuf::from("/tmp/lanzadera_groove_edits");
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let mut dest = dir.join(format!("pad{}_slot{}_edit.wav", pad, slot));
        let mut n = 1;
        while dest.exists() {
            dest = dir.join(format!("pad{}_slot{}_edit{}.wav", pad, slot, n));
            n += 1;
        }
        let spec = hound::WavSpec {
            channels: ch as u16,
            sample_rate,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };
        let mut w = hound::WavWriter::create(&dest, spec).map_err(|e| e.to_string())?;
        for v in &data {
            w.write_sample(*v).map_err(|e| e.to_string())?;
        }
        w.finalize().map_err(|e| e.to_string())?;

        let (left, right) = if ch == 2 {
            let mut l = Vec::with_capacity(frames);
            let mut r = Vec::with_capacity(frames);
            for f in 0..frames {
                l.push(data[f * 2]);
                r.push(data[f * 2 + 1]);
            }
            (l, Some(r))
        } else {
            (data, None)
        };
        let sample =
            std::sync::Arc::new(lanzadera_engine::caja_drums::sample::Sample { left, right });
        shared.caja_store.store_sample(pad, slot, sample);
        shared.record_pad_edit(pad, slot, &dest.to_string_lossy());
        self.groove_wave_cache[pad] = None;
        Ok(format!("Aplicado en pad {} slot {}", pad + 1, slot + 1))
    }

    #[allow(dead_code)]

    pub(super) fn global_browser_window(
        &mut self,
        ctx: &egui::Context,
        shared: &Arc<SessionShared>,
    ) {
        let apply_layout = self.window_layout_apply_frames > 0;
        let w = self.windows.browser_size.map_or(320.0, |s| s.x).clamp(260.0, 560.0);
        let mut panel = egui::SidePanel::right("dock_browser")
            .frame(crate::bitwig::dock_frame())
            .resizable(true)
            .default_width(w)
            .width_range(260.0..=560.0);
        if apply_layout {
            panel = panel.exact_width(w);
        }
        let resp = panel.show(ctx, |ui| {
            if crate::bitwig::panel_header(ui, "Browser") {
                self.windows.browser_visible = false;
            }
            egui::Frame::none().inner_margin(6.0).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(&mut self.browser_tab, BrowserTab::Files, "📂 Directorio");
                ui.selectable_value(
                    &mut self.browser_tab,
                    BrowserTab::Instruments,
                    "🎹 Instrumentos",
                );
                ui.selectable_value(&mut self.browser_tab, BrowserTab::NoteFx, "🎼 Note FX");
                ui.selectable_value(&mut self.browser_tab, BrowserTab::Fx, "FX");
                ui.selectable_value(&mut self.browser_tab, BrowserTab::Groove, "🥁 Groove");
            });
            ui.separator();

            match self.browser_tab {
                BrowserTab::Files => self.browser_files_tab(ui, shared),
                BrowserTab::Instruments => {
                    self.browser_plugins_tab(ui, shared, BrowserTarget::Instrument)
                }
                BrowserTab::NoteFx => self.browser_plugins_tab(ui, shared, BrowserTarget::NoteFx),
                BrowserTab::Fx => self.browser_plugins_tab(ui, shared, BrowserTarget::Fx),
                BrowserTab::Groove => self.browser_groove_tab(ui, shared),
            }
            });
        });
        if !apply_layout {
            self.windows.browser_size = Some(resp.response.rect.size());
        }
    }

    pub(super) fn global_inspector_window(
        &mut self,
        ctx: &egui::Context,
        shared: &Arc<SessionShared>,
    ) {
        let apply_layout = self.window_layout_apply_frames > 0;
        let w = self.windows.inspector_size.map_or(280.0, |s| s.x).clamp(240.0, 460.0);
        let mut panel = egui::SidePanel::left("dock_inspector")
            .frame(crate::bitwig::dock_frame())
            .resizable(true)
            .default_width(w)
            .width_range(240.0..=460.0);
        if apply_layout {
            panel = panel.exact_width(w);
        }
        let resp = panel.show(ctx, |ui| {
            if crate::bitwig::panel_header(ui, "Inspector") {
                self.windows.inspector_visible = false;
            }
            egui::Frame::none().inner_margin(6.0).show(ui, |ui| {
            egui::ScrollArea::both()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    // El inspector sigue el FOCO, no la visibilidad de la ventana GM.
                    // Sin foco explícito se conserva el comportamiento anterior.
                    let groove_focused = match self.inspector_focus {
                        InspectorFocus::GroovePad
                        | InspectorFocus::GrooveMixer
                        | InspectorFocus::GrooveStep => true,
                        InspectorFocus::Clip | InspectorFocus::Track | InspectorFocus::Note => {
                            false
                        }
                        _ => self.windows.groove_machine_visible,
                    };
                    if self.inspector_bus.is_none() && groove_focused {
                        if self.groove_chords
                            || shared
                                .groove_sub_mode
                                .load(std::sync::atomic::Ordering::Relaxed)
                                == 3
                        {
                            self.inspector_groove_chords(ui, shared);
                            ui.separator();
                            self.inspector_groove_cell(ui, shared);
                        } else {
                            match self.groove_tab {
                                GrooveScreenTab::Main => match self.groove_detail_tab {
                                    GrooveDetailTab::Chord => {
                                        self.inspector_groove_chords(ui, shared)
                                    }
                                    GrooveDetailTab::Params => {
                                        self.inspector_groove_cell(ui, shared)
                                    }
                                },
                                GrooveScreenTab::Step => {
                                    self.inspector_groove_step_extras(ui, shared);
                                    if self.groove_view == 1 || self.groove_event {
                                        self.inspector_groove_cell(ui, shared);
                                    } else {
                                        self.inspector_groove_step(ui, shared);
                                    }
                                }
                            }
                        }
                    } else if let Some(bus) = self.inspector_bus {
                        // Master / Groove: misma ficha que una pista pero solo
                        // permite insertar FX (EQ, analizadores, etc.).
                        self.inspector_bus_body(ui, shared, bus);
                    } else if self.inspector_focus == InspectorFocus::Note {
                        self.inspector_note_body(ui, shared);
                    } else {
                        // Contexto Clip Launch: inspector completo (clip, EQ, plugin
                        // CLAP y sus parámetros), no solo etiquetas de transporte.
                        self.inspector_clip_body(ui, shared);
                    }
                });
            });
        });
        if !apply_layout {
            self.windows.inspector_size = Some(resp.response.rect.size());
        }
    }

    pub(super) fn mixer_window(
        &mut self,
        ctx: &egui::Context,
        shared: &Arc<SessionShared>,
        audio_on: bool,
    ) {
        let apply_layout = self.window_layout_apply_frames > 0;
        let max_h = (ctx.screen_rect().height() * 0.7).max(200.0);
        let h = self.windows.mixer_size.map_or(340.0, |s| s.y).clamp(180.0, max_h);
        let mut panel = egui::TopBottomPanel::bottom("dock_mixer")
            .frame(crate::bitwig::dock_frame().inner_margin(6.0))
            .resizable(true)
            .default_height(h)
            .height_range(180.0..=max_h);
        if apply_layout {
            panel = panel.exact_height(h);
        }
        let resp = panel.show(ctx, |ui| {
            ui.horizontal(|ui| {
                if ui.small_button("✕").on_hover_text("Cerrar panel").clicked() {
                    self.windows.mixer_visible = false;
                }
                ui.selectable_value(&mut self.mixer_tab, MixerWindowTab::Mixer, "Mixer");
                ui.selectable_value(&mut self.mixer_tab, MixerWindowTab::Device, "DEVICE");
                ui.selectable_value(&mut self.mixer_tab, MixerWindowTab::Mod, "MOD");
            });
            ui.separator();
            egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| match self.mixer_tab {
                MixerWindowTab::Mixer => self.mixer(ui, shared, audio_on),
                MixerWindowTab::Device => self.mixer_device_tab(ui, shared),
                MixerWindowTab::Mod => self.mixer_mod_tab(ui, shared),
            });
        });
        if !apply_layout {
            self.windows.mixer_size = Some(resp.response.rect.size());
        }
    }

}
