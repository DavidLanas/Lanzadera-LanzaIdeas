use super::*;

impl SessionView {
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
        let mut open = self.windows.clip_launch_visible;
        let apply_layout = self.window_layout_apply_frames > 0;
        let default_sz = egui::vec2(980.0, 560.0);
        let saved_sz = self
            .windows
            .clip_launch_size
            .filter(|s| s.x > 100.0 && s.y > 100.0);
        let mut win = egui::Window::new("Clip Launch")
            .open(&mut open)
            .min_size([320.0, 200.0])
            .max_size([8000.0, 8000.0])
            .constrain_to(Self::floating_area(ctx))
            .resizable(true)
            .frame(Self::window_frame());
        if apply_layout {
            let sz = saved_sz.unwrap_or(default_sz);
            match self.windows.clip_launch_pos {
                Some(p) => {
                    let (p, sz) = Self::fit_window(p, sz, Self::floating_area(ctx));
                    win = win.fixed_size(sz).current_pos(p);
                }
                None => {
                    win = win.fixed_size(sz);
                }
            }
        } else {
            win = win.default_size(saved_sz.unwrap_or(default_sz));
            if let Some(p) = self.windows.clip_launch_pos {
                win = win.default_pos(p);
            }
        }
        let resp = win.show(ctx, |ui| {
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
        if resp.is_some() {
            let rect = ctx.memory(|mem| mem.area_rect(egui::Id::new("Clip Launch")));
            if let Some(r) = rect {
                self.windows.clip_launch_pos = Some(r.min);
                if !apply_layout || self.window_layout_apply_frames == 1 {
                    self.windows.clip_launch_size = Some(r.size());
                }
            }
        }
        self.windows.clip_launch_visible = open;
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
        self.groove_wave_cache[pad] = None;
        Ok(format!("Aplicado en pad {} slot {}", pad + 1, slot + 1))
    }

    #[allow(dead_code)]

    pub(super) fn global_browser_window(
        &mut self,
        ctx: &egui::Context,
        shared: &Arc<SessionShared>,
    ) {
        let mut open = self.windows.browser_visible;
        let apply_layout = self.window_layout_apply_frames > 0;
        let default_sz = egui::vec2(560.0, 560.0);
        let saved_sz = self
            .windows
            .browser_size
            .filter(|s| s.x > 100.0 && s.y > 100.0);

        let mut win = egui::Window::new("Browser")
            .open(&mut open)
            .constrain_to(Self::floating_area(ctx))
            .max_size([8000.0, 8000.0])
            .min_size([420.0, 360.0])
            .resizable(true)
            .frame(Self::window_frame_inspector_browser());
        if apply_layout {
            let sz = saved_sz.unwrap_or(default_sz);
            match self.windows.browser_pos {
                Some(p) => {
                    let (p, sz) = Self::fit_window(p, sz, Self::floating_area(ctx));
                    win = win.fixed_size(sz).current_pos(p);
                }
                None => {
                    win = win.fixed_size(sz);
                }
            }
        } else {
            win = win.default_size(saved_sz.unwrap_or(default_sz));
            if let Some(p) = self.windows.browser_pos {
                win = win.default_pos(p);
            }
        }
        let resp = win.show(ctx, |ui| {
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

        if resp.is_some() {
            let rect = ctx.memory(|mem| mem.area_rect(egui::Id::new("Browser")));
            if let Some(r) = rect {
                self.windows.browser_pos = Some(r.min);
                if !apply_layout || self.window_layout_apply_frames == 1 {
                    self.windows.browser_size = Some(r.size());
                }
            }
        }
        self.windows.browser_visible = open;
    }

    pub(super) fn global_inspector_window(
        &mut self,
        ctx: &egui::Context,
        shared: &Arc<SessionShared>,
    ) {
        let mut open = self.windows.inspector_visible;
        let apply_layout = self.window_layout_apply_frames > 0;
        let default_sz = egui::vec2(300.0, 560.0);
        let saved_sz = self
            .windows
            .inspector_size
            .filter(|s| s.x > 100.0 && s.y > 100.0);

        let mut win = egui::Window::new("Inspector")
            .open(&mut open)
            .constrain_to(Self::floating_area(ctx))
            .max_size([8000.0, 8000.0])
            .min_size([240.0, 320.0])
            .resizable(true)
            .frame(Self::window_frame_inspector_browser());
        if apply_layout {
            let sz = saved_sz.unwrap_or(default_sz);
            match self.windows.inspector_pos {
                Some(p) => {
                    let (p, sz) = Self::fit_window(p, sz, Self::floating_area(ctx));
                    win = win.fixed_size(sz).current_pos(p);
                }
                None => {
                    win = win.fixed_size(sz);
                }
            }
        } else {
            win = win.default_size(saved_sz.unwrap_or(default_sz));
            if let Some(p) = self.windows.inspector_pos {
                win = win.default_pos(p);
            }
        }
        let resp = win.show(ctx, |ui| {
            egui::ScrollArea::vertical()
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

        if resp.is_some() {
            let rect = ctx.memory(|mem| mem.area_rect(egui::Id::new("Inspector")));
            if let Some(r) = rect {
                self.windows.inspector_pos = Some(r.min);
                if !apply_layout || self.window_layout_apply_frames == 1 {
                    self.windows.inspector_size = Some(r.size());
                }
            }
        }
        self.windows.inspector_visible = open;

        // Ventana desacoplada del analizador de espectro (Master).
        self.master_spectrum.draw_window(ctx, shared, "master", "Espectro Master");

        // Ventanas externas FX nativos (Delay/Reverb) por pista seleccionada
        let t = {
            let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
            st.selected_track.min(st.tracks.len().saturating_sub(1))
        };
        for (fx_name, is_delay) in [("Delay", true), ("Reverb", false)] {
            let key = egui::Id::new((if is_delay { "fxwin_delay" } else { "fxwin_reverb" }, t));
            let mut open = ctx.memory(|m| m.data.get_temp::<bool>(key).unwrap_or(false));
            if !open { continue; }
            let title = format!("{} · Pista {}", fx_name, t + 1);
            egui::Window::new(title).id(egui::Id::new((fx_name, "win", t))).open(&mut open).default_size([320.0, 180.0]).resizable(true).show(ctx, |ui| {
                let (mut d_on, mut d_mix, mut d_time, mut d_fb, mut r_on, mut r_mix, mut r_size, mut r_damp) = {
                    let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
                    let tr = &st.tracks[t.min(st.tracks.len()-1)];
                    (tr.delay_on, tr.delay_mix, tr.delay_time_ms, tr.delay_feedback, tr.reverb_on, tr.reverb_mix, tr.reverb_size, tr.reverb_damp)
                };
                let mut changed = false;
                if is_delay {
                    changed |= ui.checkbox(&mut d_on, "Delay On").changed();
                    ui.horizontal_wrapped(|ui| {
                        changed |= widgets::knob(ui, &mut d_mix, 0.0, 1.0, 0.25, "Mix");
                        changed |= widgets::knob(ui, &mut d_time, 10.0, 2000.0, 380.0, "Time ms");
                        changed |= widgets::knob(ui, &mut d_fb, 0.0, 0.95, 0.35, "Feedback");
                    });
                } else {
                    changed |= ui.checkbox(&mut r_on, "Reverb On").changed();
                    ui.horizontal_wrapped(|ui| {
                        changed |= widgets::knob(ui, &mut r_mix, 0.0, 1.0, 0.20, "Mix");
                        changed |= widgets::knob(ui, &mut r_size, 0.0, 1.0, 0.70, "Size");
                        changed |= widgets::knob(ui, &mut r_damp, 0.0, 1.0, 0.35, "Damp");
                    });
                }
                if changed {
                    shared.edit(|st| { if let Some(tr) = st.tracks.get_mut(t) {
                        tr.delay_on=d_on; tr.delay_mix=d_mix.clamp(0.0,1.0); tr.delay_time_ms=d_time.clamp(10.0,2000.0); tr.delay_feedback=d_fb.clamp(0.0,0.95);
                        tr.reverb_on=r_on; tr.reverb_mix=r_mix.clamp(0.0,1.0); tr.reverb_size=r_size.clamp(0.0,1.0); tr.reverb_damp=r_damp.clamp(0.0,1.0);
                    }});
                }
            });
            ctx.memory_mut(|m| m.data.insert_temp(key, open));
        }
    }

    pub(super) fn mixer_window(
        &mut self,
        ctx: &egui::Context,
        shared: &Arc<SessionShared>,
        audio_on: bool,
    ) {
        let mut open = self.windows.mixer_visible;
        let apply_layout = self.window_layout_apply_frames > 0;
        let default_sz = egui::vec2(900.0, 280.0);
        let saved_sz = self
            .windows
            .mixer_size
            .filter(|s| s.x > 100.0 && s.y > 100.0);

        let mut win = egui::Window::new("Mixer")
            .open(&mut open)
            .constrain_to(Self::floating_area(ctx))
            .max_size([8000.0, 8000.0])
            .min_size([420.0, 180.0])
            .resizable(true)
            .frame(Self::window_frame());
        if apply_layout {
            let sz = saved_sz.unwrap_or(default_sz);
            match self.windows.mixer_pos {
                Some(p) => {
                    let (p, sz) = Self::fit_window(p, sz, Self::floating_area(ctx));
                    win = win.fixed_size(sz).current_pos(p);
                }
                None => {
                    win = win.fixed_size(sz);
                }
            }
        } else {
            win = win.default_size(saved_sz.unwrap_or(default_sz));
            if let Some(p) = self.windows.mixer_pos {
                win = win.default_pos(p);
            }
        }
        let resp = win.show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.mixer_tab, MixerWindowTab::Mixer, "Mixer");
                ui.selectable_value(&mut self.mixer_tab, MixerWindowTab::Device, "DEVICE");
                ui.selectable_value(&mut self.mixer_tab, MixerWindowTab::Mod, "MOD");
            });
            ui.separator();
            match self.mixer_tab {
                MixerWindowTab::Mixer => self.mixer(ui, shared, audio_on),
                MixerWindowTab::Device => self.mixer_device_tab(ui, shared),
                MixerWindowTab::Mod => self.mixer_mod_tab(ui, shared),
            }
        });
        if resp.is_some() {
            let rect = ctx.memory(|mem| mem.area_rect(egui::Id::new("Mixer")));
            if let Some(r) = rect {
                self.windows.mixer_pos = Some(r.min);
                if !apply_layout || self.window_layout_apply_frames == 1 {
                    self.windows.mixer_size = Some(r.size());
                }
            }
        }

        self.windows.mixer_visible = open;
    }
}
