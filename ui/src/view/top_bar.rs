use super::*;

impl SessionView {
    pub(super) fn top_bar(&mut self, ctx: &egui::Context, shared: &SessionShared, audio_on: bool) {
        let mut cmds: Vec<ControlCmd> = Vec::new();
        let mut new_q: Option<Quantize> = None;
        let mut do_undo = false;
        let mut do_redo = false;
        let mut do_cut = false;
        let mut do_copy = false;
        let mut do_paste = false;
        let mut do_dup = false;
        let mut do_del = false;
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
        egui::TopBottomPanel::top("top_bar")
            .frame(
                egui::Frame::none()
                    .fill(T.transport_bg)
                    .inner_margin(egui::Margin::symmetric(8.0, 1.0))
                    .stroke(egui::Stroke::new(1.0, T.strip_border)),
            )
            .show(ctx, |ui| {
                let sp = self.density.spacing();
                ui.spacing_mut().item_spacing = egui::vec2(sp.sm, sp.xs * 0.5);
                // Fila 0: barra de menús (Archivo · Edición · Ver · Pista · Opciones · Ayuda)
                self.menu_bar(ui, ctx, shared);
                ui.add_space(1.0);
                // Fila 1: identidad + transporte + metronomo + vistas
                ui.horizontal(|ui| {
                    // Identidad
                    ui.label(
                        egui::RichText::new("LANZADERA")
                            .size(14.0)
                            .strong()
                            .color(T.accent_gold),
                    );
                    ui.add_space(6.0);
                    // Modo Launcher ↔ Arranger
                    let arranger = self.app_mode == crate::arranger::AppMode::Arranger;
                    let mode_label = if arranger { "Arranger" } else { "Launcher" };
                    let mode_resp = ui
                        .add(
                            egui::Button::new(egui::RichText::new(mode_label).size(12.0).strong())
                                .fill(if arranger {
                                    T.accent_gold.gamma_multiply(0.35)
                                } else {
                                    T.panel_raised
                                })
                                .min_size(vec2(72.0, 24.0)),
                        );
                    if mode_resp.clicked() {
                        self.app_mode = if arranger {
                            crate::arranger::AppMode::Launcher
                        } else {
                            crate::arranger::AppMode::Arranger
                        };
                    }
                    if mode_resp.hovered() { self.hover_hint = "Cambiar vista Launcher/Arranger (MK3: STAR)".into(); }
                    ui.separator();

                    // ── Transporte compacto (estilo Bitwig / Ableton) ──
                    let (tempo, playing, recording, q, rec_armed, metronome) = {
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
                            let fill = if active {
                                col.gamma_multiply(0.55)
                            } else {
                                T.panel_raised
                            };
                            ui.add(
                                egui::Button::new(egui::RichText::new(label).size(13.0))
                                    .fill(fill)
                                    .min_size(vec2(36.0, 26.0)),
                            )
                        };

                    let play_resp = transport_btn(
                        ui,
                        if playing { "II" } else { "▶" },
                        playing,
                        T.clip_playing,
                    );
                    if play_resp.clicked() {
                        cmds.push(if playing {
                            ControlCmd::Stop
                        } else {
                            ControlCmd::Play
                        });
                    }
                    if play_resp.hovered() { self.hover_hint = if playing { "Pausar reproducción (Space)".into() } else { "Reproducir (Space)".into() }; }
                    let stop_resp = transport_btn(ui, "■", false, T.text_dim);
                    if stop_resp.clicked() {
                        lanzadera_engine::audio_io::STOP_ALL_REQ
                            .store(true, std::sync::atomic::Ordering::Relaxed);
                        cmds.push(ControlCmd::StopAll);
                    }
                    if stop_resp.hovered() { self.hover_hint = "Detener todo y resetear transporte".into(); }
                    let rec_resp = ui
                        .add_enabled(
                            rec_armed || recording,
                            egui::Button::new(egui::RichText::new("●").size(13.0))
                                .fill(if recording {
                                    T.clip_rec.gamma_multiply(0.65)
                                } else {
                                    T.panel_raised
                                })
                                .min_size(vec2(36.0, 26.0)),
                        );
                    if rec_resp.clicked() {
                        cmds.push(ControlCmd::Record);
                    }
                    if rec_resp.hovered() { self.hover_hint = "Grabar clip en pista armada (modo Clip Launch)".into(); }

                    // REC global:
                    // - En Launcher: arma captura de improvisación (escenas/clips) al Arranger.
                    // - En Arranger: captura WAV estéreo de la mezcla.
                    let master_rec = shared
                        .master_rec_active
                        .load(std::sync::atomic::Ordering::Relaxed);
                    let arrange_armed = shared
                        .arranger_capture
                        .load(std::sync::atomic::Ordering::Relaxed);
                    let rec_active = if arranger { master_rec } else { arrange_armed };
                    let rec_label =
                        egui::RichText::new(if !arranger && arrange_armed { "REC●" } else { "REC" })
                            .size(12.0)
                            .strong()
                            .color(if rec_active { Color32::WHITE } else { T.text_dim });
                    let rec_btn = ui.add(
                        egui::Button::new(rec_label)
                            .fill(if rec_active {
                                T.clip_rec.gamma_multiply(0.72)
                            } else {
                                T.panel_raised
                            })
                            .min_size(vec2(46.0, 26.0)),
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
                            // Armar captura al arranger (Bitwig): no detiene transporte.
                            // Si ya hay clips sonando, se capturan desde ahora.
                            shared.arranger_capture.store(true, std::sync::atomic::Ordering::Relaxed);
                            let now_tick = shared.capture_tick.load(std::sync::atomic::Ordering::Relaxed);
                            let n_tracks = { shared.state.lock().unwrap().tracks.len() };
                            for t in 0..n_tracks {
                                let scene = shared.rt.active_scene(t);
                                if let Some(sc) = scene {
                                    let playing_now = matches!(shared.rt.clip_state(t, sc as usize), lanzadera_core::ClipState::Playing);
                                    if playing_now {
                                        shared.apply_arranger_capture(lanzadera_engine::capture::CaptureEvent {
                                            track: t as u8,
                                            scene: sc as u8,
                                            at_tick: now_tick,
                                            kind: lanzadera_engine::capture::CAPTURE_START,
                                        });
                                    }
                                }
                            }
                            self.msg = if playing {
                                "Captura al arranger armada (grabando lo que ya suena)".into()
                            } else {
                                "Captura al arranger armada (inicia con Play o lanzando escena)".into()
                            };
                        }
                    }
                    let rec_tip = if arranger {
                        if master_rec { "Detener y guardar la captura en WAV estéreo" }
                        else { "REC global: graba la mezcla en vivo (estéreo) a un archivo WAV" }
                    } else if arrange_armed {
                        "Desarmar captura de improvisación al arranger"
                    } else {
                        "Armar captura: grabará lanzamientos de escenas de Clip Launch en el Arranger (inicia con Play o al lanzar escena)"
                    };
                    if rec_btn.hovered() { self.hover_hint = rec_tip.into(); }
                    rec_btn.on_hover_text(rec_tip);
                    // Bitwig «Switch playback to Arranger» (global): el Arranger recupera todas las pistas.
                    let to_arr = ui
                        .add(
                            egui::Button::new(egui::RichText::new("→A").size(12.0))
                                .fill(T.panel_raised)
                                .min_size(vec2(32.0, 26.0)),
                        )
                        .on_hover_text("Cambiar la reproducción de todas las pistas al Arranger");
                    if to_arr.clicked() {
                        shared.edit(|st| {
                            for tr in st.tracks.iter_mut() {
                                tr.source_mode = lanzadera_core::TrackSourceMode::Arranger;
                            }
                        });
                        self.msg = "Reproducción devuelta al Arranger".into();
                    }
                    if to_arr.hovered() { self.hover_hint = "Switch playback to Arranger (todas las pistas)".into(); }
                    if arranger && master_rec {
                        let secs = (self.now - self.master_rec_started_at).max(0.0);
                        ui.label(
                            egui::RichText::new(format!(
                                "{:02}:{:02}",
                                (secs as u64) / 60,
                                (secs as u64) % 60
                            ))
                            .size(10.0)
                            .color(T.clip_rec),
                        );
                    } else if !arranger && arrange_armed {
                        ui.label(egui::RichText::new("ARM").size(10.0).color(T.clip_rec));
                    }

                    // Overdub: OFF = grabación libre (el largo lo decide el músico), ON = loop fijo.
                    let overdub = {
                        shared
                            .state
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .overdub
                    };
                    let od_resp = ui.add(
                        egui::Button::new(egui::RichText::new("⟳").size(13.0))
                            .fill(if overdub {
                                T.accent_gold.gamma_multiply(0.55)
                            } else {
                                T.panel_raised
                            })
                            .min_size(vec2(36.0, 26.0)),
                    );
                    if od_resp.clicked() {
                        shared.edit(|st| st.overdub = !st.overdub);
                    }
                    od_resp.on_hover_text(if overdub {
                        "Overdub ON: graba en loop fijo (sobreescribe al ciclar)"
                    } else {
                        "Overdub OFF: grabación libre, el largo lo decide el músico"
                    });

                    // Metrónomo (click izq: on/off, click der: menú de modo/subdivisión)
                    let metro_resp = ui.add(
                        egui::Button::new(egui::RichText::new("MET").size(13.0))
                            .fill(if metronome {
                                T.accent_gold.gamma_multiply(0.55)
                            } else {
                                T.panel_raised
                            })
                            .min_size(vec2(36.0, 26.0)),
                    );
                    if metro_resp.clicked() {
                        cmds.push(ControlCmd::ToggleMetronome);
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
                        let mut changed = false;
                        let (cur_mode, cur_sub) = {
                            let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
                            (st.metronome_mode, st.metronome_subdiv)
                        };
                        if mode != cur_mode || subdiv != cur_sub {
                            changed = true;
                        }
                        if changed {
                            shared.edit(|st| {
                                st.metronome_mode = mode;
                                st.metronome_subdiv = subdiv;
                                st.metronome = mode != 2;
                            });
                        }
                    });
                    if metronome {
                        let (mode, subdiv) = {
                            let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
                            (st.metronome_mode, st.metronome_subdiv)
                        };
                        let sfx = match subdiv {
                            2 => "1/16",
                            3 => "1/32",
                            1 => "1/8",
                            _ => "1/4",
                        };
                        let mfx = match mode {
                            1 => "REC",
                            2 => "OFF",
                            _ => "ON",
                        };
                        ui.label(
                            egui::RichText::new(format!("MET {} {}", mfx, sfx))
                                .size(9.0)
                                .color(T.accent_gold),
                        );
                    }

                    ui.separator();

                    // Tempo: knob analógico + display calculadora
                    let mut bpm_f = tempo as f32;
                    let bpm_resp = ui.allocate_ui_with_layout(
                        vec2(0.0, 30.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            ui.label(egui::RichText::new("BPM").size(10.0).color(T.text_dim));
                            if widgets::knob(ui, &mut bpm_f, 20.0, 666.0, 120.0, "") {
                                cmds.push(ControlCmd::SetTempo { bpm: bpm_f });
                            }
                            let bpm_text = format!("{:05.1}", bpm_f.clamp(20.0, 666.0));
                            let (lcd_rect, _) =
                                ui.allocate_exact_size(vec2(52.0, 24.0), Sense::hover());
                            ui.painter().rect_filled(
                                lcd_rect,
                                Rounding::same(3.0),
                                Color32::from_rgb(28, 38, 28),
                            );
                            ui.painter().rect_stroke(
                                lcd_rect,
                                Rounding::same(3.0),
                                Stroke::new(1.0, Color32::from_rgb(70, 90, 70)),
                            );
                            ui.painter().text(
                                lcd_rect.center(),
                                Align2::CENTER_CENTER,
                                bpm_text,
                                FontId::monospace(14.0),
                                Color32::from_rgb(140, 255, 140),
                            );
                        },
                    );
                    let _ = bpm_resp;

                    ui.separator();

                    // Quantize global
                    ui.allocate_ui_with_layout(
                        vec2(0.0, 30.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            ui.label(egui::RichText::new("Q").size(10.0).color(T.text_dim));
                            let mut q_mut = q;
                            egui::ComboBox::from_id_source("quantize_global")
                                .width(90.0)
                                .selected_text(q_label(q))
                                .show_ui(ui, |ui| {
                                    for (qq, lbl) in Q_LIST {
                                        ui.selectable_value(&mut q_mut, qq, lbl);
                                    }
                                });
                            if q_mut != q {
                                new_q = Some(q_mut);
                            }
                        },
                    );

                    ui.separator();

                    // ── Vistas (toggle de paneles) ──
                    if window_toggle(
                        ui,
                        WindowGlyph::Inspector,
                        "Inspector",
                        self.windows.inspector_visible,
                        &mut self.hover_hint,
                    ) {
                        self.windows.inspector_visible = !self.windows.inspector_visible;
                    }
                    if window_toggle(
                        ui,
                        WindowGlyph::ClipLaunch,
                        "Clip Launch",
                        self.windows.clip_launch_visible,
                        &mut self.hover_hint,
                    ) {
                        self.windows.clip_launch_visible = !self.windows.clip_launch_visible;
                    }
                    if window_toggle(ui, WindowGlyph::Mixer, "Mixer", self.windows.mixer_visible, &mut self.hover_hint) {
                        self.windows.mixer_visible = !self.windows.mixer_visible;
                    }
                    let groove_on = shared
                        .caja_sched
                        .enabled
                        .load(std::sync::atomic::Ordering::Relaxed);
                    let groove_tip = if groove_on {
                        "Groove Machine (ON) — abrir/cerrar (MK3: MASCHINE)"
                    } else {
                        "Abrir Groove Machine (MK3: MASCHINE)"
                    };
                    if window_toggle(
                        ui,
                        WindowGlyph::Groove,
                        groove_tip,
                        self.windows.groove_machine_visible,
                        &mut self.hover_hint,
                    ) {
                        let v = !self.windows.groove_machine_visible;
                        self.windows.groove_machine_visible = v;
                        if v {
                            shared
                                .caja_sched
                                .enabled
                                .store(true, std::sync::atomic::Ordering::Relaxed);
                        }
                        shared
                            .groove_machine_visible
                            .store(v, std::sync::atomic::Ordering::Relaxed);
                    }
                    if window_toggle(
                        ui,
                        WindowGlyph::Browser,
                        "Browser",
                        self.windows.browser_visible,
                        &mut self.hover_hint,
                    ) {
                        self.windows.browser_visible = !self.windows.browser_visible;
                    }
                    if window_toggle(ui, WindowGlyph::PianoRoll, "Piano Roll", self.roll.open, &mut self.hover_hint) {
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

                    // Historial + edición + masters, en la misma fila que el resto.
                    ui.separator();
                    let can_undo = !self.undo_stack.is_empty();
                    let can_redo = !self.redo_stack.is_empty();
                    if op_button(ui, OpGlyph::Undo, can_undo, "Deshacer (Ctrl+Z)") {
                        do_undo = true;
                    }
                    if op_button(
                        ui,
                        OpGlyph::Redo,
                        can_redo,
                        "Rehacer (Ctrl+Y / Ctrl+Mayús+Z)",
                    ) {
                        do_redo = true;
                    }
                    if op_button(ui, OpGlyph::Cut, has_clip, "Cortar clip (Ctrl+X)") {
                        do_cut = true;
                    }
                    if op_button(ui, OpGlyph::Copy, has_clip, "Copiar clip (Ctrl+C)") {
                        do_copy = true;
                    }
                    if op_button(ui, OpGlyph::Paste, can_paste, "Pegar clip (Ctrl+V)") {
                        do_paste = true;
                    }
                    if op_button(ui, OpGlyph::Duplicate, has_clip, "Duplicar clip (Ctrl+D)") {
                        do_dup = true;
                    }
                    if op_button(ui, OpGlyph::Delete, has_clip, "Eliminar clip (Supr)") {
                        do_del = true;
                    }

                    ui.separator();

                    // Masters analógicos: general y Groove Machine.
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
                    // REC master estéreo (improvisación Clip Launch)
                    let master_rec = shared.master_rec_active.load(std::sync::atomic::Ordering::Relaxed);
                    let rec_col = if master_rec { T.state_rec } else { T.panel_raised };
                    let rec_btn = ui.add(egui::Button::new(egui::RichText::new("● REC").size(9.0).color(if master_rec { egui::Color32::WHITE } else { T.text_dim })).fill(rec_col).min_size(egui::vec2(44.0, 18.0)));
                    if rec_btn.on_hover_text("Grabar mezcla estéreo (WAV) de la improvisación").clicked() {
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
                    if master_rec {
                        let secs = (self.now - self.master_rec_started_at).max(0.0);
                        ui.label(egui::RichText::new(format!("{:02}:{:02}", (secs as u64)/60, (secs as u64)%60)).size(9.0).color(T.clip_rec));
                        ui.label(egui::RichText::new(self.master_rec_path.rsplit('/').next().unwrap_or(&self.master_rec_path)).size(9.0).color(T.text_dim)).on_hover_text(format!("Ruta WAV: {}", self.master_rec_path));
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let xruns = shared.xruns.load(std::sync::atomic::Ordering::Relaxed);
                        let dsp = shared.dsp_load_permille.load(std::sync::atomic::Ordering::Relaxed) as f32 / 10.0;
                        let pdc = shared.pdc_samples.load(std::sync::atomic::Ordering::Relaxed);
                        let pdc_applied = shared.pdc_applied_samples.load(std::sync::atomic::Ordering::Relaxed);
                        let dsp_col = if dsp < 60.0 { T.accent_green } else if dsp < 85.0 { T.accent_gold } else { T.clip_rec };
                        ui.label(egui::RichText::new(format!("DSP {:.0}%", dsp)).size(10.0).color(dsp_col))
                            .on_hover_text("Carga DSP estimada (tiempo de proceso / tiempo de bloque)");
                        let pdc_txt = if pdc != pdc_applied { format!("PDC {}!{}", pdc_applied, pdc) } else { format!("PDC {}", pdc) };
                        ui.label(egui::RichText::new(pdc_txt).size(10.0).color(if pdc != pdc_applied { T.clip_rec } else if pdc > 0 { T.accent_gold } else { T.text_dim }))
                            .on_hover_text("Compensación de latencia (samples). Si muestra A!B, la latencia reportada cambió y hay que reiniciar audio para aplicar PDC real.");
                        if xruns > 0 {
                            ui.label(egui::RichText::new(format!("XRUN {}", xruns)).size(10.0).color(T.clip_rec))
                                .on_hover_text("Conteo de errores/xruns reportados por el backend de audio");
                        }
                        ui.label(
                            egui::RichText::new(if audio_on {
                                "● AUDIO"
                            } else {
                                "○ SIN AUDIO"
                            })
                            .size(10.0)
                            .color(if audio_on {
                                T.accent_green
                            } else {
                                T.text_dim
                            }),
                        );
                        let status = match &*shared.status.lock().unwrap() {
                            LoadStatus::Idle => String::new(),
                            LoadStatus::Loading { .. } => "Cargando…".into(),
                            LoadStatus::Ready => String::new(),
                            LoadStatus::Error(e) => format!("⚠ {}", e),
                        };
                        if !status.is_empty() {
                            ui.label(egui::RichText::new(status).color(T.clip_rec).size(10.0));
                        }
                    });
                });

                // Fila ayuda contextual (hover): abajo de LAZADERA, arriba de Proyecto.
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    let ctx_hint = ctx.data(|d| d.get_temp::<String>(egui::Id::new("hover_hint"))).unwrap_or_default();
                    let hint = if !self.hover_hint.is_empty() { self.hover_hint.clone() }
                        else if !ctx_hint.is_empty() { ctx_hint }
                        else { " ".to_string() };
                    let active = hint.trim().len() > 0;
                    ui.label(
                        egui::RichText::new(hint)
                            .size(9.0)
                            .color(if active { T.accent_gold } else { T.text_dim.gamma_multiply(0.25) }),
                    );
                });
                self.hover_hint.clear();
                ctx.data_mut(|d| d.remove::<String>(egui::Id::new("hover_hint")));

                // Fila 2: nombre del proyecto + último mensaje
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Proyecto").size(10.0).color(T.text_dim));
                    ui.label(
                        egui::RichText::new(format!(
                            "{}{}",
                            self.project_name(),
                            if self.dirty { " *" } else { "" }
                        ))
                        .size(11.0)
                        .strong()
                        .color(T.text_bright),
                    )
                    .on_hover_text(self.project_path.clone());
                    if !self.msg.is_empty() {
                        ui.label(egui::RichText::new(&self.msg).color(T.accent).size(11.0));
                    }
                });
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
    }
}
