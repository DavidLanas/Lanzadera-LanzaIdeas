use super::*;

impl SessionView {
    pub(super) fn prefs_window(&mut self, ctx: &egui::Context) {
        if !self.prefs_open {
            return;
        }
        let mut open = true;
        egui::Window::new("Preferencias")
            .open(&mut open)
            .default_size([580.0, 440.0])
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.prefs_tab, PrefsTab::Plugins, "Plugins");
                    ui.selectable_value(&mut self.prefs_tab, PrefsTab::Midi, "Controladores MIDI");
                    ui.selectable_value(&mut self.prefs_tab, PrefsTab::Audio, "Audio");
                    ui.selectable_value(&mut self.prefs_tab, PrefsTab::Apariencia, "Apariencia");
                });
                ui.separator();
                match self.prefs_tab {
                    PrefsTab::Plugins => self.prefs_plugins(ui),
                    PrefsTab::Midi => self.prefs_midi(ui, ctx),
                    PrefsTab::Audio => self.prefs_audio(ui),
                    PrefsTab::Apariencia => self.prefs_look(ui, ctx),
                }
            });
        self.prefs_open = open;
    }

    pub(super) fn prefs_plugins(&mut self, ui: &mut egui::Ui) {
        fn dirs_text(v: &[std::path::PathBuf]) -> String {
            v.iter()
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>()
                .join("  ·  ")
        }
        let mut cfg = lanzadera_core::config::get();
        let mut changed = false;
        changed |= ui
            .checkbox(
                &mut cfg.use_default_plugin_paths,
                "Buscar también en las carpetas estándar del sistema",
            )
            .changed();
        if cfg.use_default_plugin_paths {
            ui.label(
                egui::RichText::new(format!(
                    "CLAP: {}",
                    dirs_text(&lanzadera_engine::clap_standard_dirs())
                ))
                .size(10.0)
                .color(T.text_dim),
            );
            ui.label(
                egui::RichText::new(format!(
                    "VST3: {}",
                    dirs_text(&lanzadera_engine::vst3_standard_dirs())
                ))
                .size(10.0)
                .color(T.text_dim),
            );
        }
        for (fmt, title) in [
            (BrowserMode::Clap, "Carpetas CLAP añadidas"),
            (BrowserMode::Vst3, "Carpetas VST3 añadidas"),
        ] {
            ui.add_space(8.0);
            ui.label(egui::RichText::new(title).strong());
            let list = if fmt == BrowserMode::Clap {
                &mut cfg.clap_paths
            } else {
                &mut cfg.vst3_paths
            };
            let mut remove: Option<usize> = None;
            if list.is_empty() {
                ui.label(egui::RichText::new("(ninguna)").color(T.text_dim));
            }
            for (i, p) in list.iter().enumerate() {
                ui.horizontal(|ui| {
                    if ui
                        .small_button("✕")
                        .on_hover_text("Quitar carpeta")
                        .clicked()
                    {
                        remove = Some(i);
                    }
                    if std::path::Path::new(p).is_dir() {
                        ui.label(p.as_str());
                    } else {
                        ui.label(
                            egui::RichText::new(format!("{} (no existe)", p))
                                .color(egui::Color32::from_rgb(232, 100, 100)),
                        );
                    }
                });
            }
            if let Some(i) = remove {
                list.remove(i);
                changed = true;
            }
            if ui.button("+ Añadir carpeta…").clicked() {
                self.spawn_folder_dialog(fmt);
            }
        }
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if ui
                .button("Restaurar por defecto")
                .on_hover_text("Quita las carpetas añadidas y vuelve a las estándar")
                .clicked()
            {
                cfg.use_default_plugin_paths = true;
                cfg.clap_paths.clear();
                cfg.vst3_paths.clear();
                changed = true;
            }
            if ui.button("⟳ Re-escanear plugins").clicked() {
                self.browser_list = None;
            }
            if self.scan_rx.is_some() {
                ui.label("Escaneando…");
            }
        });
        if changed {
            lanzadera_core::config::update(|c| {
                c.use_default_plugin_paths = cfg.use_default_plugin_paths;
                c.clap_paths = cfg.clap_paths.clone();
                c.vst3_paths = cfg.vst3_paths.clone();
            });
            self.browser_list = None; // la lista se vuelve a escanear con las carpetas nuevas
        }
    }

    pub(super) fn prefs_midi(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        use lanzadera_engine::midi_ctl::{self, MidiProfile, MidiRequest};
        // Mientras esta pestaña está abierta se vuelve a listar cada 2 s (enchufar y ver).
        if self.now - self.midi_last_poll > 2.0 {
            self.midi_last_poll = self.now;
            midi_ctl::request(MidiRequest::Rescan);
        }
        ctx.request_repaint_after(std::time::Duration::from_secs(2));
        ui.horizontal(|ui| {
            if ui.button("🔍 Buscar controladores").clicked() {
                self.midi_last_poll = self.now;
                midi_ctl::request(MidiRequest::Rescan);
            }
            ui.label(
                egui::RichText::new("Conecta un teclado o pads y pulsa Buscar")
                    .size(10.0)
                    .color(T.text_dim),
            );
        });
        let st = midi_ctl::status();
        ui.add_space(6.0);
        if st.ports.is_empty() {
            ui.label(
                egui::RichText::new("No se detectaron puertos MIDI de entrada.").color(T.text_dim),
            );
        }
        let auto = lanzadera_core::config::get().midi_auto;
        for port in &st.ports {
            let lower = port.to_lowercase();
            let conn = st
                .connected
                .iter()
                .find(|(prof, p)| {
                    p == port || (*prof == MidiProfile::KeyLab && lower.contains("keylab"))
                })
                .map(|(prof, _)| *prof);
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(port).strong());
                match conn {
                    Some(prof) => {
                        ui.label(
                            egui::RichText::new(format!("● {}", prof.label())).color(T.accent),
                        );
                        if ui.small_button("Desconectar").clicked() {
                            midi_ctl::request(MidiRequest::Disconnect {
                                profile: prof,
                                port: port.clone(),
                            });
                        }
                        let mut is_auto = auto
                            .iter()
                            .any(|a| a.profile == prof.id() && &a.port == port);
                        if ui.checkbox(&mut is_auto, "Conectar al iniciar").changed() {
                            let (id, pn) = (prof.id().to_string(), port.clone());
                            lanzadera_core::config::update(|c| {
                                c.midi_auto.retain(|a| !(a.profile == id && a.port == pn));
                                if is_auto {
                                    c.midi_auto.push(lanzadera_core::config::MidiAuto {
                                        profile: id.clone(),
                                        port: pn.clone(),
                                    });
                                }
                            });
                        }
                    }
                    None => {
                        ui.label("Conectar como:");
                        if ui.small_button("Teclado / controlador").clicked() {
                            midi_ctl::request(MidiRequest::Connect {
                                profile: MidiProfile::Generic,
                                port: port.clone(),
                            });
                        }
                        if lower.contains("maschine")
                            && ui.small_button("Maschine Mikro MK3").clicked()
                        {
                            midi_ctl::request(MidiRequest::Connect {
                                profile: MidiProfile::Mk3,
                                port: port.clone(),
                            });
                        }
                        if lower.contains("keylab")
                            && ui.small_button("KeyLab Essential 49").clicked()
                        {
                            midi_ctl::request(MidiRequest::Connect {
                                profile: MidiProfile::KeyLab,
                                port: port.clone(),
                            });
                        }
                    }
                }
            });
        }
        if !st.msg.is_empty() {
            ui.add_space(6.0);
            ui.label(egui::RichText::new(&st.msg).color(T.accent).size(11.0));
        }
    }

    pub(super) fn prefs_audio(&mut self, ui: &mut egui::Ui) {
        let cfg = lanzadera_core::config::get();
        ui.label(egui::RichText::new("Latencia de grabación de audio").strong());
        ui.label(egui::RichText::new("Compensa el retraso de ida y vuelta de la interfaz al grabar. Si el loop grabado suena adelantado, baja el valor; si suena atrasado, súbelo. Se aplica a la próxima grabación.")
            .size(10.0).color(T.text_dim));
        let mut auto = cfg.rec_latency_ms.is_none();
        let mut ms = cfg.rec_latency_ms.unwrap_or(5.0);
        let a = ui
            .checkbox(&mut auto, "Automática (1 buffer de audio)")
            .changed();
        let r = ui.add_enabled(
            !auto,
            egui::Slider::new(&mut ms, 0.0..=40.0)
                .step_by(0.5)
                .suffix(" ms"),
        );
        if a || r.changed() {
            lanzadera_core::config::update(|c| {
                c.rec_latency_ms = if auto { None } else { Some(ms) }
            });
        }
        ui.add_space(8.0);
        ui.label(egui::RichText::new("Cada pista elige su canal de entrada (CH) en el mixer. El monitoreo suena solo con la pista armada (R).")
            .size(10.0).color(T.text_dim));
    }

    pub(super) fn prefs_look(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.label(egui::RichText::new("Tamaño de la interfaz").strong());
        let r = ui.add(
            egui::Slider::new(&mut self.ui_scale_edit, 0.75..=1.6)
                .step_by(0.05)
                .suffix("×"),
        );
        if r.drag_stopped() || (r.changed() && !r.dragged()) {
            ctx.set_zoom_factor(self.ui_scale_edit);
            let v = self.ui_scale_edit;
            lanzadera_core::config::update(|c| c.ui_scale = v);
        }
        if ui.button("Restablecer (1.0×)").clicked() {
            self.ui_scale_edit = 1.0;
            ctx.set_zoom_factor(1.0);
            lanzadera_core::config::update(|c| c.ui_scale = 1.0);
        }
        ui.label(
            egui::RichText::new("Se aplica al soltar el control y se recuerda al reiniciar.")
                .size(10.0)
                .color(T.text_dim),
        );
    }

    // ── Modal de carga de audio ────────────────────────────────────────────

    pub(super) fn help_windows(&mut self, ctx: &egui::Context) {
        if self.show_shortcuts {
            let mut open = true;
            egui::Window::new("Atajos de teclado")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    egui::Grid::new("atajos_grid")
                        .num_columns(2)
                        .spacing([24.0, 4.0])
                        .show(ui, |ui| {
                            for (k, d) in [
                                ("Ctrl+N", "Proyecto nuevo"),
                                ("Ctrl+O", "Abrir proyecto"),
                                ("Ctrl+S", "Guardar"),
                                ("Ctrl+Mayús+S", "Guardar como…"),
                                ("Ctrl+C / Ctrl+X / Ctrl+V", "Copiar / cortar / pegar clip"),
                                ("Ctrl+D", "Duplicar clip seleccionado"),
                                ("Supr / Retroceso", "Eliminar clip seleccionado"),
                                ("Alt + arrastrar clip", "Copiar clip a otra ranura"),
                                ("Arrastrar clip", "Mover clip a otra ranura"),
                                ("D / S / C", "Piano roll: dibujar / seleccionar / cortar"),
                                ("Ctrl+A", "Piano roll: seleccionar todo"),
                                ("Supr", "Piano roll: borrar la selección"),
                                // ── M8 Arranger (mouse + teclado + controladores) ──
                                (
                                    "Ctrl+Z / Ctrl+Y",
                                    "Deshacer / rehacer global (launcher + arranger)",
                                ),
                                ("Espacio", "Play / stop"),
                                ("L", "Loop / legato (arranger: Ctrl+L legato)"),
                                ("Ctrl+Q", "Cuantizar clip"),
                                ("Ctrl+J", "Unir clips"),
                                ("Ctrl+D", "Duplicar"),
                                ("Ctrl+Shift+I / Ctrl+Shift+D", "Insertar / eliminar tiempo"),
                                ("← / →", "Nudge; Ctrl+←/→ por barra; Ctrl+Inicio volver"),
                                (
                                    "V / P / B / E / M",
                                    "Puntero / lápiz / cuchilla / borrador / silenciar",
                                ),
                                ("+ / -", "Zoom horizontal"),
                                ("Doble clic", "Abrir editor acoplado sin relanzar"),
                                (
                                    "Shift+RWD MK3 / Shift+RWD KeyLab",
                                    "Alternar Launcher/Arranger",
                                ),
                                ("MK3 Shift+TAP", "Añadir marcador"),
                                ("MK3 Shift+LEFT/RIGHT", "Marcador anterior/siguiente"),
                                ("KeyLab LOOP en Arranger", "Loop region"),
                            ] {
                                ui.label(egui::RichText::new(k).strong());
                                ui.label(d);
                                ui.end_row();
                            }
                        });
                });
            self.show_shortcuts = open;
        }
        if self.show_about {
            let mut open = true;
            egui::Window::new("Acerca de Lanzadera")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.label(
                        egui::RichText::new("LANZADERA")
                            .size(16.0)
                            .strong()
                            .color(T.accent_gold),
                    );
                    ui.label(format!("Versión {}", env!("CARGO_PKG_VERSION")));
                    ui.label("Estación de trabajo para improvisación musical (clip launch).");
                });
            self.show_about = open;
        }
    }

    pub(super) fn path_prompt_window(&mut self, ctx: &egui::Context, shared: &SessionShared) {
        let Some((kind, mut text)) = self.path_prompt.take() else {
            return;
        };
        let mut keep = true;
        let mut done: Option<String> = None;
        let title = if kind == DialogKind::Open {
            "Abrir proyecto por ruta"
        } else {
            "Guardar proyecto como (ruta)"
        };
        egui::Window::new(title)
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                ui.add(egui::TextEdit::singleline(&mut text).desired_width(380.0));
                ui.horizontal(|ui| {
                    if ui.button("Aceptar").clicked() {
                        done = Some(text.clone());
                    }
                    if ui.button("Cancelar").clicked() {
                        keep = false;
                    }
                });
            });
        if let Some(p) = done {
            match kind {
                DialogKind::Open => self.request_action(shared, PendingAction::OpenPath(p)),
                DialogKind::Save => {
                    self.project_path = p;
                    self.project_save(shared);
                }
            }
        } else if keep {
            self.path_prompt = Some((kind, text));
        }
    }

    pub(super) fn recover_window(&mut self, ctx: &egui::Context, shared: &SessionShared) {
        let Some(origin) = self.recover_prompt.clone() else {
            return;
        };
        let name = std::path::Path::new(&origin)
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("proyecto sin nombre")
            .to_string();
        let (mut recover, mut discard) = (false, false);
        egui::Window::new("Autoguardado encontrado")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(format!("Lanzadera se cerró sin guardar «{}».", name));
                ui.label("¿Quieres recuperar el trabajo autoguardado?");
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button("Recuperar").clicked() {
                        recover = true;
                    }
                    if ui.button("Descartar").clicked() {
                        discard = true;
                    }
                });
            });
        if recover {
            self.recover_prompt = None;
            if let Some((a, _)) = Self::autosave_paths() {
                self.msg = match shared.load_from_file(&a.to_string_lossy()) {
                    Ok(()) => {
                        lanzadera_engine::state_ctl::skip_capture_on_next_restart();
                        shared
                            .audio_restart
                            .store(true, std::sync::atomic::Ordering::Relaxed);
                        if !origin.is_empty() {
                            self.project_path = origin;
                        }
                        self.reset_dirty_baseline();
                        // Lo recuperado no está guardado en el proyecto real.
                        self.force_dirty = true;
                        self.dirty = true;
                        "Autoguardado recuperado: guarda el proyecto para conservarlo".to_string()
                    }
                    Err(e) => format!("⚠ No se pudo recuperar el autoguardado: {}", e),
                };
            }
        } else if discard {
            self.recover_prompt = None;
            Self::clear_autosave();
        }
    }

    pub(super) fn confirm_window(&mut self, ctx: &egui::Context, shared: &SessionShared) {
        let Some(action) = self.confirm.clone() else {
            return;
        };
        let mut choice: Option<u8> = None;
        egui::Window::new("Cambios sin guardar")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                ui.label(format!(
                    "«{}» tiene cambios sin guardar.",
                    self.project_name()
                ));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button("Guardar").clicked() {
                        choice = Some(0);
                    }
                    if ui.button("No guardar").clicked() {
                        choice = Some(1);
                    }
                    if ui.button("Cancelar").clicked() {
                        choice = Some(2);
                    }
                });
            });
        match choice {
            Some(0) => {
                self.confirm = None;
                // La acción (Nuevo / Abrir / Salir) sigue solo cuando el guardado termina bien.
                self.after_save = Some(action);
                if self.needs_save_as() {
                    self.spawn_file_dialog(DialogKind::Save);
                } else {
                    self.project_save(shared);
                }
            }
            Some(1) => {
                self.confirm = None;
                self.run_action(shared, action);
            }
            Some(2) => {
                self.confirm = None;
            }
            _ => {}
        }
    }
}
