use super::*;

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
            ui.checkbox(&mut self.browser_favorites_only, "⭐");
        });

        let path_line = if let Some(p) = &self.windows.browser_pinned_path {
            format!("{}  [anclado: {}]", self.browser_path.display(), p)
        } else {
            self.browser_path.display().to_string()
        };
        ui.label(egui::RichText::new(path_line).color(T.text_dim).size(10.0));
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

                    // "⭐" por ahora filtra a carpetas/favoritos de groove bank no aplica aquí;
                    // se reserva para futura base de favoritos de archivos.
                    if self.browser_favorites_only {
                        // Sin base de favoritos de archivos todavía: mantener visible.
                    }

                    if path.is_dir() {
                        if ui.button(format!("📁 {}", name)).clicked() {
                            self.browser_path = path;
                        }
                    } else if is_midi_file(&path) {
                        let label = format!("🎼 {}", name);
                        let resp = ui
                            .dnd_drag_source(
                                egui::Id::new(("browser_midi", &path)),
                                BrowserFile(path.to_string_lossy().into_owned()),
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
                                    path: path.to_string_lossy().to_string(),
                                });
                            }
                        }
                    } else if is_audio_file(&path) {
                        let label = format!("🎵 {}", name);
                        let resp = ui
                            .dnd_drag_source(
                                egui::Id::new(("browser_audio", &path)),
                                BrowserFile(path.to_string_lossy().into_owned()),
                                move |ui| ui.button(label),
                            )
                            .inner;
                        if resp.clicked() {
                            let (track, scene) = {
                                let st = shared.state.lock().unwrap();
                                (st.selected_track, st.selected_scene)
                            };
                            let req = lanzadera_engine::shared::LoadRequest {
                                track,
                                scene,
                                path: path.to_string_lossy().to_string(),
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
                    }
                }
            });
    }
}
