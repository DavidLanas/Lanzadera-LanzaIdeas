use super::super::*;

impl SessionView {
    pub(in crate::view) fn groove_machine_window(
        &mut self,
        ctx: &egui::Context,
        shared: &Arc<SessionShared>,
    ) {
        let was_open = self.windows.groove_machine_visible;
        let mut open = was_open;
        let apply_layout = self.window_layout_apply_frames > 0;

        let area = Self::floating_area(ctx);
        // Ocupar casi toda la pantalla, respetando la barra superior.
        let default_sz = egui::vec2(
            (area.width() - 16.0).clamp(900.0, 2400.0),
            (area.height() - 8.0).clamp(560.0, 1600.0),
        );
        let default_pos = egui::pos2(area.min.x + 8.0, area.min.y + 4.0);
        let mut win = egui::Window::new("Groove Machine")
            .open(&mut open)
            .constrain_to(area)
            .max_size([8000.0, 8000.0])
            .min_size([560.0, 360.0])
            .resizable(true)
            .frame(Self::window_frame());
        let saved_sz = self
            .windows
            .groove_size
            .filter(|s| s.x > 100.0 && s.y > 100.0);
        let area_id = egui::Id::new("Groove Machine");
        let area_rect = ctx.memory(|mem| mem.area_rect(area_id));
        let has_good_state = area_rect
            .map(|r| r.width() >= 100.0 && r.height() >= 100.0)
            .unwrap_or(false);
        if apply_layout {
            let sz = saved_sz.unwrap_or(default_sz);
            let pos = self.windows.groove_pos.unwrap_or(default_pos);
            let (pos, sz) = Self::fit_window(pos, sz, area);
            win = win.fixed_size(sz).current_pos(pos);
        } else if !has_good_state {
            // Primera apertura / estado inválido: ocupar pantalla, respetando barra superior.
            // También aquí se encaja en el área visible: con un tamaño guardado de otra pantalla
            // (o el de fábrica en una pantalla pequeña) la ventana salía por abajo.
            let (pos, sz) = Self::fit_window(
                self.windows.groove_pos.unwrap_or(default_pos),
                saved_sz.unwrap_or(default_sz),
                area,
            );
            win = win.default_size(sz).current_pos(pos);
        }
        // Con estado válido y sin apply_layout: no forzar tamaño/posición;
        // egui preserva el resize manual del usuario.
        let resp = win.show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.groove_tab, GrooveScreenTab::Main, "Groove");
                    ui.selectable_value(&mut self.groove_tab, GrooveScreenTab::Step, "Step");
                    if ui
                        .button("❓ Ayuda")
                        .on_hover_text("Guía: flujo de trabajo, controles, mouse y atajos")
                        .clicked()
                    {
                        self.open_groove_help();
                    }

                    ui.separator();

                    let enabled = shared.caja_sched.enabled.load(std::sync::atomic::Ordering::Relaxed);
                    if ui.add(
                        egui::Button::new(if enabled { "Motor ON" } else { "Motor OFF" })
                            .fill(if enabled { theme().clip_playing.gamma_multiply(0.55) } else { theme().panel })
                    ).clicked() {
                        shared.caja_sched.toggle();
                    }

                    let step = groove_head(shared);
                    if enabled && step != 255 {
                        ui.label(egui::RichText::new(format!("Step {}/16", step + 1)).color(theme().accent).size(11.0));
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let (gmaster, gpeak) = {
                            let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
                            (st.groove_master, shared.rt.groove_peak())
                        };
                        let mut gm = gmaster;
                        ui.add_space(4.0);
                        let r = ui.add(egui::Slider::new(&mut gm, 0.0..=1.5).text("GM Master").show_value(false));
                        if r.changed() { shared.apply_control(ControlCmd::SetGrooveMasterVol { value: gm }); }
                        ui.label(egui::RichText::new(format!("OUT {:>4.1} dB", 20.0 * (gpeak.max(1e-5)).log10())).size(10.0).color(theme().text_dim));
                    });
                });

                ui.separator();

                // ── Contexto de edición: Global o Clip Groove ──
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new("Editando:").color(theme().text_dim).size(11.0));
                    let mut bind = self.groove_edit_bind_clip;
                    if ui.checkbox(&mut bind, "Clip seleccionado").on_hover_text("Cuando hay un clip Groove seleccionado, Rack/Step editan ese clip (patrones/variaciones/compases). Si no, editan el Groove global.").changed() {
                        self.groove_edit_bind_clip = bind;
                    }
                    // Resolver clip objetivo
                    let selected = shared.state.lock().unwrap_or_else(|e| e.into_inner()).selected_clip;
                    let groove_track = shared.state.lock().unwrap_or_else(|e| e.into_inner()).tracks.iter().position(|t| t.name.eq_ignore_ascii_case("Groove"));
                    let mut target: Option<(usize, usize)> = None;
                    if self.groove_edit_bind_clip {
                        if let Some((t,s)) = self.groove_edit_clip {
                            // mantener si existe y es groove
                            let ok = shared.state.lock().unwrap_or_else(|e| e.into_inner()).tracks.get(t).and_then(|tr| tr.clips.get(s)).and_then(|c| c.as_ref()).map(|c| c.groove_sequence.is_some()).unwrap_or(false);
                            if ok { target = Some((t,s)); }
                        }
                        if target.is_none() {
                            if let (Some((t,s)), Some(gt)) = (selected, groove_track) {
                                if t == gt {
                                    let ok = shared.state.lock().unwrap_or_else(|e| e.into_inner()).tracks.get(t).and_then(|tr| tr.clips.get(s)).and_then(|c| c.as_ref()).map(|c| c.groove_sequence.is_some()).unwrap_or(false);
                                    if ok { target = Some((t,s)); }
                                }
                            }
                        }
                        self.groove_edit_clip = target;
                    } else {
                        // modo global explícito
                        // no pisar groove_edit_clip, solo no usarlo
                    }

                    if self.groove_edit_bind_clip {
                        if let Some((t,s)) = self.groove_edit_clip {
                            let (name, bars, blocks) = {
                                let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
                                let c = st.tracks.get(t).and_then(|tr| tr.clips.get(s)).and_then(|c| c.as_ref());
                                let name = c.map(|c| c.name.clone()).unwrap_or_else(|| "Clip".into());
                                let bars = c.map(|c| (c.effective_loop_ticks() as f32 / lanzadera_core::TICKS_PER_BAR as f32).ceil().max(1.0) as u32).unwrap_or(1);
                                let blocks = c.and_then(|c| c.groove_sequence.as_ref()).map(|g| g.blocks.len()).unwrap_or(0);
                                (name, bars, blocks)
                            };
                            ui.label(egui::RichText::new(format!("Clip: {} · {} comp · {} variaciones", name, bars, blocks)).color(theme().accent).size(11.0));
                            if ui.button("Hacer único").on_hover_text("Clona los patrones usados por este clip para que editarlo no afecte a otros clips/global").clicked() {
                                self.groove_make_clip_unique(shared, t, s);
                            }
                        } else {
                            ui.label(egui::RichText::new("Groove global (sin clip Groove seleccionado)").color(theme().text_dim).size(11.0));
                        }
                    } else {
                        ui.label(egui::RichText::new("Groove global").color(theme().text_dim).size(11.0));
                    }
                });

                ui.separator();

                // ── Presets del Groove (viven dentro del proyecto .lanzadera) ──
                ui.horizontal_wrapped(|ui| {
                    let presets = shared.list_groove_presets();
                    ui.label(egui::RichText::new("Preset").color(theme().text_dim).size(11.0));
                    ui.add(
                        egui::TextEdit::singleline(&mut self.groove_preset_name)
                            .desired_width(130.0)
                            .hint_text("nombre…"),
                    );
                    if ui.button("💾 Guardar")
                        .on_hover_text("Guardar el groove actual como preset (mismo nombre = reemplazar)")
                        .clicked()
                    {
                        if self.groove_preset_name.trim().is_empty() {
                            self.groove_preset_name = format!("Groove {}", presets.len() + 1);
                        }
                        match shared.save_groove_preset(&self.groove_preset_name) {
                            Ok(()) => {
                                self.groove_preset_selected = self.groove_preset_name.trim().to_string();
                                self.msg = format!("Preset guardado: {}", self.groove_preset_selected);
                            }
                            Err(e) => self.msg = e,
                        }
                    }
                    egui::ComboBox::from_id_source("gm_preset_combo")
                        .selected_text(if self.groove_preset_selected.is_empty() {
                            "elegir…".to_string()
                        } else {
                            self.groove_preset_selected.clone()
                        })
                        .width(150.0)
                        .show_ui(ui, |ui| {
                            for p in &presets {
                                ui.selectable_value(&mut self.groove_preset_selected, p.clone(), p.as_str());
                            }
                        });
                    if ui.button("📤 A Clip Launch")
                        .on_hover_text("Exportar el patrón Groove actual como MIDI a la escena seleccionada")
                        .clicked() {
                        let scene = shared.state.lock().unwrap_or_else(|e| e.into_inner()).selected_scene;
                        self.export_groove_to_clip_launch(shared, scene);
                    }
                    if ui.button("📂 Cargar").clicked() && !self.groove_preset_selected.is_empty() {
                        match shared.load_groove_preset(&self.groove_preset_selected) {
                            Ok(()) => self.msg = format!("Preset cargado: {}", self.groove_preset_selected),
                            Err(e) => self.msg = e,
                        }
                    }
                    if ui.button("🗑").on_hover_text("Borrar el preset elegido").clicked()
                        && !self.groove_preset_selected.is_empty()
                    {
                        match shared.delete_groove_preset(&self.groove_preset_selected) {
                            Ok(()) => {
                                self.msg = format!("Preset borrado: {}", self.groove_preset_selected);
                                self.groove_preset_selected.clear();
                            }
                            Err(e) => self.msg = e,
                        }
                    }
                    if ui.button("⬇ Exportar")
                        .on_hover_text("Escribir <nombre>.groovepreset en la carpeta actual")
                        .clicked()
                    {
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
                    if ui.button("⬆ Importar")
                        .on_hover_text("Leer <nombre>.groovepreset y guardarlo como preset")
                        .clicked()
                    {
                        let n = self.groove_preset_name.trim().to_string();
                        if n.is_empty() {
                            self.msg = "Escribe el nombre del archivo a importar (sin extensión).".into();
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

                    ui.horizontal(|ui| {
                        ui.label("Banco");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.groove_bank_name)
                                .desired_width(130.0)
                                .hint_text("nombre del banco"),
                        );
                        if ui.button("⬇ Exportar banco").clicked() {
                            let bank_name = if self.groove_bank_name.trim().is_empty() {
                                "groove-bank".to_string()
                            } else {
                                self.groove_bank_name.trim().to_string()
                            };
                            self.groove_bank_name = bank_name.clone();
                            let path = format!("{}.groovebank", bank_name.replace('/', "_"));
                            match shared.export_groove_bank(&path) {
                                Ok(()) => self.msg = format!("Banco exportado: {}", path),
                                Err(e) => self.msg = e,
                            }
                        }
                    });

                ui.collapsing("Explorar bancos .groovebank", |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Carpeta");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.groove_bank_dir)
                                .desired_width(260.0),
                        );
                        if ui.button("⟳ Buscar").clicked() {
                            let dir = std::path::PathBuf::from(self.groove_bank_dir.trim());
                            match std::fs::read_dir(&dir) {
                                Ok(entries) => {
                                    let mut files: Vec<std::path::PathBuf> = entries
                                        .flatten()
                                        .map(|entry| entry.path())
                                        .filter(|path| {
                                            path.is_file()
                                                && path.extension()
                                                    .and_then(|ext| ext.to_str())
                                                    .map(|ext| ext.eq_ignore_ascii_case("groovebank"))
                                                    .unwrap_or(false)
                                        })
                                        .collect();
                                    files.sort();
                                    self.groove_bank_files = files;
                                    if self.groove_bank_selected.as_ref()
                                        .map(|selected| !self.groove_bank_files.contains(selected))
                                        .unwrap_or(false)
                                    {
                                        self.groove_bank_selected = None;
                                    }
                                    self.msg = format!(
                                        "Encontrados {} bancos",
                                        self.groove_bank_files.len()
                                    );
                                }
                                Err(e) => {
                                    self.groove_bank_files.clear();
                                    self.groove_bank_selected = None;
                                    self.msg = format!("No se pudo leer la carpeta: {}", e);
                                }
                            }
                        }
                    });

                    ui.horizontal(|ui| {
                        ui.label("Filtro");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.groove_bank_filter)
                                .desired_width(180.0)
                                .hint_text("filtrar por nombre"),
                        );
                    });

                    let favorites = shared.list_groove_bank_favorites();
                    if !favorites.is_empty() {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new("Favoritos").color(theme().text_dim).size(10.0));
                            for favorite in &favorites {
                                let path = std::path::PathBuf::from(favorite);
                                let label = path.file_name()
                                    .and_then(|n| n.to_str())
                                    .unwrap_or(favorite);
                                if ui.small_button(format!("★ {}", label)).clicked() {
                                    self.groove_bank_selected = Some(path);
                                }
                            }
                        });
                    }

                    let recents = shared.list_recent_groove_banks();
                    if !recents.is_empty() {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new("Recientes").color(theme().text_dim).size(10.0));
                            for recent in &recents {
                                let path = std::path::PathBuf::from(recent);
                                let label = path.file_name()
                                    .and_then(|n| n.to_str())
                                    .unwrap_or(recent);
                                if ui.small_button(format!("↩ {}", label)).clicked() {
                                    self.groove_bank_selected = Some(path);
                                }
                            }
                        });
                    }

                    let filter = self.groove_bank_filter.to_lowercase();
                    let files = self.groove_bank_files.clone();
                    egui::ScrollArea::vertical()
                        .max_height(130.0)
                        .show(ui, |ui| {
                            let mut shown = 0usize;
                            for path in files {
                                let name = path.file_name()
                                    .and_then(|n| n.to_str())
                                    .unwrap_or("(nombre inválido)");
                                if !filter.is_empty()
                                    && !name.to_lowercase().contains(&filter)
                                {
                                    continue;
                                }
                                shown += 1;
                                let selected = self.groove_bank_selected.as_ref() == Some(&path);
                                let path_string = path.to_string_lossy().into_owned();
                                let is_favorite = favorites.iter().any(|entry| entry == &path_string);

                                ui.horizontal(|ui| {
                                    if ui.selectable_label(selected, name).clicked() {
                                        self.groove_bank_selected = Some(path.clone());
                                    }
                                    if ui.small_button(if is_favorite { "★" } else { "☆" })
                                        .on_hover_text("Alternar favorito")
                                        .clicked()
                                    {
                                        let now_favorite =
                                            shared.toggle_groove_bank_favorite(&path_string);
                                        self.msg = if now_favorite {
                                            format!("Favorito añadido: {}", name)
                                        } else {
                                            format!("Favorito quitado: {}", name)
                                        };
                                    }
                                });
                            }
                            if shown == 0 {
                                ui.label("No hay bancos que coincidan. Elige una carpeta y pulsa Buscar.");
                            }
                        });

                    if let Some(path) = self.groove_bank_selected.clone() {
                        ui.label(
                            egui::RichText::new(path.display().to_string())
                                .color(theme().text_dim)
                                .size(10.0),
                        );
                        if ui.button("Preparar importación…").clicked() {
                            self.groove_bank_import_pending = Some(path);
                        }
                    }

                    if let Some(path) = self.groove_bank_import_pending.clone() {
                        ui.separator();
                        ui.colored_label(
                            egui::Color32::YELLOW,
                            format!(
                                "Esto reemplazará los presets y slots actuales: {}",
                                path.file_name()
                                    .and_then(|n| n.to_str())
                                    .unwrap_or("banco seleccionado")
                            ),
                        );
                        ui.horizontal(|ui| {
                            if ui.button("Confirmar reemplazo").clicked() {
                                let path_text = path.to_string_lossy().into_owned();
                                match shared.import_groove_bank(&path_text) {
                                    Ok(()) => {
                                        let imported_name = {
                                            let state = shared.state
                                                .lock()
                                                .unwrap_or_else(|e| e.into_inner());
                                            state.groove_bank_name.clone()
                                        };
                                        if !imported_name.is_empty() {
                                            self.groove_bank_name = imported_name;
                                        }
                                        self.groove_bank_import_pending = None;
                                        self.msg = format!("Banco importado: {}", path_text);
                                    }
                                    Err(e) => {
                                        self.groove_bank_import_pending = None;
                                        self.msg = format!("No se importó el banco: {}", e);
                                    }
                                }
                            }
                            if ui.button("Cancelar").clicked() {
                                self.groove_bank_import_pending = None;
                            }
                        });
                    }
                });

                });
                // ── Quick slots del preset bank ──
                let (active_slot, slot_names) = {
                    let state = shared.state.lock().unwrap_or_else(|e| e.into_inner());
                    (
                        state.groove_preset_active.min(7),
                        state.groove_preset_slots.clone(),
                    )
                };
                let mut selected_slot = active_slot;

                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new("Slots rápidos").color(theme().text_dim).size(11.0));

                    for slot in 0..8 {
                        let label = match &slot_names[slot] {
                            Some(name) => format!("{} · {}", slot + 1, name),
                            None => format!("{} · vacío", slot + 1),
                        };
                        if ui
                            .selectable_label(selected_slot == slot, label)
                            .on_hover_text("Clic: solo selecciona. Usa «Guardar en slot» o «Cargar slot».")
                            .clicked()
                        {
                            selected_slot = slot;
                        }
                    }
                });

                if selected_slot != active_slot {
                    shared.select_groove_preset_slot(selected_slot);
                    self.groove_preset_selected =
                        slot_names[selected_slot].clone().unwrap_or_default();
                    if !self.groove_preset_selected.is_empty() {
                        self.groove_preset_name = self.groove_preset_selected.clone();
                    }
                }

                let active_name = slot_names[selected_slot]
                    .as_deref()
                    .unwrap_or("Sin asignar");
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        egui::RichText::new(format!(
                            "Slot activo: {} — {}",
                            selected_slot + 1,
                            active_name
                        ))
                        .color(theme().text_dim)
                        .size(11.0),
                    );

                    if ui.button("💾 Guardar en slot").clicked() {
                        let name = if self.groove_preset_name.trim().is_empty() {
                            format!("Groove {}", selected_slot + 1)
                        } else {
                            self.groove_preset_name.trim().to_string()
                        };

                        match shared.save_groove_preset_slot_named(selected_slot, &name) {
                            Ok(()) => {
                                self.groove_preset_name = name.clone();
                                self.groove_preset_selected = name.clone();
                                self.msg = format!(
                                    "Preset «{}» guardado en slot {}",
                                    name,
                                    selected_slot + 1
                                );
                            }
                            Err(e) => self.msg = e,
                        }
                    }

                    let slot_is_occupied = slot_names[selected_slot].is_some();
                    if ui.add_enabled(
                        slot_is_occupied,
                        egui::Button::new("📂 Cargar slot"),
                    ).clicked() {
                        match shared.load_groove_preset_slot(selected_slot) {
                            Ok(()) => {
                                if let Some(name) = &slot_names[selected_slot] {
                                    self.groove_preset_name = name.clone();
                                    self.groove_preset_selected = name.clone();
                                    self.msg = format!(
                                        "Preset «{}» cargado desde slot {}",
                                        name,
                                        selected_slot + 1
                                    );
                                }
                            }
                            Err(e) => self.msg = e,
                        }
                    }
                });

                ui.separator();

                // Submodo lógico para MK3/LEDs: 0 Pad, 1 Step, 2 Mixer, 3 Chords.
                let sub_mode_val: u8 = if self.groove_chords { 3 } else { match self.groove_tab {
                    GrooveScreenTab::Step => 1,
                    GrooveScreenTab::Main => match self.groove_main_focus {
                        GrooveMainFocus::Detail if self.groove_detail_tab == GrooveDetailTab::Params => 2,
                        _ => 0,
                    },
                }};
                shared.groove_sub_mode.store(sub_mode_val, std::sync::atomic::Ordering::Relaxed);
                shared.mk3_chords_mode.store(self.groove_chords, std::sync::atomic::Ordering::Relaxed);

                match self.groove_tab {
                    GrooveScreenTab::Main => {
                        self.groove_main_tab(ui, shared);
                    }
                    GrooveScreenTab::Step => {
                        self.inspector_focus = InspectorFocus::GrooveStep;
                        self.inspector_bus = None;
                        self.groove_step_tab(ui, shared);
                    }
                }
            });

        if let Some(r) = &resp {
            let rect = r.response.rect;
            self.groove_window_rect = rect;
            self.groove_window_hovered =
                r.response.hovered() || ctx.pointer_hover_pos().map(|p| rect.contains(p)).unwrap_or(false);
            let area_id = egui::Id::new("Groove Machine");
            let mem_rect = ctx.memory(|mem| mem.area_rect(area_id));
            if let Some(mr) = mem_rect {
                self.windows.groove_pos = Some(mr.min);
                // Persistir tamaño real siempre que no estemos en frames de fixed_size de apply.
                if !apply_layout || self.window_layout_apply_frames == 1 {
                    self.windows.groove_size = Some(mr.size());
                }
            }
        } else {
            self.groove_window_hovered = false;
            self.groove_window_rect = egui::Rect::NOTHING;
        }
        self.groove_help_window(ctx);
        // Al cerrar desde la «✕» de la ventana se restauran Clip Launch y Mixer.
        if open != was_open {
            self.set_groove_machine_visible(open, shared);
        } else {
            self.windows.groove_machine_visible = open;
        }
    }

    /// Clona los patrones usados por el clip Groove para que su edición no afecte a otros.
    /// Solo clona patrones que estén compartidos (referenciados fuera de este clip).
    pub(in crate::view) fn groove_make_clip_unique(&mut self, shared: &SessionShared, track: usize, scene: usize) {
        // detectar si hay patrones compartidos
        let shared_ids = {
            let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
            let Some(clip) = st.tracks.get(track).and_then(|tr| tr.clips.get(scene)).and_then(|c| c.as_ref()) else { return; };
            let Some(seq) = clip.groove_sequence.as_ref() else { return; };
            let mut needed: Vec<u64> = Vec::new();
            for b in &seq.blocks {
                let pid = b.pattern_id;
                let mut uses_outside: usize = 0;
                for (ti,tr) in st.tracks.iter().enumerate() {
                    for (si, slot) in tr.clips.iter().enumerate() {
                        let Some(c) = slot.as_ref() else { continue; };
                        let Some(gs) = c.groove_sequence.as_ref() else { continue; };
                        for bb in &gs.blocks {
                            if bb.pattern_id == pid {
                                if !(ti == track && si == scene) { uses_outside += 1; }
                            }
                        }
                    }
                }
                // también considerar si el mismo pattern aparece como "global" (bank) sin otra ref: conservador, clonar si hay cualquier uso fuera
                if uses_outside > 0 { needed.push(pid); }
            }
            needed.sort(); needed.dedup();
            needed
        };
        if shared_ids.is_empty() {
            self.msg = "Clip Groove: patrones ya son únicos".into();
            return;
        }
        self.history_push_now(shared);
        let mut changed = false;
        shared.edit(|st| {
            let Some(slot) = st.tracks.get_mut(track).and_then(|tr| tr.clips.get_mut(scene)) else { return; };
            let Some(clip) = slot.as_mut() else { return; };
            let Some(seq) = clip.groove_sequence.as_mut() else { return; };
            for block in seq.blocks.iter_mut() {
                if shared_ids.contains(&block.pattern_id) {
                    if let Some(new_id) = st.groove_pattern_bank.duplicate(block.pattern_id) {
                        block.pattern_id = new_id;
                        changed = true;
                    }
                }
            }
        });
        if changed {
            self.dirty = true;
            self.msg = "Clip Groove: patrones compartidos hechos únicos".into();
        }
    }

    pub(in crate::view) fn groove_track_color_picker(
        ui: &mut egui::Ui,
        shared: &Arc<SessionShared>,
    ) {
        let Some(ti) = shared.state.lock().ok().and_then(|st| {
            st.tracks
                .iter()
                .position(|tr| tr.name.eq_ignore_ascii_case("Groove"))
        }) else {
            return;
        };
        let track_color = shared
            .state
            .lock()
            .ok()
            .and_then(|st| st.tracks.get(ti).map(|tr| tr.color))
            .unwrap_or([200, 165, 80]);
        let palettes: [(&str, [[u8; 3]; 12]); 4] = [
            (
                "Clásica",
                [
                    [231, 76, 60],
                    [230, 126, 34],
                    [241, 196, 15],
                    [46, 204, 113],
                    [26, 188, 156],
                    [52, 152, 219],
                    [155, 89, 182],
                    [236, 100, 170],
                    [200, 165, 80],
                    [149, 165, 166],
                    [52, 73, 94],
                    [243, 156, 18],
                ],
            ),
            (
                "Pastel",
                [
                    [255, 173, 173],
                    [255, 214, 165],
                    [253, 255, 182],
                    [202, 255, 191],
                    [155, 246, 255],
                    [160, 196, 255],
                    [189, 178, 255],
                    [255, 198, 255],
                    [255, 223, 186],
                    [210, 245, 210],
                    [200, 220, 255],
                    [230, 200, 255],
                ],
            ),
            (
                "Oscura",
                [
                    [120, 40, 40],
                    [140, 80, 30],
                    [140, 120, 30],
                    [40, 110, 60],
                    [30, 100, 100],
                    [40, 80, 140],
                    [90, 50, 120],
                    [130, 50, 90],
                    [110, 90, 50],
                    [80, 90, 95],
                    [45, 55, 70],
                    [130, 85, 30],
                ],
            ),
            (
                "Neón",
                [
                    [255, 0, 80],
                    [255, 120, 0],
                    [255, 230, 0],
                    [0, 255, 120],
                    [0, 230, 255],
                    [0, 120, 255],
                    [140, 0, 255],
                    [255, 0, 200],
                    [180, 255, 0],
                    [0, 255, 200],
                    [255, 80, 180],
                    [255, 160, 60],
                ],
            ),
        ];
        let pal_id = egui::Id::new("groove_track_color_palette_idx");
        let mut pal_idx = ui.ctx().data(|d| d.get_temp::<usize>(pal_id)).unwrap_or(0);
        pal_idx = pal_idx.min(palettes.len() - 1);
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("Color pista")
                    .size(10.0)
                    .color(theme().text_dim),
            );
            egui::ComboBox::from_id_source("groove_track_color_palette_combo")
                .width(90.0)
                .selected_text(palettes[pal_idx].0)
                .show_ui(ui, |ui| {
                    for (i, (name, _)) in palettes.iter().enumerate() {
                        if ui.selectable_value(&mut pal_idx, i, *name).clicked() {
                            ui.ctx().data_mut(|d| d.insert_temp(pal_id, i));
                        }
                    }
                });
            if crate::icons::small_icon_button(ui, crate::icons::Icon::ChevronLeft, "Anterior")
                .clicked()
            {
                pal_idx = if pal_idx == 0 {
                    palettes.len() - 1
                } else {
                    pal_idx - 1
                };
                ui.ctx().data_mut(|d| d.insert_temp(pal_id, pal_idx));
            }
            if crate::icons::small_icon_button(ui, crate::icons::Icon::ChevronRight, "Siguiente")
                .clicked()
            {
                pal_idx = (pal_idx + 1) % palettes.len();
                ui.ctx().data_mut(|d| d.insert_temp(pal_id, pal_idx));
            }
        });
        let palette = palettes[pal_idx].1;
        let mut changed: Option<[u8; 3]> = None;
        for row in 0..2 {
            ui.horizontal(|ui| {
                ui.add_space(58.0);
                for col_i in 0..6 {
                    let col = palette[row * 6 + col_i];
                    let c32 = egui::Color32::from_rgb(col[0], col[1], col[2]);
                    let selected = col == track_color;
                    let (rect, resp) =
                        ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::click());
                    ui.painter().rect_filled(rect, 3.0, c32);
                    ui.painter().rect_stroke(
                        rect,
                        3.0,
                        egui::Stroke::new(
                            if selected { 2.0 } else { 1.0 },
                            if selected {
                                theme().accent_gold
                            } else {
                                theme().strip_border
                            },
                        ),
                    );
                    if resp.clicked() {
                        changed = Some(col);
                    }
                }
            });
        }
        if let Some(col) = changed {
            shared.edit(|st| {
                if let Some(tr) = st.tracks.get_mut(ti) {
                    tr.color = col;
                }
            });
        }
        ui.separator();
    }
}
