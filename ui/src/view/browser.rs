use super::*;

/// Añade/quita una ruta de los favoritos persistentes del browser.
fn toggle_browser_favorite(path: &str) {
    lanzadera_core::config::update(|c| {
        if let Some(i) = c.browser_favorites.iter().position(|p| p == path) {
            c.browser_favorites.remove(i);
        } else {
            c.browser_favorites.push(path.to_string());
        }
    });
}

fn is_browser_favorite(path: &str) -> bool {
    lanzadera_core::config::get()
        .browser_favorites
        .iter()
        .any(|p| p == path)
}

fn plugin_fav_key(path: &str, id: &str) -> String {
    format!("plugin:{}|{}", path, id)
}

fn preset_format(path: Option<&str>) -> &'static str {
    match path {
        Some(p) if p.ends_with(".vst3") => "vst3",
        Some(p) if p.starts_with("lv2:") => "lv2",
        _ => "clap",
    }
}

impl SessionView {
    pub(super) fn browser_files_tab(&mut self, ui: &mut egui::Ui, shared: &Arc<SessionShared>) {
        ui.horizontal(|ui| {
            if ui.button("🏠").clicked() {
                self.browser_path =
                    std::path::PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/".into()));
            }
            if ui.button("⬆").clicked() {
                if let Some(parent) = self.browser_path.parent() {
                    self.browser_path = parent.to_path_buf();
                }
            }
            let cur = self.browser_path.to_string_lossy().to_string();
            let is_pinned = self.windows.browser_pinned_path.as_deref() == Some(cur.as_str());
            let pin_label = if is_pinned { "📌" } else { "📍" };
            let pin_tip = if is_pinned {
                "Desanclar ruta del browser (dejará de persistir en el proyecto)"
            } else {
                "Anclar ruta actual del browser (se guarda en el proyecto)"
            };
            if ui.button(pin_label).on_hover_text(pin_tip).clicked() {
                self.windows.browser_pinned_path = if is_pinned { None } else { Some(cur) };
                self.sync_window_layout_to_state(shared);
            }
            ui.add(
                egui::TextEdit::singleline(&mut self.browser_filter)
                    .desired_width(180.0)
                    .hint_text("filtrar archivos"),
            );
            ui.checkbox(&mut self.browser_favorites_only, "⭐")
                .on_hover_text("Mostrar solo archivos marcados como favoritos (las carpetas siguen visibles)");
        });

        let path_line = if let Some(p) = &self.windows.browser_pinned_path {
            format!("{}  [anclado: {}]", self.browser_path.display(), p)
        } else {
            self.browser_path.display().to_string()
        };
        ui.label(egui::RichText::new(path_line).color(theme().text_dim).size(10.0));

        // Atajo directo a los favoritos de archivos (persistentes en config).
        {
            let favs: Vec<String> = lanzadera_core::config::get()
                .browser_favorites
                .iter()
                .filter(|p| !p.starts_with("plugin:"))
                .cloned()
                .collect();
            if !favs.is_empty() {
                egui::CollapsingHeader::new(format!("⭐ Favoritos ({})", favs.len()))
                    .default_open(true)
                    .show(ui, |ui| {
                        for p in favs {
                            ui.horizontal(|ui| {
                                if ui.small_button("★").on_hover_text("Quitar de favoritos").clicked() {
                                    toggle_browser_favorite(&p);
                                }
                                let pb = std::path::PathBuf::from(&p);
                                if ui.small_button("📂").on_hover_text("Ir a la carpeta que contiene el favorito").clicked() {
                                    if let Some(parent) = pb.parent() {
                                        self.browser_path = parent.to_path_buf();
                                    }
                                }
                                ui.label(
                                    egui::RichText::new(trunc(&p, 62))
                                        .size(10.0)
                                        .color(theme().text_dim),
                                );
                            });
                        }
                    });
            }
        }
        ui.separator();

        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let Ok(entries) = std::fs::read_dir(&self.browser_path) else {
                    ui.label("No se pudo leer la carpeta.");
                    return;
                };

                let mut items: Vec<_> = entries.flatten().collect();
                items.sort_by_key(|e| (e.path().is_file(), e.file_name()));

                for entry in items {
                    let path = entry.path();
                    let name = entry.file_name().to_string_lossy().to_string();

                    if !self.browser_filter.is_empty()
                        && !name
                            .to_lowercase()
                            .contains(&self.browser_filter.to_lowercase())
                    {
                        continue;
                    }

                    let full_path = path.to_string_lossy().to_string();
                    let is_fav = is_browser_favorite(&full_path);
                    if self.browser_favorites_only && !path.is_dir() && !is_fav {
                        continue;
                    }

                    if path.is_dir() {
                        if ui.button(format!("📁 {}", name)).clicked() {
                            self.browser_path = path;
                        }
                    } else if is_midi_file(&path) {
                        ui.horizontal(|ui| {
                            let star = if is_fav { "★" } else { "☆" };
                            if ui.small_button(star).on_hover_text(if is_fav { "Quitar de favoritos" } else { "Añadir a favoritos" }).clicked() {
                                toggle_browser_favorite(&full_path);
                            }
                            let label = format!("🎼 {}", name);
                            let resp = ui
                                .dnd_drag_source(
                                    egui::Id::new(("browser_midi", &path)),
                                    BrowserFile(full_path.clone()),
                                    move |ui| ui.button(label),
                                )
                                .inner;
                            if resp.clicked() {
                                let (track, scene) = {
                                    let st = shared.state.lock().unwrap();
                                    (st.selected_track, st.selected_scene)
                                };
                                if let Ok(mut q) = shared.load_queue.lock() {
                                    q.push_back(lanzadera_engine::shared::LoadRequest {
                                        track,
                                        scene,
                                        path: full_path.clone(),
                                    });
                                }
                            }
                        });
                    } else if is_audio_file(&path) {
                        ui.horizontal(|ui| {
                            let star = if is_fav { "★" } else { "☆" };
                            if ui.small_button(star).on_hover_text(if is_fav { "Quitar de favoritos" } else { "Añadir a favoritos" }).clicked() {
                                toggle_browser_favorite(&full_path);
                            }
                            let label = format!("🎵 {}", name);
                            let resp = ui
                                .dnd_drag_source(
                                    egui::Id::new(("browser_audio", &path)),
                                    BrowserFile(full_path.clone()),
                                    move |ui| ui.button(label),
                                )
                                .inner;
                            self.groove_add_to_bank_menu(&resp, shared, &full_path);
                            if resp.clicked() {
                                let (track, scene) = {
                                    let st = shared.state.lock().unwrap();
                                    (st.selected_track, st.selected_scene)
                                };
                                let req = lanzadera_engine::shared::LoadRequest {
                                    track,
                                    scene,
                                    path: full_path.clone(),
                                };
                                if let Ok(mut q) = shared.load_queue.lock() {
                                    q.push_back(req);
                                }
                                shared
                                    .rescan
                                    .store(true, std::sync::atomic::Ordering::Relaxed);
                                self.msg = format!(
                                    "Cargando {} en Pista {} · Escena {}",
                                    name,
                                    track + 1,
                                    scene + 1
                                );
                            }
                        });
                    }
                }
            });
    }

    pub(super) fn browser_groove_tab(&mut self, ui: &mut egui::Ui, shared: &Arc<SessionShared>) {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                egui::RichText::new("Carpeta de samples (Groove)")
                    .size(11.0)
                    .color(theme().text_dim),
            );
            let lib = lanzadera_engine::caja_drums::library_state::shared();
            let (active_root, numbered, files_count, unclassified, loaded_total) = {
                let g = lib.lock().unwrap_or_else(|e| e.into_inner());
                (
                    g.root.clone(),
                    g.numbered,
                    g.files.len(),
                    g.unclassified().len(),
                    g.loaded.iter().sum::<usize>(),
                )
            };
            ui.label(
                egui::RichText::new(format!("Activa: {}", if active_root.is_empty() { "(default)" } else { &active_root }))
                    .size(10.0)
                    .color(theme().text_dim),
            );
            ui.separator();
            ui.label(
                egui::RichText::new(format!(
                    "{} archivos · {} cargadas · {} sin clasificar{}",
                    files_count,
                    loaded_total,
                    unclassified,
                    if numbered { " · modo 00..24" } else { "" }
                ))
                .size(10.0)
                .color(theme().text_dim),
            );
        });
        let active_root_now = {
            let lib = lanzadera_engine::caja_drums::library_state::shared();
            let g = lib.lock().unwrap_or_else(|e| e.into_inner());
            g.root.clone()
        };
        let project_root = shared
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .groove_samples_root
            .clone();
        if !project_root.trim().is_empty() && project_root != active_root_now {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    egui::RichText::new(format!("Ruta de samples del proyecto: {}", project_root))
                        .size(10.0)
                        .color(theme().accent_gold),
                );
                if ui
                    .small_button("Cargar ruta del proyecto")
                    .on_hover_text("Cambia la carpeta de samples a la guardada en este proyecto")
                    .clicked()
                {
                    let lib = lanzadera_engine::caja_drums::library_state::shared();
                    let mut g = lib.lock().unwrap_or_else(|e| e.into_inner());
                    g.set_root(&project_root);
                    g.request_rescan();
                    drop(g);
                    shared.edit(|st| st.groove_samples_root = project_root.clone());
                    self.dirty = true;
                    self.msg = format!("Groove: cargando ruta del proyecto {}", project_root);
                }
            });
        } else if project_root.trim().is_empty() {
            ui.label(
                egui::RichText::new("Proyecto sin ruta de samples guardada (usa la carpeta activa).")
                    .size(10.0)
                    .color(theme().text_dim),
            );
        }
        let recent_roots = {
            let lib = lanzadera_engine::caja_drums::library_state::shared();
            let g = lib.lock().unwrap_or_else(|e| e.into_inner());
            g.recent_roots.clone()
        };
        if !recent_roots.is_empty() {
            egui::CollapsingHeader::new("Historial de carpetas de samples")
                .default_open(false)
                .show(ui, |ui| {
                    let mut pick: Option<String> = None;
                    for r in &recent_roots {
                        let is_active = *r == active_root_now;
                        let label = if is_active {
                            format!("✓ {}", r)
                        } else {
                            r.clone()
                        };
                        if ui.selectable_label(is_active, label).clicked() && !is_active {
                            pick = Some(r.clone());
                        }
                    }
                    if let Some(path) = pick {
                        let lib = lanzadera_engine::caja_drums::library_state::shared();
                        let mut g = lib.lock().unwrap_or_else(|e| e.into_inner());
                        g.set_root(&path);
                        g.request_rescan();
                        drop(g);
                        shared.edit(|st| st.groove_samples_root = path.clone());
                        self.dirty = true;
                        self.msg = format!("Groove: cargando muestras desde {}", path);
                    }
                });
        }
        ui.horizontal_wrapped(|ui| {
            if ui.button("🏠").clicked() {
                self.browser_path =
                    std::path::PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/".into()));
            }
            if ui.button("⬆").clicked() {
                if let Some(parent) = self.browser_path.parent() {
                    self.browser_path = parent.to_path_buf();
                }
            }
            let is_active = {
                let lib = lanzadera_engine::caja_drums::library_state::shared();
                let g = lib.lock().unwrap_or_else(|e| e.into_inner());
                !g.root.is_empty() && std::path::PathBuf::from(&g.root) == self.browser_path
            };
            let btn = ui.add(egui::Button::new(if is_active {
                "✅ Carpeta activa"
            } else {
                "Usar esta carpeta para Groove"
            }));
            if btn
                .on_hover_text("Carga/recarga las muestras del Groove Machine desde esta carpeta")
                .clicked()
            {
                let path = self.browser_path.to_string_lossy().to_string();
                let lib = lanzadera_engine::caja_drums::library_state::shared();
                let mut g = lib.lock().unwrap_or_else(|e| e.into_inner());
                g.set_root(&path);
                g.request_rescan();
                drop(g);
                shared.edit(|st| st.groove_samples_root = path.clone());
                self.dirty = true;
                self.msg = format!("Groove: cargando muestras desde {}", path);
            }
            if ui
                .button("🔄 Re-escanear")
                .on_hover_text("Volver a escanear la carpeta activa")
                .clicked()
            {
                let lib = lanzadera_engine::caja_drums::library_state::shared();
                let mut g = lib.lock().unwrap_or_else(|e| e.into_inner());
                g.request_rescan();
                self.msg = "Groove: re-escaneando muestras…".into();
            }
            ui.add(
                egui::TextEdit::singleline(&mut self.browser_filter)
                    .desired_width(180.0)
                    .hint_text("filtrar"),
            );
            ui.checkbox(&mut self.browser_favorites_only, "⭐ solo favoritos");
        });

        let cur = self.browser_path.to_string_lossy().to_string();
        ui.label(egui::RichText::new(cur).color(theme().text_dim).size(10.0));
        ui.separator();
        ui.label(
            egui::RichText::new("Navega a una carpeta y pulsa \"Usar esta carpeta para Groove\". Se aceptan WAV/FLAC/OGG/MP3/AIFF; se clasifican por nombre (kick, snare, etc.) o por subcarpetas 00..24. Kick/Snare/Hat acc. reutilizan las mismas muestras en otro orden. Doble clic en audio: asignar al pad seleccionado. Clic derecho: agregar al banco del pad.")
                .size(10.0)
                .color(theme().text_dim),
        );
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.browser_show_all, "Listar muestras sin categoría");
        });
        if self.browser_show_all {
            let lib = lanzadera_engine::caja_drums::library_state::shared();
            let mut g = lib.lock().unwrap_or_else(|e| e.into_inner());
            let total_unclass = g.unclassified().len();
            egui::CollapsingHeader::new(format!("Muestras sin categoría ({})", total_unclass))
                .default_open(true)
                .show(ui, |ui| {
                    let mut action: Option<(String, usize)> = None;
                    egui::ScrollArea::vertical().max_height(180.0).id_source("groove_browser_unclass").show_rows(ui, 22.0, total_unclass, |ui, range| {
                        for i in range {
                            let rel = g.unclassified()[i].clone();
                            let name = std::path::Path::new(&rel).file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| rel.clone());
                            ui.horizontal(|ui| {
                                let resp = ui.add(egui::Label::new(egui::RichText::new(trunc(&name, 28)).size(10.0)).sense(egui::Sense::click()));
                                if resp.clicked() {
                                    let root = g.root.clone();
                                    let pth = std::path::Path::new(&rel);
                                    let full = if pth.is_absolute() { pth.to_path_buf() } else { std::path::PathBuf::from(&root).join(&rel) };
                                    let ap = full.to_string_lossy().to_string();
                                    std::thread::spawn(move || {
                                        let _ = std::process::Command::new("paplay").arg(&ap).status()
                                            .or_else(|_| std::process::Command::new("aplay").arg("-q").arg(&ap).status())
                                            .or_else(|_| std::process::Command::new("ffplay").args(["-nodisp","-autoexit","-loglevel","quiet", &ap]).status());
                                    });
                                }
                                resp.on_hover_text(&rel);
                                egui::ComboBox::from_id_source(("gm_browser_assign", i))
                                    .selected_text("pad ▾")
                                    .width(84.0)
                                    .show_ui(ui, |ui| {
                                        for p in 0..16 {
                                            let lbl = format!("{} {}", p + 1, groove_pad_name(p));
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
            ui.separator();
        }
        ui.add_space(4.0);

        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .id_source("groove_browser_files")
            .show(ui, |ui| {
                let Ok(entries) = std::fs::read_dir(&self.browser_path) else {
                    ui.label("No se pudo leer la carpeta.");
                    return;
                };

                let mut items: Vec<_> = entries.flatten().collect();
                items.sort_by_key(|e| (e.path().is_file(), e.file_name()));

                for entry in items {
                    let path = entry.path();
                    let name = entry.file_name().to_string_lossy().to_string();
                    if !self.browser_filter.is_empty()
                        && !name
                            .to_lowercase()
                            .contains(&self.browser_filter.to_lowercase())
                    {
                        continue;
                    }
                    if path.is_dir() {
                        if ui.button(format!("📁 {}", name)).clicked() {
                            self.browser_path = path;
                        }
                    } else if is_audio_file(&path) {
                        let full = path.to_string_lossy().to_string();
                        let is_fav = is_browser_favorite(&full);
                        if self.browser_favorites_only && !is_fav {
                            continue;
                        }
                        ui.horizontal(|ui| {
                            let star = if is_fav { "★" } else { "☆" };
                            if ui.small_button(star).on_hover_text(if is_fav { "Quitar de favoritos" } else { "Añadir a favoritos" }).clicked() {
                                toggle_browser_favorite(&full);
                            }
                            if ui.small_button("▶").on_hover_text("Preescuchar muestra").clicked() {
                                let p = full.clone();
                                std::thread::spawn(move || {
                                    let _ = std::process::Command::new("paplay").arg(&p).status()
                                        .or_else(|_| std::process::Command::new("aplay").arg("-q").arg(&p).status())
                                        .or_else(|_| std::process::Command::new("ffplay").args(["-nodisp","-autoexit","-loglevel","quiet", &p]).status());
                                });
                            }
                            let label = format!("🎵 {}", name);
                            let resp = ui
                                .dnd_drag_source(
                                    egui::Id::new(("browser_groove_audio", &path)),
                                    BrowserFile(full.clone()),
                                    move |ui| ui.add(egui::Label::new(egui::RichText::new(label).size(11.0).color(theme().text_dim)).sense(egui::Sense::click_and_drag())),
                                )
                                .inner;
                            self.groove_add_to_bank_menu(&resp, shared, &full);
                            if resp.double_clicked() {
                                let pad = self.groove_sel_pad.min(24);
                                let lib = lanzadera_engine::caja_drums::library_state::shared();
                                let root = lib.lock().unwrap_or_else(|e| e.into_inner()).root.clone();
                                let inside = std::path::Path::new(&full)
                                    .strip_prefix(&root)
                                    .ok()
                                    .filter(|_| !root.is_empty())
                                    .map(|p| p.to_string_lossy().to_string());
                                self.history_push_now(shared);
                                if let Some(rel) = inside {
                                    let replaced = shared
                                        .state
                                        .lock()
                                        .unwrap_or_else(|e| e.into_inner())
                                        .groove_pad_samples
                                        .iter()
                                        .any(|m| m.pad == pad && m.replace);
                                    if replaced {
                                        shared.reset_pad_samples(pad);
                                    }
                                    shared.set_manual_pin(pad, Some(rel.clone()));
                                    let mut g = lib.lock().unwrap_or_else(|e| e.into_inner());
                                    g.assign_to_pad(&rel, pad);
                                    let cell = g.lib.cells.get(pad).cloned().unwrap_or_default();
                                    let idx = cell.iter().position(|r| r == &rel).unwrap_or(0);
                                    g.set_pin(pad, Some((idx, rel.clone())));
                                    g.dirty = true;
                                    g.save();
                                    g.request_rescan();
                                } else {
                                    // Fuera de la carpeta activa: se guarda en el proyecto.
                                    let _ = shared.add_pad_sample(pad, &full);
                                    shared.set_manual_pin(pad, Some(full.clone()));
                                }
                                self.dirty = true;
                                self.msg = format!("Groove: muestra asignada al pad {}", pad + 1);
                            }
                        });
                    }
                }
            });
    }

    pub(super) fn browser_rescan(&mut self) {
        if self.scan_rx.is_some() {
            return;
        }
        let mode = self.browser_mode;
        let (tx, rx) = std::sync::mpsc::channel();
        self.scan_rx = Some(rx);
        std::thread::spawn(move || {
            let mut kinds = std::collections::HashMap::new();
            let list: Vec<(String, String, String)> = match mode {
                BrowserMode::Clap => lanzadera_engine::clap_scan_kinds()
                    .into_iter()
                    .map(|(r, k)| {
                        kinds.insert((r.0.clone(), r.1.clone()), k);
                        r
                    })
                    .collect(),
                // VST3: el id de CLAP no aplica; (path, "", nombre).
                BrowserMode::Vst3 => lanzadera_engine::vst3_scan_kinds()
                    .into_iter()
                    .map(|((p, n), k)| {
                        kinds.insert((p.clone(), String::new()), k);
                        (p, String::new(), n)
                    })
                    .collect(),
                BrowserMode::Lv2 => lanzadera_engine::lv2_scan_kinds()
                    .into_iter()
                    .map(|(r, k)| {
                        kinds.insert((r.0.clone(), r.1.clone()), k);
                        r
                    })
                    .collect(),
            };
            let _ = tx.send((mode, list, kinds));
        });
    }

    pub(super) fn poll_scan(&mut self) {
        let Some(rx) = &self.scan_rx else { return };
        match rx.try_recv() {
            Ok((mode, list, kinds)) => {
                self.scan_rx = None;
                if mode == self.browser_mode {
                    self.browser_kinds = kinds;
                    self.browser_list = Some(list);
                } else {
                    // Cambió de pestaña mientras escaneaba: se vuelve a escanear la actual.
                    self.browser_list = None;
                }
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.scan_rx = None;
                self.browser_list = Some(Vec::new());
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                if let Some(c) = &self.ctx_cache {
                    c.request_repaint_after(std::time::Duration::from_millis(100));
                }
            }
        }
    }

    pub(super) fn browser_plugins_tab(
        &mut self,
        ui: &mut egui::Ui,
        shared: &Arc<SessionShared>,
        target: BrowserTarget,
    ) {
        use lanzadera_core::PluginKind;
        self.browser_target = target;
        let want = match target {
            BrowserTarget::Instrument => PluginKind::Instrument,
            BrowserTarget::NoteFx => PluginKind::NoteFx,
            BrowserTarget::Fx | BrowserTarget::MasterFx | BrowserTarget::GrooveFx => PluginKind::Fx,
        };
        let t = { shared.state.lock().unwrap().selected_track };
        let mut chosen: Option<(String, String)> = None;

        if self.browser_list.is_none() && self.scan_rx.is_none() {
            self.browser_rescan();
        }

        let destino = match target {
            BrowserTarget::MasterFx => "Master".to_string(),
            BrowserTarget::GrooveFx => "Groove".to_string(),
            _ => format!("Pista {}", t + 1),
        };
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new(format!("Destino: {}", destino)).color(theme().text_dim));
            if lanzadera_engine::CLAP_ENABLED
                && ui
                    .selectable_label(self.browser_mode == BrowserMode::Clap, "CLAP")
                    .clicked()
            {
                self.browser_mode = BrowserMode::Clap;
                self.browser_list = None;
            }
            if lanzadera_engine::VST3_ENABLED
                && ui
                    .selectable_label(self.browser_mode == BrowserMode::Vst3, "VST3")
                    .clicked()
            {
                self.browser_mode = BrowserMode::Vst3;
                self.browser_list = None;
            }
            if lanzadera_engine::LV2_ENABLED
                && ui
                    .selectable_label(self.browser_mode == BrowserMode::Lv2, "LV2")
                    .clicked()
            {
                self.browser_mode = BrowserMode::Lv2;
                self.browser_list = None;
            }
            ui.checkbox(&mut self.browser_show_all, "Mostrar todos");
            ui.checkbox(&mut self.browser_favorites_only, "⭐ solo favoritos");
            if crate::icons::small_icon_button(
                ui,
                crate::icons::Icon::Refresh,
                "Re-escanear plugins (caché incremental)",
            )
            .clicked()
            {
                self.browser_list = None;
                lanzadera_engine::plugin_scan_start();
            }
            if ui
                .button("Forzar")
                .on_hover_text("Forzar reescaneo completo (limpia caché)")
                .clicked()
            {
                lanzadera_engine::plugin_scan_clear_cache();
                self.browser_list = None;
                lanzadera_engine::plugin_scan_start();
            }
            if ui
                .button("Limpiar blacklist")
                .on_hover_text("Quita plugins de la lista negra de escaneo")
                .clicked()
            {
                lanzadera_engine::plugin_scan_clear_blacklist();
                self.browser_list = None;
            }
            let scan = lanzadera_engine::plugin_scan_snapshot();
            if scan.scanning {
                ui.label(
                    egui::RichText::new("escaneando...")
                        .size(10.0)
                        .color(theme().text_dim),
                );
            }
        });
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.browser_plugin_filter)
                    .desired_width(220.0)
                    .hint_text("buscar plugin por nombre o ruta"),
            );
            if crate::icons::small_icon_button(ui, crate::icons::Icon::Close, "Limpiar filtro")
                .clicked()
            {
                self.browser_plugin_filter.clear();
            }
        });

        // Presets de plugin (estado)
        ui.horizontal_wrapped(|ui| {
            ui.label(
                egui::RichText::new("Preset plugin:")
                    .size(10.0)
                    .color(theme().text_dim),
            );
            let (fmt, plugin_id, kind, slot_index, target_track) = {
                let st = shared.state.lock().unwrap();
                if matches!(target, BrowserTarget::GrooveFx) {
                    (
                        "clap".to_string(),
                        st.groove_fx_chain
                            .last()
                            .and_then(|s| s.id.clone())
                            .unwrap_or_default(),
                        2u8,
                        st.groove_fx_chain.len().saturating_sub(1),
                        lanzadera_core::MAX_TRACKS + 1,
                    )
                } else if matches!(target, BrowserTarget::MasterFx) {
                    let mst = &st.master_fx_chain;
                    let sl = mst.last();
                    let fmt = preset_format(sl.map(|s| s.path.as_str()));
                    (
                        fmt.to_string(),
                        sl.and_then(|s| s.id.clone()).unwrap_or_default(),
                        2u8,
                        mst.len().saturating_sub(1),
                        lanzadera_core::MAX_TRACKS,
                    )
                } else if let Some(tr) = st.tracks.get(t) {
                    match target {
                        BrowserTarget::Instrument => {
                            let fmt = preset_format(tr.plugin_path.as_deref());
                            (
                                fmt.to_string(),
                                tr.plugin_id.clone().unwrap_or_default(),
                                0u8,
                                0usize,
                                t,
                            )
                        }
                        BrowserTarget::NoteFx => {
                            let sl = tr.note_fx_chain.last();
                            let fmt = preset_format(sl.map(|s| s.path.as_str()));
                            (
                                fmt.to_string(),
                                sl.and_then(|s| s.id.clone()).unwrap_or_default(),
                                1u8,
                                tr.note_fx_chain.len().saturating_sub(1),
                                t,
                            )
                        }
                        BrowserTarget::Fx => {
                            let sl = tr.fx_chain.last();
                            let fmt = preset_format(sl.map(|s| s.path.as_str()));
                            (
                                fmt.to_string(),
                                sl.and_then(|s| s.id.clone()).unwrap_or_default(),
                                2u8,
                                tr.fx_chain.len().saturating_sub(1),
                                t,
                            )
                        }
                        _ => ("clap".to_string(), String::new(), 0u8, 0usize, t),
                    }
                } else {
                    ("clap".to_string(), String::new(), 0u8, 0usize, t)
                }
            };
            let preset_name_id = ui.id().with(("plugin_preset_name", t, kind, slot_index));
            let mut pname: String = ui
                .ctx()
                .data_mut(|d| d.get_temp::<String>(preset_name_id).unwrap_or_default());
            ui.add(
                egui::TextEdit::singleline(&mut pname)
                    .desired_width(120.0)
                    .hint_text("nombre preset"),
            );
            ui.ctx()
                .data_mut(|d| d.insert_temp(preset_name_id, pname.clone()));
            let can = !plugin_id.is_empty();
            if ui
                .add_enabled(can, egui::Button::new("Capturar estado"))
                .on_hover_text("Captura estado actual del plugin (on-demand)")
                .clicked()
            {
                lanzadera_engine::state_ctl::request_capture();
            }
            if ui
                .add_enabled(can, egui::Button::new("Guardar preset"))
                .on_hover_text("Guarda el último estado capturado como preset")
                .clicked()
            {
                let state_b64 = {
                    let st = shared.state.lock().unwrap();
                    if matches!(target, BrowserTarget::MasterFx) {
                        st.master_fx_chain
                            .get(slot_index)
                            .and_then(|s| s.state.clone())
                    } else if matches!(target, BrowserTarget::GrooveFx) {
                        st.groove_fx_chain
                            .get(slot_index)
                            .and_then(|s| s.state.clone())
                    } else if let Some(tr) = st.tracks.get(t) {
                        match kind {
                            0 => tr.plugin_state.clone(),
                            1 => tr
                                .note_fx_chain
                                .get(slot_index)
                                .and_then(|s| s.state.clone()),
                            _ => tr.fx_chain.get(slot_index).and_then(|s| s.state.clone()),
                        }
                    } else {
                        None
                    }
                };
                if let Some(state_b64) = state_b64 {
                    let name = if pname.trim().is_empty() {
                        "preset".to_string()
                    } else {
                        pname.trim().to_string()
                    };
                    let _ =
                        lanzadera_engine::plugin_preset_save(&fmt, &plugin_id, &name, &state_b64);
                } else {
                    lanzadera_engine::state_ctl::request_capture();
                }
            }
            if can {
                let presets = lanzadera_engine::plugin_preset_list(&fmt, &plugin_id);
                let sel_id = ui.id().with(("plugin_preset_sel", t, kind, slot_index));
                let mut sel: String = ui
                    .ctx()
                    .data_mut(|d| d.get_temp::<String>(sel_id).unwrap_or_default());
                egui::ComboBox::from_id_source(sel_id.with("combo"))
                    .selected_text(if sel.is_empty() {
                        "(preset)".to_string()
                    } else {
                        sel.clone()
                    })
                    .show_ui(ui, |ui| {
                        for p in &presets {
                            ui.selectable_value(&mut sel, p.name.clone(), &p.name);
                        }
                    });
                ui.ctx().data_mut(|d| d.insert_temp(sel_id, sel.clone()));
                if ui
                    .add_enabled(!sel.is_empty(), egui::Button::new("Cargar preset"))
                    .clicked()
                {
                    if let Some(p) = presets.into_iter().find(|p| p.name == sel) {
                        shared.edit(|st| {
                            if matches!(target, BrowserTarget::MasterFx) {
                                if let Some(sl) = st.master_fx_chain.get_mut(slot_index) {
                                    sl.state = Some(p.state_b64.clone());
                                }
                            } else if matches!(target, BrowserTarget::GrooveFx) {
                                if let Some(sl) = st.groove_fx_chain.get_mut(slot_index) {
                                    sl.state = Some(p.state_b64.clone());
                                }
                            } else if let Some(tr) = st.tracks.get_mut(t) {
                                match kind {
                                    0 => tr.plugin_state = Some(p.state_b64.clone()),
                                    1 => {
                                        if let Some(sl) = tr.note_fx_chain.get_mut(slot_index) {
                                            sl.state = Some(p.state_b64.clone());
                                        }
                                    }
                                    _ => {
                                        if let Some(sl) = tr.fx_chain.get_mut(slot_index) {
                                            sl.state = Some(p.state_b64.clone());
                                        }
                                    }
                                }
                            }
                        });
                        lanzadera_engine::plugin_preset_queue_apply(
                            target_track,
                            kind,
                            slot_index,
                            p.state_b64.clone(),
                        );
                    }
                }
            }
        });

        ui.separator();

        // Instrumento nativo integrado (sin plugin externo).
        if matches!(target, BrowserTarget::Instrument) {
            let is_rhodes = {
                let st = shared.state.lock().unwrap();
                st.tracks
                    .get(t)
                    .map(|tr| lanzadera_core::is_native_sampler_path(tr.plugin_path.as_deref()))
                    .unwrap_or(false)
            };
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new("Nativos")
                        .size(10.0)
                        .color(theme().text_dim),
                );
            });
            let resp = ui
                .selectable_label(is_rhodes, "🎹  Rhodes Sampler (nativo)")
                .on_hover_text("Sampler de piano integrado. Carga una carpeta de muestras y toca sin plugins externos.");
            if resp.clicked() {
                chosen = Some((
                    lanzadera_core::NATIVE_SAMPLER_PATH.to_string(),
                    "Rhodes Sampler".to_string(),
                ));
            }
            ui.add_space(4.0);
            ui.separator();
        }

        // Plugins favoritos (persistentes, accessibles desde cualquier pestaña del browser).
        {
            let favs: Vec<String> = lanzadera_core::config::get()
                .browser_favorites
                .iter()
                .filter(|p| p.starts_with("plugin:"))
                .cloned()
                .collect();
            if !favs.is_empty() {
                egui::CollapsingHeader::new(format!("⭐ Plugins favoritos ({})", favs.len()))
                    .default_open(true)
                    .show(ui, |ui| {
                        for key in favs {
                            let Some(rest) = key.strip_prefix("plugin:") else { continue };
                            let Some((p, i)) = rest.split_once('|') else { continue };
                            let label = self
                                .browser_list
                                .as_ref()
                                .and_then(|l| l.iter().find(|(bp, bi, _)| bp == p && bi == i))
                                .map(|(_, _, n)| n.clone())
                                .unwrap_or_else(|| if i.is_empty() { p.to_string() } else { i.to_string() });
                            ui.horizontal(|ui| {
                                if ui.small_button("★").on_hover_text("Quitar de favoritos").clicked() {
                                    toggle_browser_favorite(&key);
                                }
                                if ui.small_button("+").on_hover_text("Cargar plugin favorito en el destino actual").clicked() {
                                    chosen = Some((p.to_string(), i.to_string()));
                                }
                                ui.label(egui::RichText::new(trunc(&label, 44)).size(10.0));
                            });
                        }
                    });
            }
        }

        if self.scan_rx.is_some() && self.browser_list.is_none() {
            ui.label("Escaneando plugins…");
            if let Some(c) = &self.ctx_cache {
                c.request_repaint_after(std::time::Duration::from_millis(120));
            }
        }
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let Some(list) = &self.browser_list else {
                    return;
                };
                if list.is_empty() {
                    ui.label(match self.browser_mode {
                        BrowserMode::Clap => "Sin plugins CLAP encontrados.",
                        BrowserMode::Vst3 => "Sin plugins VST3 encontrados.",
                        BrowserMode::Lv2 => "Sin plugins LV2 encontrados.",
                    });
                    return;
                }
                let filter = self.browser_plugin_filter.to_lowercase();
                let mut shown = 0usize;
                for (path, id, name) in list {
                    let kind = self
                        .browser_kinds
                        .get(&(path.clone(), id.clone()))
                        .copied()
                        .unwrap_or(PluginKind::Unknown);
                    if !(self.browser_show_all || kind == want || kind == PluginKind::Unknown) {
                        continue;
                    }
                    if !filter.is_empty() {
                        let hay = format!("{} {}", name, path).to_lowercase();
                        if !hay.contains(&filter) {
                            continue;
                        }
                    }
                    let fav_key = plugin_fav_key(path, id);
                    let is_fav = is_browser_favorite(&fav_key);
                    if self.browser_favorites_only && !is_fav {
                        continue;
                    }
                    shown += 1;
                    ui.horizontal(|ui| {
                        let star = if is_fav { "★" } else { "☆" };
                        if ui
                            .small_button(star)
                            .on_hover_text(if is_fav {
                                "Quitar plugin de favoritos"
                            } else {
                                "Añadir plugin a favoritos"
                            })
                            .clicked()
                        {
                            toggle_browser_favorite(&fav_key);
                        }
                        // Arrastrable: soltar en pista (mixer/clip grid) para cargar.
                        let drag_id = egui::Id::new(("browser_plugin_drag", path, id, target as u8));
                        ui.dnd_drag_source(drag_id, BrowserPlugin { path: path.clone(), id: id.clone(), name: name.clone(), target }, |ui| {
                            ui.label("☰").on_hover_text("Arrastra a una pista (clip launch o mixer) para cargar");
                        });
                        if ui.button("+").clicked() {
                            chosen = Some((path.clone(), id.clone()));
                        }
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                ui.label(egui::RichText::new(name).strong());
                                ui.label(
                                    egui::RichText::new(kind.label())
                                        .size(9.0)
                                        .color(theme().accent_gold),
                                );
                            });
                            ui.label(
                                egui::RichText::new(trunc(path, 56))
                                    .size(9.0)
                                    .color(theme().text_dim),
                            );
                        });
                    });
                }
                if shown == 0 {
                    ui.label(
                        egui::RichText::new("Sin resultados para el filtro/tipo actual.")
                            .color(theme().text_dim),
                    );
                }
            });

        if let Some((path, id)) = chosen {
            match target {
                BrowserTarget::Instrument => {
                    shared.set_plugin(t, Some(path), Some(id));
                    self.msg = "Cargando plugin (reiniciando audio)…".into();
                }
                BrowserTarget::NoteFx => {
                    let has_instr = shared
                        .state
                        .lock()
                        .unwrap()
                        .tracks
                        .get(t)
                        .map(|tr| tr.plugin_path.is_some())
                        .unwrap_or(false);
                    shared.set_note_fx(t, Some(path), Some(id));
                    self.msg = if has_instr {
                        format!("Cargando Note FX en Pista {} (reiniciando audio)…", t + 1)
                    } else {
                        format!(
                            "Pista {} sin instrumento: Note FX se aplicará al cargar uno",
                            t + 1
                        )
                    };
                }
                BrowserTarget::Fx => {
                    shared.set_fx(t, Some(path), Some(id));
                    self.msg = format!("Cargando FX en Pista {} (reiniciando audio)…", t + 1);
                }
                BrowserTarget::MasterFx => {
                    shared.set_bus_fx(false, Some(path), Some(id));
                    self.msg = "Cargando FX en Master (reiniciando audio)…".into();
                }
                BrowserTarget::GrooveFx => {
                    shared.set_bus_fx(true, Some(path), Some(id));
                    self.msg = "Cargando FX en Groove (reiniciando audio)…".into();
                }
            }
            self.browser_list = None;
        }
    }
}
