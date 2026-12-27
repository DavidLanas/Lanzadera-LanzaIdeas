use super::*;

/// Entrada de la barra lateral de Preferencias: título, descripción corta y barra de acento.
fn prefs_nav_item(ui: &mut egui::Ui, label: &str, hint: &str, selected: bool) -> bool {
    let t = theme();
    let (rect, resp) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 42.0), egui::Sense::click());
    let bg = if selected {
        t.accent_dim.gamma_multiply(0.30)
    } else if resp.hovered() {
        t.surface_3.gamma_multiply(0.7)
    } else {
        egui::Color32::TRANSPARENT
    };
    let p = ui.painter();
    p.rect_filled(rect, egui::Rounding::same(7.0), bg);
    if selected {
        p.rect_filled(
            egui::Rect::from_min_size(
                rect.min + egui::vec2(0.0, 8.0),
                egui::vec2(3.0, rect.height() - 16.0),
            ),
            egui::Rounding::same(2.0),
            t.accent,
        );
    }
    p.text(
        rect.min + egui::vec2(16.0, 12.0),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(13.5),
        if selected { t.text_bright } else { t.text_secondary },
    );
    p.text(
        rect.min + egui::vec2(16.0, 29.0),
        egui::Align2::LEFT_CENTER,
        hint,
        egui::FontId::proportional(10.0),
        t.text_dim,
    );
    ui.add_space(2.0);
    resp.clicked()
}

impl SessionView {
    pub(super) fn prefs_window(&mut self, ctx: &egui::Context, shared: &Arc<lanzadera_engine::shared::SessionShared>) {
        if !self.prefs_open {
            return;
        }
        let mut open = true;
        let t = theme();
        // Marco propio: el margen lo ponen los paneles interiores (barra lateral + contenido),
        // así el texto nunca queda pegado al borde de la ventana.
        let frame = egui::Frame::window(&ctx.style())
            .inner_margin(egui::Margin::same(0.0))
            .rounding(egui::Rounding::same(12.0))
            .stroke(egui::Stroke::new(1.0, t.border_strong));
        egui::Window::new("Preferencias")
            .open(&mut open)
            .default_size([700.0, 520.0])
            .min_size([560.0, 380.0])
            .frame(frame)
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::SidePanel::left("prefs_nav")
                    .exact_width(190.0)
                    .resizable(false)
                    .frame(
                        egui::Frame::none()
                            .fill(t.panel_raised)
                            .rounding(egui::Rounding {
                                nw: 12.0,
                                sw: 12.0,
                                ne: 0.0,
                                se: 0.0,
                            })
                            .inner_margin(egui::Margin::symmetric(12.0, 16.0)),
                    )
                    .show_inside(ui, |ui| {
                        ui.label(
                            egui::RichText::new("AJUSTES")
                                .size(10.5)
                                .strong()
                                .color(t.text_dim),
                        );
                        ui.add_space(8.0);
                        for (tab, name, hint) in [
                            (PrefsTab::Plugins, "Plugins", "Carpetas y escaneo"),
                            (PrefsTab::Midi, "Controladores MIDI", "Entradas y perfiles"),
                            (PrefsTab::Audio, "Audio", "Dispositivo y latencia"),
                            (PrefsTab::Apariencia, "Apariencia", "Tema, densidad, mixer"),
                        ] {
                            if prefs_nav_item(ui, name, hint, self.prefs_tab == tab) {
                                self.prefs_tab = tab;
                            }
                        }
                    });
                egui::CentralPanel::default()
                    .frame(
                        egui::Frame::none()
                            .inner_margin(egui::Margin::symmetric(24.0, 18.0)),
                    )
                    .show_inside(ui, |ui| {
                        let (title, sub) = match self.prefs_tab {
                            PrefsTab::Plugins => ("Plugins", "Dónde buscar instrumentos y efectos CLAP / VST3 / LV2."),
                            PrefsTab::Midi => ("Controladores MIDI", "Conecta teclados y superficies de control."),
                            PrefsTab::Audio => ("Audio", "Dispositivo de salida y entrada."),
                            PrefsTab::Apariencia => ("Apariencia", "Tema, densidad y aspecto del mixer."),
                        };
                        ui.label(
                            egui::RichText::new(title)
                                .size(19.0)
                                .strong()
                                .color(t.accent_gold),
                        );
                        ui.label(egui::RichText::new(sub).size(11.5).color(t.text_dim));
                        ui.add_space(10.0);
                        egui::ScrollArea::vertical()
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                // Tarjeta: fondo y marco propios, con aire alrededor del texto.
                                egui::Frame::none()
                                    .fill(t.surface_1)
                                    .stroke(egui::Stroke::new(1.0, t.border))
                                    .rounding(egui::Rounding::same(10.0))
                                    .inner_margin(egui::Margin::same(16.0))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        match self.prefs_tab {
                                            PrefsTab::Plugins => self.prefs_plugins(ui),
                                            PrefsTab::Midi => self.prefs_midi(ui, ctx),
                                            PrefsTab::Audio => self.prefs_audio(ui, shared),
                                            PrefsTab::Apariencia => self.prefs_look(ui, ctx),
                                        }
                                    });
                                ui.add_space(8.0);
                            });
                    });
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
                .color(theme().text_dim),
            );
            ui.label(
                egui::RichText::new(format!(
                    "VST3: {}",
                    dirs_text(&lanzadera_engine::vst3_standard_dirs())
                ))
                .size(10.0)
                .color(theme().text_dim),
            );
            if lanzadera_engine::LV2_ENABLED {
                ui.label(
                    egui::RichText::new("LV2: rutas estándar (~/.lv2, /usr/lib/lv2…) o LV2_PATH")
                        .size(10.0)
                        .color(theme().text_dim),
                );
            }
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
                ui.label(egui::RichText::new("(ninguna)").color(theme().text_dim));
            }
            for (i, p) in list.iter().enumerate() {
                ui.horizontal(|ui| {
                    if crate::icons::small_icon_button(
                        ui,
                        crate::icons::Icon::Close,
                        "Quitar carpeta",
                    )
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
                    .color(theme().text_dim),
            );
        });
        let st = midi_ctl::status();
        ui.add_space(6.0);
        if st.ports.is_empty() {
            ui.label(
                egui::RichText::new("No se detectaron puertos MIDI de entrada.").color(theme().text_dim),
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
                            egui::RichText::new(format!("● {}", prof.label())).color(theme().accent),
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
            ui.label(egui::RichText::new(&st.msg).color(theme().accent).size(11.0));
        }
    }

    pub(super) fn prefs_audio(&mut self, ui: &mut egui::Ui, shared: &Arc<lanzadera_engine::shared::SessionShared>) {
        let cfg = lanzadera_core::config::get();
        ui.label(egui::RichText::new("Dispositivo de salida").strong());
        let devices = lanzadera_engine::audio_io::list_output_devices();
        let mut selected = cfg.audio_device.clone();
        let selected_label = if selected.is_empty() { "Predeterminado del sistema".to_string() } else { selected.clone() };
        egui::ComboBox::from_id_source("audio_device")
            .selected_text(selected_label)
            .width(320.0)
            .show_ui(ui, |ui| {
                if ui.selectable_label(selected.is_empty(), "Predeterminado del sistema").clicked() {
                    selected.clear();
                }
                for d in &devices {
                    if ui.selectable_label(&selected == d, d).clicked() {
                        selected = d.clone();
                    }
                }
            });
        if selected != cfg.audio_device {
            lanzadera_core::config::update(|c| c.audio_device = selected.clone());
        }
        ui.label(egui::RichText::new("Cambiar dispositivo requiere reiniciar audio.").size(10.0).color(theme().text_dim));

        ui.add_space(8.0);
        ui.label(egui::RichText::new("Buffer (latencia)").strong());
        let mut buf = cfg.audio_buffer_frames;
        let buf_label = if buf == 0 { "Automático (driver)".to_string() } else { format!("{} frames", buf) };
        egui::ComboBox::from_id_source("audio_buffer")
            .selected_text(buf_label)
            .show_ui(ui, |ui| {
                for v in [0u32, 64, 128, 256, 512, 1024, 2048, 4096] {
                    let label = if v == 0 { "Automático (driver)".to_string() } else { format!("{} frames", v) };
                    if ui.selectable_label(buf == v, label).clicked() {
                        buf = v;
                    }
                }
            });
        if buf != cfg.audio_buffer_frames {
            lanzadera_core::config::update(|c| c.audio_buffer_frames = buf);
        }
        ui.label(egui::RichText::new("Si escuchas clics/cortes, sube el buffer (ej. 1024). Valores bajos = menor latencia.").size(10.0).color(theme().text_dim));

        ui.add_space(8.0);
        ui.label(egui::RichText::new("Tasa de muestreo").strong());
        let mut sr = cfg.audio_sample_rate;
        let sr_label = if sr == 0 { "Automática".to_string() } else { format!("{} Hz", sr) };
        egui::ComboBox::from_id_source("audio_sr")
            .selected_text(sr_label)
            .show_ui(ui, |ui| {
                for v in [0u32, 44100, 48000, 88200, 96000] {
                    let label = if v == 0 { "Automática".to_string() } else { format!("{} Hz", v) };
                    if ui.selectable_label(sr == v, label).clicked() {
                        sr = v;
                    }
                }
            });
        if sr != cfg.audio_sample_rate {
            lanzadera_core::config::update(|c| c.audio_sample_rate = sr);
        }

        ui.add_space(8.0);
        ui.label(egui::RichText::new("Entrada de audio").strong());
        let mut input_on = cfg.audio_input_enabled;
        if ui.checkbox(&mut input_on, "Entrada de audio activa").changed() {
            lanzadera_core::config::update(|c| c.audio_input_enabled = input_on);
        }
        ui.label(egui::RichText::new("Desactivada: no se abre el stream de captura (menos carga/nodo de grafo). Sin entrada no se puede grabar audio ni monitorear. La variable LANZADERA_NO_AUDIO_IN=1 la desactiva igualmente. Aplicar reiniciando audio.").size(10.0).color(theme().text_dim));

        ui.add_space(8.0);
        if ui.button("Aplicar y reiniciar audio").clicked() {
            shared.audio_restart.store(true, std::sync::atomic::Ordering::Relaxed);
            self.msg = "Reiniciando audio...".into();
        }

        ui.add_space(12.0);
        ui.separator();
        ui.label(egui::RichText::new("Diagnóstico de audio (solo lectura)").strong());
        ui.label(egui::RichText::new("Mide el callback real. Activa el log periódico lanzando con LANZADERA_AUDIO_DIAG=1.").size(10.0).color(theme().text_dim));
        {
            use std::sync::atomic::Ordering::Relaxed;
            let host = shared.diag_host.lock().map(|s| s.clone()).unwrap_or_default();
            let dev = shared.diag_device.lock().map(|s| s.clone()).unwrap_or_default();
            let sr = shared.diag_sample_rate.load(Relaxed);
            let f1 = shared.diag_first_cb_frames.load(Relaxed);
            let fmin = shared.diag_cb_frames_min.load(Relaxed);
            let fmax = shared.diag_cb_frames_max.load(Relaxed);
            let cb = shared.diag_cb_count.load(Relaxed);
            let sum = shared.diag_cb_time_sum_ns.load(Relaxed);
            let max_us = shared.diag_cb_time_max_ns.load(Relaxed) / 1000;
            let jitter_us = shared.diag_cb_jitter_max_ns.load(Relaxed) / 1000;
            let avg_us = if cb > 0 { (sum / cb) / 1000 } else { 0 };
            let over50 = shared.diag_over_50.load(Relaxed);
            let over80 = shared.diag_over_80.load(Relaxed);
            let over100 = shared.xruns_overrun.load(Relaxed);
            let backend = shared.xruns_backend.load(Relaxed);
            let in_on = shared.diag_input_active.load(Relaxed);
            let budget_us = if fmax > 0 && sr > 0 { (fmax as u64 * 1_000_000) / sr as u64 } else { 0 };
            let mono = egui::TextStyle::Monospace;
            ui.label(egui::RichText::new(format!("Host: {}", if host.is_empty() { "(sin iniciar)" } else { &host })).text_style(mono.clone()).size(10.5));
            ui.label(egui::RichText::new(format!("Dispositivo: {}", if dev.is_empty() { "(desconocido)" } else { &dev })).text_style(mono.clone()).size(10.5));
            ui.label(egui::RichText::new(format!("Tasa real: {} Hz · 1er callback: {} frames · rango: {}..{}", sr, f1, if fmin==u32::MAX{0}else{fmin}, fmax)).text_style(mono.clone()).size(10.5));
            ui.label(egui::RichText::new(format!("Entrada activa: {}  (LANZADERA_NO_AUDIO_IN=1 la desactiva)", if in_on { "sí" } else { "no" })).text_style(mono.clone()).size(10.5));
            ui.label(egui::RichText::new(format!("Callback: media={} us  máx={} us  presupuesto~{} us  jitter_máx={} us", avg_us, max_us, budget_us, jitter_us)).text_style(mono.clone()).size(10.5));
            ui.label(egui::RichText::new(format!("Callbacks: {}  |  >50%: {}  >80%: {}  >100% (overrun): {}  xrun backend: {}", cb, over50, over80, over100, backend)).text_style(mono.clone()).size(10.5));
            let note = if host.starts_with("JACK") {
                "Host JACK: el buffer lo fija el servidor (quantum de PipeWire), no el selector de arriba. Cámbialo con pw-metadata -n settings 0 clock.force-quantum <N> o lanzando con PIPEWIRE_LATENCY=\"<N>/48000\" pw-jack ..."
            } else {
                "Host ALSA: el selector de buffer sí aplica. Si hay cortes, súbelo."
            };
            ui.label(egui::RichText::new(note).size(10.0).color(theme().text_dim));
        }

        ui.add_space(12.0);
        ui.separator();
        ui.label(egui::RichText::new("Latencia de grabación de audio").strong());
        ui.label(egui::RichText::new("Compensa el retraso de ida y vuelta de la interfaz al grabar. Si el loop grabado suena adelantado, baja el valor; si suena atrasado, súbelo. Se aplica a la próxima grabación.")
            .size(10.0).color(theme().text_dim));
        let cfg2 = lanzadera_core::config::get();
        let mut auto = cfg2.rec_latency_ms.is_none();
        let mut ms = cfg2.rec_latency_ms.unwrap_or(5.0);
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
            .size(10.0).color(theme().text_dim));
    }

    pub(super) fn prefs_look(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        {
            use lanzadera_core::prefs;
            ui.label(egui::RichText::new("Clips y grabación").strong());
            let mut arm = prefs::get(&prefs::ARM_ON_CREATE);
            if ui.checkbox(&mut arm, "Crear un clip vacío arma la pista").changed() {
                super::set_flow_pref(&prefs::ARM_ON_CREATE, arm);
            }
            let mut rec = prefs::get(&prefs::RECORD_ON_SCENE);
            if ui
                .checkbox(&mut rec, "Lanzar escena graba en la pista armada (ranura vacía)")
                .changed()
            {
                super::set_flow_pref(&prefs::RECORD_ON_SCENE, rec);
            }
            let mut roll = prefs::get(&prefs::MIDI_CLIP_ROLL);
            ui.horizontal(|ui| {
                ui.label("Dibujo de clips MIDI:");
                let a = ui.selectable_value(&mut roll, false, "Onda").changed();
                let b = ui.selectable_value(&mut roll, true, "Piano roll").changed();
                if a || b {
                    super::set_flow_pref(&prefs::MIDI_CLIP_ROLL, roll);
                }
            });
            ui.separator();
        }
        ui.label(egui::RichText::new("Tema").strong());
        let mut mode = self.theme_mode;
        egui::ComboBox::from_id_source("theme_mode")
            .selected_text(match mode {
                crate::theme::ExtendedThemeMode::Dark => "Oscuro",
                crate::theme::ExtendedThemeMode::Light => "Claro",
                crate::theme::ExtendedThemeMode::HighContrast => "Alto contraste",
                crate::theme::ExtendedThemeMode::Bitwig => "Bitwig",
                crate::theme::ExtendedThemeMode::LynxDark => "Lynx Dark",
                crate::theme::ExtendedThemeMode::LynxLight => "Lynx Light",
                crate::theme::ExtendedThemeMode::LynxOcean => "Lynx Ocean",
                crate::theme::ExtendedThemeMode::LynxPurple => "Lynx Purple",
                crate::theme::ExtendedThemeMode::LynxMidnight => "Lynx Midnight",
            })
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut mode, crate::theme::ExtendedThemeMode::Dark, "Oscuro");
                ui.selectable_value(&mut mode, crate::theme::ExtendedThemeMode::Light, "Claro");
                ui.selectable_value(
                    &mut mode,
                    crate::theme::ExtendedThemeMode::HighContrast,
                    "Alto contraste",
                );
                ui.selectable_value(&mut mode, crate::theme::ExtendedThemeMode::Bitwig, "Bitwig");
                ui.selectable_value(
                    &mut mode,
                    crate::theme::ExtendedThemeMode::LynxDark,
                    "Lynx Dark",
                );
                ui.selectable_value(
                    &mut mode,
                    crate::theme::ExtendedThemeMode::LynxLight,
                    "Lynx Light",
                );
                ui.selectable_value(
                    &mut mode,
                    crate::theme::ExtendedThemeMode::LynxOcean,
                    "Lynx Ocean",
                );
                ui.selectable_value(
                    &mut mode,
                    crate::theme::ExtendedThemeMode::LynxPurple,
                    "Lynx Purple",
                );
                ui.selectable_value(
                    &mut mode,
                    crate::theme::ExtendedThemeMode::LynxMidnight,
                    "Lynx Midnight",
                );
            });
        if mode != self.theme_mode {
            self.theme_mode = mode;
            crate::theme::apply_mode(ctx, mode);
            crate::theme::apply_density(ctx, self.density);
            lanzadera_core::config::update(|c| c.theme_mode = mode.as_str().to_string());
        }
        ui.add_space(8.0);
        ui.label(egui::RichText::new("Densidad").strong());
        let old_density = self.density;
        ui.horizontal(|ui| {
            ui.selectable_value(
                &mut self.density,
                crate::theme::Density::Comfortable,
                "Cómodo",
            );
            ui.selectable_value(
                &mut self.density,
                crate::theme::Density::Compact,
                "Compacto",
            );
        });
        if self.density != old_density {
            crate::theme::apply_density(ctx, self.density);
            lanzadera_core::config::update(|c| c.density = self.density.as_str().to_string());
        }
        ui.add_space(8.0);
        let mut popup_notif = lanzadera_core::config::get().popup_notifications;
        if ui.checkbox(&mut popup_notif, "Notificaciones emergentes de controladores MIDI").on_hover_text("Muestra un aviso en pantalla cuando cambias el modo del controlador (Device/Mixer/Sends/Drum, pads, etc.)").changed() {
            lanzadera_core::config::update(|c| c.popup_notifications = popup_notif);
        }
        ui.add_space(8.0);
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
                .color(theme().text_dim),
        );

        ui.add_space(10.0);
        ui.separator();
        ui.label(egui::RichText::new("Barra superior").strong());
        let mut tb_changed = false;
        ui.horizontal(|ui| {
            ui.label("Iconos:");
            for (id, label) in [
                ("small", "Pequeños"),
                ("medium", "Medios"),
                ("large", "Grandes"),
            ] {
                let sel = self.toolbar_layout.icon_size.id() == id;
                if ui.selectable_label(sel, label).clicked() {
                    self.toolbar_layout.icon_size = lanzadera_core::ToolbarIconSize::from_id(id);
                    tb_changed = true;
                }
            }
        });
        if ui
            .checkbox(
                &mut self.toolbar_layout.visible,
                "Mostrar paneles de la barra superior",
            )
            .changed()
        {
            tb_changed = true;
        }
        ui.label(
            egui::RichText::new("Grupos (visibilidad y orden)")
                .size(10.0)
                .color(theme().text_dim),
        );
        let groups: Vec<_> = self
            .toolbar_layout
            .entries
            .iter()
            .map(|e| (e.group, e.shown))
            .collect();
        for (g, shown) in groups {
            ui.horizontal(|ui| {
                let mut v = shown;
                if ui.checkbox(&mut v, g.name()).changed() {
                    self.toolbar_layout.set_shown(g, v);
                    tb_changed = true;
                }
                if ui.small_button("↑").on_hover_text("Mover arriba").clicked() {
                    if self.toolbar_layout.move_by(g, -1) {
                        tb_changed = true;
                    }
                }
                if ui.small_button("↓").on_hover_text("Mover abajo").clicked() {
                    if self.toolbar_layout.move_by(g, 1) {
                        tb_changed = true;
                    }
                }
            });
        }
        ui.horizontal(|ui| {
            if ui.button("Restablecer barra").clicked() {
                self.toolbar_layout = lanzadera_core::ToolbarLayout::make_default();
                tb_changed = true;
            }
            ui.label(
                egui::RichText::new("También: clic derecho sobre la barra de ayuda.")
                    .size(10.0)
                    .color(theme().text_dim),
            );
        });
        if tb_changed {
            self.save_toolbar_layout();
        }
    }

    // ── Modal de carga de audio ────────────────────────────────────────────

    pub(super) fn help_windows(&mut self, ctx: &egui::Context) {
        if self.show_shortcuts {
            let mut open = true;
            egui::Window::new("Atajos de teclado")
                .open(&mut open)
                .collapsible(false)
                .resizable(true)
                .default_width(760.0)
                .order(egui::Order::Foreground)
                .show(ctx, |ui| {
                    use crate::view::keymap::{self, ShortcutChord, ShortcutCtx};

                    // --- captura por teclado (modo "buscar por atajo" / reasignar) ---
                    let capture_mode = self.shortcut_capture.is_some();
                    ui.horizontal(|ui| {
                        ui.label("Buscar:");
                        let resp = ui.add(egui::TextEdit::singleline(&mut self.atajos_query).hint_text("acción o tecla (ej. Ctrl+X)…"));
                        if ui.small_button("Limpiar").clicked() { self.atajos_query.clear(); }
                        ui.separator();
                        let cap_label = if capture_mode { "⏺ Capturando atajo… (pulsa teclas, Esc cancela)" } else { "⌨ Capturar atajo para buscar" };
                        if ui.toggle_value(&mut self.shortcut_capture_mode, cap_label).changed() {
                            if self.shortcut_capture_mode {
                                // modo búsqueda por captura
                                self.shortcut_capture = Some(("__search__".into(), "__search__".into()));
                            } else {
                                self.shortcut_capture = None;
                            }
                        }
                    });

                    // Si estamos en modo captura, leer la próxima tecla (snapshot tomado por dispatch_shortcuts).
                    if let Some((cap_ctx, cap_action)) = self.shortcut_capture.clone() {
                        let mut captured: Option<ShortcutChord> = None;
                        let mut cancel = false;
                        let snapshot: Vec<egui::Event> = ctx.data(|d| d.get_temp::<Vec<egui::Event>>(egui::Id::new("shortcut_capture_snapshot")).unwrap_or_default());
                        for ev in &snapshot {
                            if let egui::Event::Key { key, pressed: true, modifiers, .. } = ev {
                                if *key == egui::Key::Escape { cancel = true; break; }
                                // ignorar modificadores solos (sin Key::Ctrl en egui 0.28)
                                let name = format!("{:?}", key);
                                if matches!(name.as_str(), "Ctrl"|"Shift"|"Alt"|"MacCmd"|"Command"|"Meta") { continue; }
                                captured = Some(keymap::chord_from_event(modifiers, *key));
                                break;
                            }
                        }
                        if cancel {
                            self.shortcut_capture = None;
                            self.shortcut_capture_mode = false;
                            self.shortcut_captured_chord = None;
                        } else if let Some(ch) = captured {
                            self.shortcut_captured_chord = Some(ch.clone());
                            if cap_ctx == "__search__" {
                                // buscar por atajo capturado
                                self.atajos_query = ch.display();
                                self.shortcut_capture = None;
                                self.shortcut_capture_mode = false;
                            } else {
                                // reasignar acción
                                let cfg = lanzadera_core::config::get();
                                let eff = keymap::effective_bindings(&cfg.key_overrides);
                                if let Some(ctx_id) = ShortcutCtx::from_id(&cap_ctx) {
                                    if let Some(conflict) = keymap::find_conflict(&eff, ctx_id, &ch, &cap_action) {
                                        self.shortcut_conflict = Some((cap_ctx.clone(), cap_action.clone(), ch, conflict.1.label().to_string(), conflict.1.id().to_string()));
                                        self.shortcut_capture = None;
                                    } else {
                                        // aplicar
                                        let mut ov = cfg.key_overrides.clone();
                                        ov.retain(|o| !(o.ctx == cap_ctx && o.action == cap_action));
                                        ov.push(lanzadera_core::config::KeyOverride { ctx: cap_ctx.clone(), action: cap_action.clone(), key: ch.key.clone(), command: ch.command, shift: ch.shift, alt: ch.alt });
                                        lanzadera_core::config::update(|c| c.key_overrides = ov);
                                        self.shortcut_capture = None;
                                    }
                                } else {
                                    self.shortcut_capture = None;
                                }
                            }
                        }
                        ui.colored_label(theme().accent_gold, if capture_mode { "Pulsa la combinación deseada… (Esc para cancelar)" } else { "" });
                    }

                    // Diálogo de conflicto
                    if let Some((cap_ctx, cap_action, chord, conflict_label, conflict_id)) = self.shortcut_conflict.clone() {
                        egui::Window::new("Atajo en uso")
                            .collapsible(false)
                            .resizable(false)
                            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                            .order(egui::Order::Foreground)
                            .show(ctx, |ui| {
                                ui.label(format!("El atajo '{}' ya está asignado a: {}.", chord.display(), conflict_label));
                                ui.label("¿Quieres reemplazarlo? (la otra acción quedará sin atajo)");
                                ui.horizontal(|ui| {
                                    if ui.button("Reemplazar").clicked() {
                                        let cfg = lanzadera_core::config::get();
                                        let mut ov = cfg.key_overrides.clone();
                                        // quitar atajo de la acción en conflicto
                                        ov.retain(|o| !(o.ctx == cap_ctx && o.action == conflict_id));
                                        ov.push(lanzadera_core::config::KeyOverride { ctx: cap_ctx.clone(), action: conflict_id.clone(), key: String::new(), command: false, shift: false, alt: false });
                                        // asignar a la nueva
                                        ov.retain(|o| !(o.ctx == cap_ctx && o.action == cap_action));
                                        ov.push(lanzadera_core::config::KeyOverride { ctx: cap_ctx.clone(), action: cap_action.clone(), key: chord.key.clone(), command: chord.command, shift: chord.shift, alt: chord.alt });
                                        lanzadera_core::config::update(|c| c.key_overrides = ov);
                                        self.shortcut_conflict = None;
                                    }
                                    if ui.button("Cancelar").clicked() {
                                        self.shortcut_conflict = None;
                                    }
                                });
                            });
                    }

                    ui.separator();
                    let q = self.atajos_query.to_lowercase();
                    let cfg = lanzadera_core::config::get();
                    let bindings = keymap::effective_bindings(&cfg.key_overrides);
                    let groups: &[(ShortcutCtx, &str)] = &[
                        (ShortcutCtx::Global, "Global"),
                        (ShortcutCtx::Launcher, "Launcher (Session / clips)"),
                        (ShortcutCtx::Arranger, "Arranger (timeline)"),
                        (ShortcutCtx::PianoRoll, "Piano Roll / Editor de notas"),
                        (ShortcutCtx::SampleEditor, "Sample Editor"),
                        (ShortcutCtx::GrooveEditor, "Groove / Step Sequencer"),
                    ];
                    egui::ScrollArea::vertical().max_height(440.0).show(ui, |ui| {
                        for (ctxg, title) in groups {
                            let rows: Vec<_> = bindings.iter().filter(|(c,_,_)| c == ctxg).filter(|(_,a,ch)| {
                                if q.is_empty() { return true; }
                                let disp = ch.as_ref().map(|x| x.display()).unwrap_or_default().to_lowercase();
                                a.label().to_lowercase().contains(&q) || disp.contains(&q) || title.to_lowercase().contains(&q)
                            }).collect();
                            if rows.is_empty() { continue; }
                            ui.label(egui::RichText::new(*title).strong());
                            egui::Grid::new(format!("sc_{:?}", ctxg)).num_columns(4).spacing([12.0, 4.0]).striped(true).show(ui, |ui| {
                                ui.strong("Acción"); ui.strong("Atajo"); ui.strong(""); ui.strong(""); ui.end_row();
                                for (c, a, ch) in rows {
                                    ui.label(a.label());
                                    let disp = ch.as_ref().map(|x| x.display()).unwrap_or_else(|| "(sin atajo)".into());
                                    if ch.is_some() { ui.monospace(&disp); } else { ui.colored_label(theme().text_dim, &disp); }
                                    let is_capturing_this = self.shortcut_capture.as_ref().map(|(cc,ca)| cc == c.id() && ca == a.id()).unwrap_or(false);
                                    let btn = if is_capturing_this { "Pulsa teclas…" } else if ch.is_some() { "Reasignar" } else { "Añadir atajo" };
                                    if ui.small_button(btn).clicked() {
                                        self.shortcut_capture = Some((c.id().to_string(), a.id().to_string()));
                                        self.shortcut_capture_mode = false;
                                    }
                                    if ch.is_some() {
                                        if ui.small_button("Quitar").clicked() {
                                            let mut ov = cfg.key_overrides.clone();
                                            ov.retain(|o| !(o.ctx == c.id() && o.action == a.id()));
                                            ov.push(lanzadera_core::config::KeyOverride { ctx: c.id().to_string(), action: a.id().to_string(), key: String::new(), command: false, shift: false, alt: false });
                                            lanzadera_core::config::update(|cc| cc.key_overrides = ov);
                                        }
                                    } else {
                                        ui.label("");
                                    }
                                    ui.end_row();
                                }
                            });
                            ui.add_space(6.0);
                        }
                        if !q.is_empty() && !bindings.iter().any(|(_,a,ch)| {
                            let disp = ch.as_ref().map(|x| x.display()).unwrap_or_default().to_lowercase();
                            a.label().to_lowercase().contains(&q) || disp.contains(&q)
                        }) {
                            ui.weak("Sin resultados.");
                        }
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button("Restablecer atajos por defecto").clicked() {
                                lanzadera_core::config::update(|c| c.key_overrides.clear());
                            }
                            ui.weak("Los atajos se ignoran mientras escribes en un campo de texto. Space funciona aunque un botón tenga foco.");
                        });
                    });
                });
            self.show_shortcuts = open;
            if !open { self.shortcut_capture = None; self.shortcut_capture_mode = false; self.shortcut_conflict = None; }
        }
        if self.show_about {
            let mut open = true;
            egui::Window::new("Acerca de Lanzadera")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .order(egui::Order::Foreground)
                .show(ctx, |ui| {
                    ui.label(
                        egui::RichText::new("LANZADERA")
                            .size(16.0)
                            .strong()
                            .color(theme().accent_gold),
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

    pub(super) fn close_tab_confirm_window(&mut self, ctx: &egui::Context, shared: &SessionShared) {
        let Some(tab_idx) = self.pending_close_tab else { return; };
        let mut choice: Option<u8> = None;
        egui::Window::new("Cambios sin guardar")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                ui.label(format!("«{}» tiene cambios sin guardar.", self.project_name()));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button("Guardar").clicked() { choice = Some(0); }
                    if ui.button("No guardar").clicked() { choice = Some(1); }
                    if ui.button("Cancelar").clicked() { choice = Some(2); }
                });
            });
        match choice {
            Some(0) => {
                self.pending_close_tab = None;
                self.after_close_tab = Some(tab_idx);
                if self.needs_save_as() {
                    self.spawn_file_dialog(DialogKind::Save);
                } else {
                    self.project_save(shared);
                }
            }
            Some(1) => {
                self.pending_close_tab = None;
                self.pending_tab_action = Some(crate::view::TabAction::CloseDiscard(tab_idx));
            }
            Some(2) => { self.pending_close_tab = None; }
            _ => {}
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

    pub(super) fn project_tick(&mut self, ctx: &egui::Context, shared: &SessionShared) {
        self.now = ctx.input(|i| i.time);
        let now = self.now;
        self.ctx_cache = Some(ctx.clone());

        // REC global: refleja el resultado que publica el callback de audio.
        if let Ok(info) = shared.master_rec_info.lock() {
            if !info.is_empty() && *info != self.master_rec_info_seen {
                self.master_rec_info_seen = info.clone();
                if !shared
                    .master_rec_active
                    .load(std::sync::atomic::Ordering::Relaxed)
                {
                    self.msg = info.clone();
                }
            }
        }

        // Guardado en dos tiempos: cuando el hilo principal ya capturó los plugins, se escribe.
        if self.save_pending && !lanzadera_engine::state_ctl::capture_pending() {
            self.save_pending = false;
            let ok = self.project_save_now(shared);
            // Nuevo / Abrir / Salir solo siguen si el guardado salió bien.
            if let Some(a) = self.after_save.take() {
                if ok {
                    self.run_action(shared, a);
                }
            }
            if let Some(idx) = self.after_close_tab.take() {
                if ok {
                    self.pending_tab_action = Some(crate::view::TabAction::CloseDiscard(idx));
                }
            }
        }
        if self.autosave_pending && !lanzadera_engine::state_ctl::capture_pending() {
            self.autosave_pending = false;
            if self.recover_prompt.is_none() {
                self.write_autosave(shared);
            }
        }
        if self.save_pending || self.autosave_pending {
            ctx.request_repaint();
        }
        // Un plugin CLAP avisó de que su estado cambió: el proyecto tiene cambios.
        if lanzadera_engine::state_ctl::take_plugin_dirty()
            && self.baseline_at.is_none()
            && self.saved_fp.is_some()
        {
            self.force_dirty = true;
            self.dirty = true;
        }

        if !self.startup_checked {
            self.startup_checked = true;
            let sc = lanzadera_core::config::get().ui_scale;
            self.ui_scale_edit = sc;
            if (sc - 1.0).abs() > 0.01 {
                ctx.set_zoom_factor(sc);
            }
            if let Some((a, o)) = Self::autosave_paths() {
                if a.exists() {
                    self.recover_prompt = Some(
                        std::fs::read_to_string(&o)
                            .unwrap_or_default()
                            .trim()
                            .to_string(),
                    );
                }
            }
            self.baseline_at = Some(now + 2.0);
        }
        if let Some(t) = self.baseline_at {
            if now >= t {
                self.saved_fp = Some(shared.project_fingerprint());
                self.baseline_at = None;
                self.history_last = Self::history_snapshot(shared);
                self.history_fp = shared.edit_rev();
            }
        }
        self.history_tick(shared);
        if now - self.last_fp_check >= 1.0 {
            self.last_fp_check = now;
            if self.baseline_at.is_none() {
                if let Some(b) = self.saved_fp {
                    self.dirty = self.force_dirty || shared.project_fingerprint() != b;
                }
            }
            // Autoguardado: nunca mientras se decide si recuperar el anterior.
            if self.dirty
                && self.recover_prompt.is_none()
                && !self.autosave_pending
                && now - self.last_autosave >= 60.0
            {
                self.last_autosave = now;
                lanzadera_engine::state_ctl::request_capture();
                self.autosave_pending = true;
            }
        }
        ctx.request_repaint_after(std::time::Duration::from_secs(1));

        // Cierre de la ventana: si hay cambios, se pregunta antes.
        if self.force_close {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else if ctx.input(|i| i.viewport().close_requested()) && self.dirty {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            if self.confirm.is_none() {
                self.confirm = Some(PendingAction::Quit);
            }
        }
    }

    pub(super) fn poll_dialog(&mut self, shared: &SessionShared) {
        let Some(rx) = &self.dialog_rx else { return };
        match rx.try_recv() {
            Ok((kind, Some(mut path))) => {
                self.dialog_rx = None;
                match kind {
                    DialogKind::Open => {
                        let p = path.to_string_lossy().into_owned();
                        if self.pending_open_in_place {
                            self.pending_open_in_place = false;
                            self.project_open(shared, p);
                        } else {
                            self.pending_tab_action = Some(crate::view::TabAction::OpenPath(p));
                        }
                    }
                    DialogKind::Save => {
                        if path.extension().is_none() {
                            path.set_extension("lanzadera");
                        }
                        self.project_path = path.to_string_lossy().into_owned();
                        self.project_save(shared);
                    }
                }
            }
            // Cancelado, o el sistema no tiene portal de diálogos: queda la opción «por ruta».
            Ok((_, None)) => {
                self.dialog_rx = None;
                self.after_save = None;
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.dialog_rx = None;
                self.after_save = None;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
        }
    }

    pub(super) fn spawn_folder_dialog(&mut self, fmt: BrowserMode) {
        if self.folder_rx.is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        self.folder_rx = Some(rx);
        std::thread::spawn(move || {
            let res = rfd::FileDialog::new()
                .set_title("Elige la carpeta de plugins")
                .pick_folder();
            let _ = tx.send((fmt, res));
        });
    }

    pub(super) fn poll_folder_dialog(&mut self) {
        let Some(rx) = &self.folder_rx else { return };
        match rx.try_recv() {
            Ok((fmt, Some(path))) => {
                self.folder_rx = None;
                let p = path.to_string_lossy().into_owned();
                lanzadera_core::config::update(|c| {
                    let list = if fmt == BrowserMode::Clap {
                        &mut c.clap_paths
                    } else {
                        &mut c.vst3_paths
                    };
                    if !list.contains(&p) {
                        list.push(p.clone());
                    }
                });
                self.browser_list = None;
                self.msg = format!("Carpeta de plugins añadida: {}", p);
            }
            Ok((_, None)) => {
                self.folder_rx = None;
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.folder_rx = None;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
        }
    }
}
