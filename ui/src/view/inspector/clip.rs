use super::super::*;

impl SessionView {
    pub(in crate::view) fn inspector_clip_body(
        &mut self,
        ui: &mut egui::Ui,
        shared: &SessionShared,
    ) {
        let mut clip_edit: Option<(usize, usize, Clip)> = None;
        // t, lo, mid, hi, mid_f, mid_q, hpf_on, lpf_on, hpf_hz, lpf_hz
        let mut eq_edit: Option<(usize, f32, f32, f32, f32, f32, bool, bool, f32, f32)> = None;
        let mut input_edit: Option<(usize, Option<String>)> = None;
        let mut open_modal = None;
        let mut open_roll = None;
        let plugin_load: Option<(usize, String)> = None; // el botón Cargar ya no existe
        let mut plugin_clear: Option<usize> = None;
        let mut track_cmds: Vec<ControlCmd> = Vec::new();
        {
            ui.heading("Inspector");
            let (sel, sel_track, sel_scene) = {
                let st = shared.state.lock().unwrap();
                (st.selected_clip, st.selected_track, st.selected_scene)
            };
            let track_focus = matches!(self.inspector_focus, InspectorFocus::Track);
            // Con foco de pista (clic en la cabecera del Clip Launch o en un
            // strip del mixer) manda `selected_track`, no el clip que quedó
            // seleccionado antes: si no, se editaban los parámetros de otra pista.
            let (t, s) = inspector_target(sel, sel_track, sel_scene, track_focus);
            let (mut track_name, track_color, mut scene_name) = {
                let st = shared.state.lock().unwrap();
                let tr = st.tracks.get(t);
                let sc = st.scenes.get(s);
                (
                    tr.map(|tr| tr.name.clone())
                        .unwrap_or_else(|| format!("Pista {}", t + 1)),
                    tr.map(|tr| tr.color).unwrap_or([90, 160, 220]),
                    sc.map(|sc| sc.name.clone())
                        .unwrap_or_else(|| format!("Escena {}", s + 1)),
                )
            };
            let mut track_name_changed = false;
            let mut scene_name_changed = false;
            let mut track_color_changed: Option<[u8; 3]> = None;
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Pista").size(11.0).color(theme().text_dim));
                track_name_changed |= ui
                    .add(egui::TextEdit::singleline(&mut track_name).desired_width(120.0))
                    .changed();
                ui.label(egui::RichText::new("·").size(11.0).color(theme().text_dim));
                ui.label(egui::RichText::new("Escena").size(11.0).color(theme().text_dim));
                scene_name_changed |= ui
                    .add(egui::TextEdit::singleline(&mut scene_name).desired_width(120.0))
                    .changed();
            });
            if track_name_changed {
                shared.edit(|st| {
                    if let Some(tr) = st.tracks.get_mut(t) {
                        tr.name = track_name.clone();
                    }
                });
            }
            if scene_name_changed {
                shared.edit(|st| {
                    if let Some(sc) = st.scenes.get_mut(s) {
                        sc.name = scene_name.clone();
                    }
                });
            }
            // PDC/latencia reportada (Fase 2)
            let t_lat = shared
                .track_latency_samples
                .get(t)
                .map(|a| a.load(std::sync::atomic::Ordering::Relaxed))
                .unwrap_or(0);
            let pdc_max = shared
                .pdc_samples
                .load(std::sync::atomic::Ordering::Relaxed);
            let pdc_comp = pdc_max.saturating_sub(t_lat);
            ui.label(
                egui::RichText::new(format!("Latencia plugin: {} smp · compensa +{} smp (PDC {})", t_lat, pdc_comp, pdc_max))
                    .size(9.0)
                    .color(theme().text_dim),
            ).on_hover_text("Latencia reportada por plugins de la pista y compensación aplicada por PDC (requiere reiniciar audio tras cambios de plugins).");
            if track_focus || sel.is_none() || self.inspector_focus == InspectorFocus::Track {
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
                let pal_id = egui::Id::new("track_color_palette_idx");
                let mut pal_idx = ui.ctx().data(|d| d.get_temp::<usize>(pal_id)).unwrap_or(0);
                pal_idx = pal_idx.min(palettes.len() - 1);

                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("Color pista")
                            .size(10.0)
                            .color(theme().text_dim),
                    );
                    egui::ComboBox::from_id_source("track_color_palette_combo")
                        .width(90.0)
                        .selected_text(palettes[pal_idx].0)
                        .show_ui(ui, |ui| {
                            for (i, (name, _)) in palettes.iter().enumerate() {
                                if ui.selectable_value(&mut pal_idx, i, *name).clicked() {
                                    ui.ctx().data_mut(|d| d.insert_temp(pal_id, i));
                                }
                            }
                        });
                    if crate::icons::small_icon_button(
                        ui,
                        crate::icons::Icon::ChevronLeft,
                        "Paleta anterior",
                    )
                    .clicked()
                    {
                        pal_idx = if pal_idx == 0 {
                            palettes.len() - 1
                        } else {
                            pal_idx - 1
                        };
                        ui.ctx().data_mut(|d| d.insert_temp(pal_id, pal_idx));
                    }
                    if crate::icons::small_icon_button(
                        ui,
                        crate::icons::Icon::ChevronRight,
                        "Paleta siguiente",
                    )
                    .clicked()
                    {
                        pal_idx = (pal_idx + 1) % palettes.len();
                        ui.ctx().data_mut(|d| d.insert_temp(pal_id, pal_idx));
                    }
                });
                ui.ctx().data_mut(|d| d.insert_temp(pal_id, pal_idx));
                let palette = palettes[pal_idx].1;
                // 2 filas de 6
                for row in 0..2 {
                    ui.horizontal(|ui| {
                        ui.add_space(58.0);
                        for col_i in 0..6 {
                            let col = palette[row * 6 + col_i];
                            let c32 = egui::Color32::from_rgb(col[0], col[1], col[2]);
                            let selected = col == track_color;
                            let (rect, resp) = ui
                                .allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::click());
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
                            if resp.on_hover_text("Color de pista").clicked() {
                                track_color_changed = Some(col);
                            }
                        }
                    });
                }
                if let Some(col) = track_color_changed {
                    shared.edit(|st| {
                        if let Some(tr) = st.tracks.get_mut(t) {
                            tr.color = col;
                        }
                    });
                }
            }
            ui.separator();
            if track_focus {
                ui.label(
                    egui::RichText::new(format!("Pista: {}", track_name))
                        .size(14.0)
                        .strong()
                        .color(theme().text_bright),
                );
                ui.label(
                    egui::RichText::new("Parámetros de pista")
                        .size(11.0)
                        .strong()
                        .color(theme().accent_gold),
                );

                let (mut vol, mut pan, mute, solo, arm, mut send) = {
                    let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
                    let tr = st.tracks.get(t);
                    (
                        tr.map(|tr| tr.volume).unwrap_or(1.0),
                        tr.map(|tr| tr.pan).unwrap_or(0.0),
                        tr.map(|tr| tr.mute).unwrap_or(false),
                        tr.map(|tr| tr.solo).unwrap_or(false),
                        tr.map(|tr| tr.arm).unwrap_or(false),
                        tr.map(|tr| tr.sends[0]).unwrap_or(0.0),
                    )
                };
                let level = shared.rt.peak(t);
                let (shown, hold, clip) = self.inspector_meter_state(ui.ctx(), t, level);
                let meter_scale = self.meter_scale;
                let eff_vol = shared.rt.mod_volume(t);
                let eff_pan = shared.rt.mod_pan(t);
                let level_db = Self::inspector_db_text(shown);
                let hold_db = Self::inspector_db_text(hold);
                let mut clear_clip = false;
                ui.horizontal(|ui| {
                    if widgets::fader_inspector(
                        ui,
                        &mut vol,
                        140.0,
                        shown,
                        Some(eff_vol),
                        meter_scale,
                        hold,
                        clip,
                    ) {
                        track_cmds.push(ControlCmd::SetVolume {
                            track: t as u8,
                            value: vol,
                        });
                    }
                    ui.vertical(|ui| {
                        ui.add_space(6.0);
                        if widgets::knob_with_effective(
                            ui,
                            &mut pan,
                            -1.0,
                            1.0,
                            0.0,
                            "Pan",
                            Some(eff_pan),
                        ) {
                            track_cmds.push(ControlCmd::SetPan {
                                track: t as u8,
                                value: pan,
                            });
                        }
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
                    });
                });
                if clear_clip {
                    self.inspector_clear_clip(t);
                }
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if ui
                        .add(
                            egui::Button::new(egui::RichText::new("M").size(11.0))
                                .fill(if mute {
                                    theme().state_trigger.gamma_multiply(0.85)
                                } else {
                                    theme().panel_raised
                                })
                                .min_size(vec2(28.0, 20.0)),
                        )
                        .clicked()
                    {
                        track_cmds.push(ControlCmd::ToggleMute { track: t as u8 });
                    }
                    if ui
                        .add(
                            egui::Button::new(egui::RichText::new("S").size(11.0))
                                .fill(if solo {
                                    theme().state_stop.gamma_multiply(0.85)
                                } else {
                                    theme().panel_raised
                                })
                                .min_size(vec2(28.0, 20.0)),
                        )
                        .clicked()
                    {
                        track_cmds.push(ControlCmd::ToggleSolo { track: t as u8 });
                    }
                    if ui
                        .add(
                            egui::Button::new(egui::RichText::new("R").size(11.0))
                                .fill(if arm {
                                    theme().clip_rec.gamma_multiply(0.7)
                                } else {
                                    theme().panel_raised
                                })
                                .min_size(vec2(28.0, 20.0)),
                        )
                        .on_hover_text("Armar para grabar")
                        .clicked()
                    {
                        track_cmds.push(ControlCmd::ToggleArm { track: t as u8 });
                    }
                });
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("FX S1").size(10.0).color(theme().accent));
                    if ui
                        .add(egui::Slider::new(&mut send, 0.0..=1.0).show_value(false))
                        .changed()
                    {
                        track_cmds.push(ControlCmd::SetSend {
                            track: t as u8,
                            send: 0,
                            value: send,
                        });
                    }
                });
                ui.label(
                    egui::RichText::new(
                        "EQ, entrada de audio, instrumento y cadenas FX más abajo.",
                    )
                    .size(9.0)
                    .color(theme().text_dim),
                );
            } else if let Some((_ct, _cs)) = sel {
                let clip = {
                    shared
                        .state
                        .lock()
                        .unwrap()
                        .tracks
                        .get(t)
                        .and_then(|tr| tr.clips.get(s))
                        .cloned()
                        .flatten()
                };
                if let Some(mut c) = clip {
                    let mut changed = false;
                    ui.label(
                        egui::RichText::new("Clip")
                            .size(11.0)
                            .strong()
                            .color(theme().text_bright),
                    );
                    ui.horizontal(|ui| {
                        ui.label("Nombre");
                        self.row_help(ui, "Clip · Nombre: cómo se muestra en la celda del launcher.");
                        changed |= ui.text_edit_singleline(&mut c.name).changed();
                    });
                    ui.horizontal(|ui| {
                        ui.label("Mute");
                        self.row_help(ui, "Clip · Mute: el clip sigue su curso pero no suena.");
                        changed |= ui.checkbox(&mut c.muted, "Silenciado").changed();
                    });
                    ui.horizontal(|ui| {
                        ui.label("Loop (compases)");
                        self.row_help(ui, "Clip · Loop: largo del clip en compases (1 a 255). Para mover el inicio usa la barra de loop del Piano Roll.");
                        changed |= ui
                            .add(egui::DragValue::new(&mut c.loop_bars).range(1..=255))
                            .changed();
                    });
                    ui.horizontal(|ui| {
                        ui.label("Loop activo");
                        self.row_help(ui, "Clip · Loop activo: activado = solo suena el rango de la barra de loop del Piano Roll. Desactivado = suena el clip completo.");
                        changed |= ui
                            .checkbox(&mut c.loop_enabled, "Respetar barra de loop")
                            .changed();
                    });
                    ui.horizontal(|ui| {
                        ui.label("Repeticiones (0=∞)");
                        self.row_help(ui, "Clip · Repeticiones: vueltas que suena antes de detenerse o aplicar Follow. 0 = sin fin.");
                        changed |= ui
                            .add(egui::DragValue::new(&mut c.loop_count).range(0..=64))
                            .changed();
                    });
                    // Loop steps (patrón por pasadas 1..8)
                    ui.horizontal(|ui| {
                        ui.label("Pasos loop");
                        self.row_help(ui, "Clip · Pasos loop: patrón por vueltas (1 a 8). Con 2 o más eliges en qué vueltas suena y en cuáles calla.");
                        let mut len = c.loop_steps.len as i32;
                        let resp = ui.add(egui::DragValue::new(&mut len).range(1..=8));
                        if resp.changed() {
                            c.loop_steps.set_len(len as u8);
                            changed = true;
                        }
                        resp.on_hover_text("1 = loop constante. 2-8 = patrón por pasadas (suena/calla en cada vuelta).");
                    });
                    {
                        let n = c.loop_steps.len.clamp(1, 8) as usize;
                        if n > 1 {
                            ui.horizontal_wrapped(|ui| {
                                ui.label("Patrón:");
                                for i in 0..n {
                                    let on = (c.loop_steps.mask >> i) & 1 == 1;
                                    let label = format!("{}", i + 1);
                                    let btn = egui::Button::new(egui::RichText::new(label).size(11.0).color(
                                        if on { theme().text_primary } else { theme().text_dim }
                                    )).fill(if on { theme().accent } else { theme().surface_2 });
                                    if ui.add(btn).on_hover_text(if on { format!("Paso {}: suena (click para silenciar)", i + 1) } else { format!("Paso {}: silencio (click para activar)", i + 1) }).clicked() {
                                        if c.loop_steps.toggle(i as u8) {
                                            changed = true;
                                        }
                                    }
                                    // filas de 4: horizontal_wrapped se encarga del wrap natural
                                }
                            });
                            ui.label(egui::RichText::new("Nota: al pasar/capturar al arranger se usa el loop completo.").size(9.0).color(theme().text_dim));
                        }
                    }
                    ui.horizontal(|ui| {
                        ui.label("Quantize");
                        self.row_help(ui, "Clip · Quantize: momento en que arranca o se detiene al lanzarlo (por ejemplo, al próximo compás).");
                        egui::ComboBox::from_id_source("clip_q")
                            .selected_text(q_label(c.quantize))
                            .show_ui(ui, |ui| {
                                for (q, lbl) in Q_LIST {
                                    changed |=
                                        ui.selectable_value(&mut c.quantize, q, lbl).changed();
                                }
                            });
                    });
                    ui.horizontal(|ui| {
                        ui.label("Launch");
                        self.row_help(ui, "Clip · Launch: cómo responde al botón (Trigger lanza; los otros modos cambian qué pasa al pulsar o soltar).");
                        egui::ComboBox::from_id_source("clip_launch")
                            .selected_text(format!("{:?}", c.launch_mode))
                            .show_ui(ui, |ui| {
                                for m in [
                                    LaunchMode::Trigger,
                                    LaunchMode::Toggle,
                                    LaunchMode::Gate,
                                    LaunchMode::Legato,
                                    LaunchMode::Repeat,
                                ] {
                                    changed |= ui
                                        .selectable_value(&mut c.launch_mode, m, format!("{:?}", m))
                                        .changed();
                                }
                            });
                    });
                    ui.horizontal(|ui| {
                        ui.label("Follow");
                        self.row_help(ui, "Clip · Follow: qué se lanza solo cuando este clip termina sus repeticiones.");
                        // El destino elegido se conserva al reabrir el combo.
                        let jump_dest = match c.follow_action {
                            FollowAction::JumpTo(n) => n,
                            _ => 0,
                        };
                        egui::ComboBox::from_id_source("clip_follow")
                            .selected_text(follow_label(c.follow_action))
                            .show_ui(ui, |ui| {
                                for f in [
                                    FollowAction::None,
                                    FollowAction::Next,
                                    FollowAction::Previous,
                                    FollowAction::First,
                                    FollowAction::Last,
                                    FollowAction::Stop,
                                    FollowAction::Random,
                                    FollowAction::Again,
                                    FollowAction::JumpTo(jump_dest),
                                ] {
                                    changed |= ui
                                        .selectable_value(&mut c.follow_action, f, follow_label(f))
                                        .changed();
                                }
                            });
                        if let FollowAction::JumpTo(n) = c.follow_action {
                            let max = lanzadera_core::MAX_SCENES as i32 - 1;
                            let mut dest = n as i32;
                            if ui
                                .add(
                                    egui::DragValue::new(&mut dest)
                                        .range(0..=max)
                                        .speed(0.2)
                                        .prefix("→ escena "),
                                )
                                .changed()
                            {
                                c.follow_action = FollowAction::JumpTo(dest.clamp(0, max) as u8);
                                changed = true;
                            }
                        }
                    });

                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new("Random / Seed")
                            .size(11.0)
                            .strong()
                            .color(theme().text_bright),
                    );
                    ui.horizontal(|ui| {
                        ui.label("Seed");
                        self.row_help(ui, "Clip · Seed: fija el azar de las notas con probabilidad. La misma semilla repite el mismo resultado.");
                        let mut seed = c.seed as i64;
                        if ui
                            .add(
                                egui::DragValue::new(&mut seed)
                                    .range(0..=i64::MAX)
                                    .prefix("#"),
                            )
                            .changed()
                        {
                            c.seed = seed.max(0) as u64;
                            changed = true;
                        }
                    });
                    ui.label(egui::RichText::new("Seed afecta chance de notas MIDI en reproducción. Shuffle/Accent son globales en Groove; fades/crossfades de Arranger no aplican literal aquí.").size(9.0).color(theme().text_dim));
                    if c.probability < 1.0 {
                        ui.label(
                            egui::RichText::new(
                                "Legacy: clip probability detectada; migra a Chance de notas.",
                            )
                            .size(10.0)
                            .color(theme().accent_hot),
                        );
                        if ui.small_button("Aplicar prob. clip a notas").clicked() {
                            for n in &mut c.midi_notes {
                                n.probability *= c.probability;
                            }
                            c.probability = 1.0;
                            changed = true;
                        }
                    }

                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new("Audio / MIDI")
                            .size(11.0)
                            .strong()
                            .color(theme().text_bright),
                    );
                    // C2: vista de ondas del clip (picos del loader + playhead).
                    if c.audio_path.is_some() || !c.midi_notes.is_empty() {
                        if let Some(sd) = shared.samples.load(t, s).filter(|sd| {
                            sd.peaks.iter().any(|&p| p > 0.0005) || c.midi_notes.is_empty()
                        }) {
                            let lt = (c.loop_bars.max(1) as u32 * TICKS_PER_BAR as u32).max(1);
                            let head = if shared.rt.active_scene(t) == Some(s as u8) {
                                Some((shared.rt.playhead(t) as f32 / lt as f32).clamp(0.0, 1.0))
                            } else {
                                None
                            };
                            let ch = sd.channels.max(1) as usize;
                            let frames = sd.data.len() / ch;
                            let secs = frames as f32 / sd.sample_rate.max(1) as f32;
                            let pmax = sd.peaks.iter().fold(0.0f32, |a, &b| a.max(b));
                            let fallback;
                            let peaks: &[f32] = if pmax > 0.0 {
                                &sd.peaks
                            } else {
                                fallback =
                                    crate::waveform::overview_from_samples(&sd.data, ch, 256);
                                &fallback
                            };
                            crate::waveform::view(ui, peaks, 72.0, head);
                            ui.label(
                                egui::RichText::new(format!(
                                    "{:.2} s · {} ch · {} muestras · pico {:.2}",
                                    secs, ch, frames, pmax
                                ))
                                .size(9.0)
                                .color(theme().text_dim),
                            );
                        }
                    }
                    // Clip MIDI (o audio mudo): envolvente de las notas.
                    if !c.midi_notes.is_empty() {
                        let audio_ok = shared
                            .samples
                            .load(t, s)
                            .map(|sd| sd.peaks.iter().any(|&p| p > 0.0005))
                            .unwrap_or(false);
                        if !audio_ok {
                            let lt = (c.loop_bars.max(1) as u32 * TICKS_PER_BAR as u32).max(1);
                            let head = if shared.rt.active_scene(t) == Some(s as u8) {
                                Some((shared.rt.playhead(t) as f32 / lt as f32).clamp(0.0, 1.0))
                            } else {
                                None
                            };
                            let pk = crate::waveform::overview_from_notes(&c.midi_notes, lt, 256);
                            crate::waveform::view(ui, &pk, 72.0, head);
                            ui.label(
                                egui::RichText::new(format!("MIDI · {} notas", c.midi_notes.len()))
                                    .size(9.0)
                                    .color(theme().text_dim),
                            );
                        }
                    }
                    if let Some(p) = &c.audio_path {
                        ui.label(
                            egui::RichText::new(format!("🎵 {}", trunc(p, 26)))
                                .size(10.0)
                                .color(theme().text_dim),
                        );
                        let mut rate = c.playback_rate;
                        if ui
                            .add(
                                egui::DragValue::new(&mut rate)
                                    .speed(0.01)
                                    .range(0.25..=4.0)
                                    .prefix("Rate ")
                                    .suffix("x"),
                            )
                            .on_hover_text(
                                "Velocidad de reproducción del clip de audio (base stretch)",
                            )
                            .changed()
                        {
                            c.playback_rate = rate;
                            changed = true;
                        }
                        let mut pp = c.preserve_pitch;
                        if ui
                            .checkbox(&mut pp, "Preservar tono")
                            .on_hover_text("Preserve-pitch (WSOLA) al cambiar rate")
                            .changed()
                        {
                            c.preserve_pitch = pp;
                            changed = true;
                        }
                        ui.separator();
                        ui.label(
                            egui::RichText::new(format!("Warp markers ({})", c.warp_markers.len()))
                                .size(10.0)
                                .color(theme().text_dim),
                        );
                        ui.horizontal(|ui| {
                            if ui.small_button("+M").clicked() {
                                c.warp_markers
                                    .push(lanzadera_core::arrangement::WarpMarker {
                                        source_tick: 0,
                                        local_tick: 0,
                                    });
                                changed = true;
                            }
                            if ui.small_button("-M").clicked() {
                                c.warp_markers.pop();
                                changed = true;
                            }
                            if ui.small_button("Limpiar").clicked() {
                                c.warp_markers.clear();
                                changed = true;
                            }
                        });
                        let mut del = None;
                        for (i, wm) in c.warp_markers.iter_mut().enumerate() {
                            ui.horizontal(|ui| {
                                ui.label(format!("#{}", i + 1));
                                let mut lt = wm.local_tick as i64;
                                let mut stt = wm.source_tick as i64;
                                if ui
                                    .add(
                                        egui::DragValue::new(&mut lt)
                                            .speed(10)
                                            .prefix("loc ")
                                            .suffix("t"),
                                    )
                                    .changed()
                                {
                                    wm.local_tick = lt.max(0) as u64;
                                    changed = true;
                                }
                                if ui
                                    .add(
                                        egui::DragValue::new(&mut stt)
                                            .speed(10)
                                            .prefix("src ")
                                            .suffix("t"),
                                    )
                                    .changed()
                                {
                                    wm.source_tick = stt.max(0) as u64;
                                    changed = true;
                                }
                                if ui.small_button("x").clicked() {
                                    del = Some(i);
                                }
                            });
                        }
                        if let Some(i) = del {
                            if i < c.warp_markers.len() {
                                c.warp_markers.remove(i);
                                changed = true;
                            }
                        }
                    }
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("📂 Cargar audio…").clicked() {
                            open_modal = Some((t, s, c.audio_path.clone()));
                        }
                        if c.audio_path.is_some() && ui.button("✂ Editar muestra").clicked() {
                            self.sample_editor.open_for(t, s);
                        }
                        if c.audio_path.is_some() && ui.button("⤢ Cuantizar inicio").on_hover_text("Ajusta el inicio del clip de audio al grid (corrige desfase de grabación)").clicked() {
                            let (tempo, global_q) = {
                                let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
                                (st.tempo, st.quantize)
                            };
                            let grid = if matches!(c.quantize, lanzadera_core::clip::Quantize::Immediate) { global_q } else { c.quantize };
                            c.quantize_audio_start_to_grid(tempo, grid);
                            changed = true;
                        }
                        if ui.button("Piano Roll").clicked() {
                            open_roll = Some((t, s));
                        }
                    });
                    ui.label(egui::RichText::new("C3 adaptado: sin Arranger literal. Loop/Seed/Chance se aplican al modelo launcher de Lanzadera.").size(9.0).color(theme().text_dim));
                    if changed {
                        clip_edit = Some((t, s, c));
                    }
                } else {
                    ui.label("Slot vacío — crea un clip o arrastra un WAV.");
                }
            } else {
                ui.label("Selecciona un clip (click derecho o click en slot vacío).");
            }
            ui.add_space(4.0);
            ui.separator();
            ui.add_space(4.0);
            {
                let mono = shared
                    .state
                    .lock()
                    .unwrap()
                    .tracks
                    .get(t)
                    .map(|tr| tr.mono)
                    .unwrap_or(false);
                let mut m = mono;
                if ui.checkbox(&mut m, "Mono (suma L+R)")
                    .on_hover_text("Para una entrada mono grabada en un solo canal: suena igual en ambos lados")
                    .changed()
                {
                    shared.edit(|st| { if let Some(tr) = st.tracks.get_mut(t) { tr.mono = m; } });
                }
            }
            if track_focus {
                let (has_audio_clip, has_input, cur, nfx_chain, fx_chain) = {
                    let st = shared.state.lock().unwrap();
                    let tr = st.tracks.get(t);
                    let has_audio_clip = tr
                        .map(|tr| tr.clips.iter().flatten().any(|c| c.audio_path.as_ref().map(|p| !p.trim().is_empty()).unwrap_or(false)))
                        .unwrap_or(false);
                    let has_input = tr
                        .and_then(|tr| tr.input_device.as_ref())
                        .map(|d| !d.trim().is_empty())
                        .unwrap_or(false);
                    let cur = tr.and_then(|tr| tr.plugin_path.clone());
                    let nfx = tr.map(|tr| tr.note_fx_chain.clone()).unwrap_or_default();
                    let fx = tr.map(|tr| tr.fx_chain.clone()).unwrap_or_default();
                    (has_audio_clip, has_input, cur, nfx, fx)
                };
                let audio_locked = has_audio_clip || has_input;
                if audio_locked {
                    ui.label(
                        egui::RichText::new("FX de pista (audio/entrada)")
                            .size(12.0)
                            .strong()
                            .color(theme().text_bright),
                    );
                    ui.label(egui::RichText::new("Pista con audio o entrada analógica/mic: instrumento MIDI y Note FX bloqueados; solo FX.").size(10.0).color(theme().text_dim));
                } else {
                    ui.label(
                        egui::RichText::new("Instrumento · Note FX · FX")
                            .size(12.0)
                            .strong()
                            .color(theme().text_bright),
                    );
                }
                if !lanzadera_engine::CLAP_ENABLED {
                    ui.label(
                        egui::RichText::new("Compila con --features clap")
                            .size(10.0)
                            .color(theme().text_dim),
                    );
                }
                if let Some(p) = &cur {
                    let is_native = lanzadera_core::is_native_sampler_path(Some(p));
                    let plugin_name = if is_native {
                        "Rhodes Sampler (nativo)"
                    } else {
                        lanzadera_core::plugin_stem(p)
                    };
                    ui.label(
                        egui::RichText::new(trunc(plugin_name, 28))
                            .size(10.0)
                            .color(theme().accent),
                    )
                    .on_hover_text(if is_native {
                        "Sampler de piano integrado en Lanzadera".to_string()
                    } else {
                        p.clone()
                    });
                    if is_native {
                        let (folder, stats, prog) = {
                            let st = shared.state.lock().unwrap();
                            let folder = st
                                .tracks
                                .get(t)
                                .map(|tr| tr.sampler.folder.clone())
                                .unwrap_or_default();
                            (folder, shared.sampler.stats(t), shared.sampler.progress(t))
                        };
                        ui.horizontal_wrapped(|ui| {
                            if ui.button("📂 Carpeta...").clicked() {
                                if let Some(path) = rfd::FileDialog::new().pick_folder() {
                                    shared.set_sampler_folder(t, path.to_string_lossy().into_owned());
                                }
                            }
                            if ui.button("📦 .multisample/.zip").clicked() {
                                if let Some(path) = rfd::FileDialog::new().add_filter("Multisample / ZIP", &["multisample", "zip"]).pick_file() {
                                    shared.set_sampler_folder(t, path.to_string_lossy().into_owned());
                                }
                            }
                            if ui.button("Recargar").clicked() {
                                shared.reload_sampler(t);
                            }
                            if ui.button("🎹 Interfaz").clicked() {
                                self.plugin_windows.open(crate::plugin_window::PluginWindowTarget::Instrument { track: t });
                            }
                        });
                        let status = if prog.loading {
                            format!("Cargando muestras… {}/{}", prog.done, prog.total)
                        } else if let Some(sts) = stats {
                            format!("{} notas · {} muestras · {:.1} MB", sts.notes, sts.samples, sts.megabytes)
                        } else if folder.trim().is_empty() {
                            "Elige una carpeta de muestras (WAV/FLAC/AIFF/MP3).".to_string()
                        } else {
                            "Sin muestras cargadas para esta carpeta.".to_string()
                        };
                        ui.label(egui::RichText::new(status).size(10.0).color(theme().text_dim));
                    }
                } else if !audio_locked {
                    ui.label(
                        egui::RichText::new(
                            "Sin instrumento — la pista no suena hasta cargar un plugin",
                        )
                        .size(10.0)
                        .color(theme().text_dim),
                    );
                }
                {
                    ui.horizontal_wrapped(|ui| {
                        let is_native = cur
                            .as_deref()
                            .map(|p| lanzadera_core::is_native_sampler_path(Some(p)))
                            .unwrap_or(false);
                        let (has_gui, gui_open) = lanzadera_engine::clap_gui::state(t);
                        let label = if gui_open {
                            "🖥 Cerrar interfaz"
                        } else {
                            "🖥 Interfaz"
                        };
                        if !is_native {
                            if ui.add_enabled(has_gui, egui::Button::new(label)).clicked() {
                                lanzadera_engine::clap_gui::request_toggle(t);
                            }
                        }
                        if ui
                            .add_enabled(cur.is_some(), egui::Button::new(if is_native { "🎹 Interfaz / Parámetros" } else { "⚙ Parámetros" }))
                            .on_hover_text(if is_native {
                                "Abrir la interfaz nativa del sampler Rhodes"
                            } else {
                                "Ver y editar parámetros del plugin y guardar presets de parámetros"
                            })
                            .clicked()
                        {
                            self.plugin_windows.open(crate::plugin_window::PluginWindowTarget::Instrument { track: t });
                        }
                        if lanzadera_engine::CLAP_ENABLED
                            && ui
                                .button("🔍 CLAP")
                                .on_hover_text("Elegir instrumento CLAP")
                                .clicked()
                        {
                            self.windows.browser_visible = true;
                            self.browser_tab = BrowserTab::Instruments;
                            self.browser_target = BrowserTarget::Instrument;
                            self.browser_mode = BrowserMode::Clap;
                            self.browser_show_all = false;
                            self.browser_list = None;
                        }
                        if lanzadera_engine::VST3_ENABLED
                            && ui
                                .button("🔍 VST3")
                                .on_hover_text("Elegir instrumento VST3")
                                .clicked()
                        {
                            self.windows.browser_visible = true;
                            self.browser_tab = BrowserTab::Instruments;
                            self.browser_target = BrowserTarget::Instrument;
                            self.browser_mode = BrowserMode::Vst3;
                            self.browser_show_all = false;
                            self.browser_list = None;
                        }
                        if lanzadera_engine::LV2_ENABLED
                            && ui
                                .button("🔍 LV2")
                                .on_hover_text("Elegir instrumento LV2")
                                .clicked()
                        {
                            self.windows.browser_visible = true;
                            self.browser_tab = BrowserTab::Instruments;
                            self.browser_target = BrowserTarget::Instrument;
                            self.browser_mode = BrowserMode::Lv2;
                            self.browser_show_all = false;
                            self.browser_list = None;
                        }
                        if cur.is_some()
                            && crate::icons::small_icon_button(
                                ui,
                                crate::icons::Icon::Close,
                                "Quitar instrumento",
                            )
                            .clicked()
                        {
                            plugin_clear = Some(t);
                        }
                    });
                }
                // Note FX y FX de la pista seleccionada: CADENAS de inserts (Paso 2).
                let chain_specs: Vec<(
                    BrowserTarget,
                    &str,
                    &Vec<lanzadera_core::track::PluginSlot>,
                )> = if audio_locked {
                    vec![(BrowserTarget::Fx, "FX", &fx_chain)]
                } else {
                    vec![
                        (BrowserTarget::NoteFx, "Note FX", &nfx_chain),
                        (BrowserTarget::Fx, "FX", &fx_chain),
                    ]
                };
                for (target, lbl, chain) in chain_specs {
                    egui::Frame::none()
                        .fill(theme().panel_raised)
                        .rounding(egui::Rounding::same(6.0))
                        .stroke(egui::Stroke::new(1.0, theme().strip_border))
                        .inner_margin(8.0)
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new(lbl)
                                        .size(11.0)
                                        .strong()
                                        .color(theme().text_bright),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if !chain.is_empty()
                                            && ui
                                                .small_button("🗑")
                                                .on_hover_text("Vaciar la cadena")
                                                .clicked()
                                        {
                                            if target == BrowserTarget::NoteFx {
                                                shared.set_note_fx(t, None, None);
                                            } else {
                                                shared.set_fx(t, None, None);
                                            }
                                        }
                                        if ui
                                            .button(format!("+ {}", lbl))
                                            .on_hover_text("Añadir plugin a la cadena")
                                            .clicked()
                                        {
                                            self.windows.browser_visible = true;
                                            self.browser_tab = match target {
                                                BrowserTarget::NoteFx => BrowserTab::NoteFx,
                                                BrowserTarget::Fx
                                                | BrowserTarget::MasterFx
                                                | BrowserTarget::GrooveFx => BrowserTab::Fx,
                                                BrowserTarget::Instrument => {
                                                    BrowserTab::Instruments
                                                }
                                            };
                                            self.browser_target = target;
                                            self.browser_mode = if lanzadera_engine::CLAP_ENABLED {
                                                BrowserMode::Clap
                                            } else {
                                                BrowserMode::Vst3
                                            };
                                            self.browser_show_all = false;
                                            self.browser_list = None;
                                        }
                                    },
                                );
                            });
                            ui.add_space(4.0);
                            if chain.is_empty() {
                                egui::Frame::none()
                                    .fill(theme().bg.gamma_multiply(0.85))
                                    .rounding(egui::Rounding::same(4.0))
                                    .stroke(egui::Stroke::new(
                                        1.0,
                                        theme().strip_border.gamma_multiply(0.7),
                                    ))
                                    .inner_margin(egui::vec2(8.0, 6.0))
                                    .show(ui, |ui| {
                                        ui.label(
                                            egui::RichText::new("Slot vacío — añade un plugin")
                                                .size(10.0)
                                                .color(theme().text_dim),
                                        );
                                    });
                            }
                            for (i, slot) in chain.iter().enumerate() {
                                let stem = lanzadera_core::plugin_stem(&slot.path).to_string();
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
                                            let gui_id = if target == BrowserTarget::NoteFx {
                                                lanzadera_engine::clap_gui::nfx_gui_id(t, i)
                                            } else {
                                                lanzadera_engine::clap_gui::fx_gui_id(t, i)
                                            };
                                            let (has_gui, gui_open) =
                                                lanzadera_engine::clap_gui::state(gui_id);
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
                                            if ui
                                                .button("⚙")
                                                .on_hover_text("Parámetros y presets de parámetros")
                                                .clicked()
                                            {
                                                let tgt = if target == BrowserTarget::NoteFx {
                                                    crate::plugin_window::PluginWindowTarget::NoteFx { track: t, slot: i }
                                                } else {
                                                    crate::plugin_window::PluginWindowTarget::Fx { track: t, slot: i }
                                                };
                                                self.plugin_windows.open(tgt);
                                            }
                                            let mut by = slot.bypass;
                                            if ui
                                                .checkbox(&mut by, "")
                                                .on_hover_text(
                                                    "Bypass (se aplica al reiniciar el audio)",
                                                )
                                                .changed()
                                            {
                                                let tt = target;
                                                shared.edit(|st| {
                                                    if let Some(tr) = st.tracks.get_mut(t) {
                                                        let chain = if tt == BrowserTarget::NoteFx {
                                                            &mut tr.note_fx_chain
                                                        } else {
                                                            &mut tr.fx_chain
                                                        };
                                                        if let Some(sl) = chain.get_mut(i) {
                                                            sl.bypass = by;
                                                        }
                                                    }
                                                });
                                                shared.audio_restart.store(
                                                    true,
                                                    std::sync::atomic::Ordering::Relaxed,
                                                );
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
                                                    egui::RichText::new("●")
                                                        .size(9.0)
                                                        .color(theme().accent_green),
                                                )
                                                .on_hover_text("Con parámetros guardados");
                                            }
                                            // Sidechain mínimo (solo FX)
                                            if target == BrowserTarget::Fx {
                                                let (track_names, sc_src) = {
                                                    let st = shared
                                                        .state
                                                        .lock()
                                                        .unwrap_or_else(|e| e.into_inner());
                                                    let names: Vec<String> = st
                                                        .tracks
                                                        .iter()
                                                        .enumerate()
                                                        .map(|(ti, tr)| {
                                                            format!("{} {}", ti + 1, tr.name)
                                                        })
                                                        .collect();
                                                    let src = st
                                                        .tracks
                                                        .get(t)
                                                        .and_then(|tr| tr.fx_chain.get(i))
                                                        .and_then(|sl| sl.sidechain_source);
                                                    (names, src)
                                                };
                                                let sc_label = sc_src
                                                    .and_then(|sci| {
                                                        track_names.get(sci as usize).cloned()
                                                    })
                                                    .unwrap_or_else(|| "SC: Off".to_string());
                                                egui::ComboBox::from_id_source(("sc_fx", t, i))
                                                    .width(72.0)
                                                    .selected_text(
                                                        egui::RichText::new(if sc_src.is_none() {
                                                            "SC: Off".to_string()
                                                        } else {
                                                            format!("SC: {}", sc_label)
                                                        })
                                                        .size(9.0),
                                                    )
                                                    .show_ui(ui, |ui| {
                                                        let mut changed = None;
                                                        if ui
                                                            .selectable_label(
                                                                sc_src.is_none(),
                                                                "Off",
                                                            )
                                                            .clicked()
                                                        {
                                                            changed = Some(None);
                                                        }
                                                        for (ti, name) in
                                                            track_names.iter().enumerate()
                                                        {
                                                            if ti == t {
                                                                continue;
                                                            }
                                                            if ui
                                                                .selectable_label(
                                                                    sc_src == Some(ti as u8),
                                                                    name,
                                                                )
                                                                .clicked()
                                                            {
                                                                changed = Some(Some(ti as u8));
                                                            }
                                                        }
                                                        if let Some(new_sc) = changed {
                                                            shared.edit(|st| {
                                                                if let Some(tr) =
                                                                    st.tracks.get_mut(t)
                                                                {
                                                                    if let Some(sl) =
                                                                        tr.fx_chain.get_mut(i)
                                                                    {
                                                                        sl.sidechain_source =
                                                                            new_sc;
                                                                    }
                                                                }
                                                            });
                                                        }
                                                    });
                                                let sc_err = shared.track_fx_sidechain_error.get(t).map(|a| a.load(std::sync::atomic::Ordering::Relaxed)).unwrap_or(false);
                                                let sc_sup = shared.track_fx_sidechain_supported.get(t).map(|a| a.load(std::sync::atomic::Ordering::Relaxed)).unwrap_or(false);
                                                if sc_src.is_some() {
                                                    let (txt, col) = if sc_err { ("SC err", theme().clip_rec) } else if sc_sup { ("SC", theme().accent_green) } else { ("SC?", theme().accent_gold) };
                                                    ui.label(egui::RichText::new(txt).size(9.0).color(col))
                                                        .on_hover_text(if sc_err { "Sidechain seleccionado pero el plugin falló al procesar con puerto SC (fallback/no soportado)" } else if sc_sup { "Sidechain seleccionado (plugin anuncia audio-ports; se intenta puerto SC en CLAP)" } else { "Sidechain seleccionado pero el plugin no anuncia audio-ports (no se intenta puerto extra)" });
                                                }
                                            }
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    if crate::icons::small_icon_button(ui, crate::icons::Icon::Close, "Quitar de la cadena").clicked() {
                                                        if target == BrowserTarget::NoteFx {
                                                            shared.remove_note_fx(t, i);
                                                        } else {
                                                            shared.remove_fx(t, i);
                                                        }
                                                    }
                                                },
                                            );
                                        });
                                    });
                                ui.add_space(2.0);
                            }
                        });
                    ui.add_space(4.0);
                }
                ui.separator();
            }
            ui.label(egui::RichText::new(format!("EQ · Pista {}", t + 1)).size(12.0));
            ui.label(
                egui::RichText::new("Clic en el EQ y rueda = Q (campana) · drag horizontal = freq")
                    .size(9.0)
                    .color(theme().text_dim),
            );
            let (mut eq_p, mut hpf_on, mut lpf_on, mut hpf_hz, mut lpf_hz) = {
                let st = shared.state.lock().unwrap();
                let tr = &st.tracks[t.min(st.tracks.len() - 1)];
                (
                    eq_view::EqParams {
                        lo: tr.eq_low,
                        mid: tr.eq_mid,
                        hi: tr.eq_high,
                        mid_f: tr.eq_mid_f,
                        mid_q: tr.eq_mid_q,
                    },
                    tr.hpf_on,
                    tr.lpf_on,
                    tr.hpf_hz,
                    tr.lpf_hz,
                )
            };
            let mut eq_changed = false;
            // Curva ProQ-style completa (Q + freq persistentes).
            shared.rt.set_eq_tap(t);
            eq_changed |= eq_view::curve_analyzer(ui, &mut eq_p, &shared.rt);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                eq_changed |= widgets::knob(ui, &mut eq_p.lo, -15.0, 15.0, 0.0, "Low");
                ui.vertical(|ui| {
                    eq_changed |= widgets::knob(ui, &mut eq_p.mid, -15.0, 15.0, 0.0, "Mid");
                    eq_changed |= eq_view::q_knob(ui, &mut eq_p.mid_q);
                });
                eq_changed |= widgets::knob(ui, &mut eq_p.hi, -15.0, 15.0, 0.0, "High");
            });
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(format!("Mid {:.0} Hz  Q={:.2}", eq_p.mid_f, eq_p.mid_q))
                        .size(10.0)
                        .color(theme().text_dim),
                );
            });
            ui.horizontal(|ui| {
                eq_changed |= ui.checkbox(&mut hpf_on, "HPF").changed();
                eq_changed |= ui
                    .add(
                        egui::DragValue::new(&mut hpf_hz)
                            .range(20.0..=2000.0)
                            .suffix(" Hz"),
                    )
                    .changed();
            });
            ui.horizontal(|ui| {
                eq_changed |= ui.checkbox(&mut lpf_on, "LPF").changed();
                eq_changed |= ui
                    .add(
                        egui::DragValue::new(&mut lpf_hz)
                            .range(200.0..=20000.0)
                            .suffix(" Hz"),
                    )
                    .changed();
            });
            if eq_changed {
                eq_edit = Some((
                    t, eq_p.lo, eq_p.mid, eq_p.hi, eq_p.mid_f, eq_p.mid_q, hpf_on, lpf_on, hpf_hz,
                    lpf_hz,
                ));
            }

            if ui.button("EQ Avanzado").clicked() {
                let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
                self.eq_pro_open = st.tracks.get(t).map(|tr| tr.id);
            }

            // FX nativos por pista (Echo Delay / Reverb) - estilo analógico
            ui.separator();
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("FX nativos · pista").size(12.0).color(theme().text_bright));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("↗ ventanas").on_hover_text("Abrir ventanas externas de Delay/Reverb").clicked() {
                        ui.ctx().memory_mut(|m| { m.data.insert_temp(egui::Id::new(("fxwin_delay", t)), true); m.data.insert_temp(egui::Id::new(("fxwin_reverb", t)), true); });
                    }
                });
            });
            let (mut d_on, mut d_mix, mut d_time, mut d_fb, mut d_sync, mut d_pingpong, mut d_width, mut d_sync_mode,
                 mut rv_on, mut rv_mix, mut rv_space, mut rv_decay, mut rv_predelay, mut rv_bright, mut rv_width, mut rv_duck, mut rv_freeze, mut rv_style) = {
                let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
                let tr = &st.tracks[t.min(st.tracks.len()-1)];
                let ed = &tr.echo_delay;
                let rv = &tr.reverb;
                (ed.on, ed.dry_wet, ed.delay_l_ms, ed.feedback_pct / 100.0, ed.sync, matches!(ed.channel_mode, lanzadera_core::echo_delay::EchoChannelMode::PingPong), ed.stereo_width, ed.sync_mode,
                 rv.on, rv.mix_pct, rv.space_s, rv.decay_rate_pct, rv.predelay_ms, rv.brightness_pct, rv.stereo_width_pct, rv.ducking_pct, rv.freeze, rv.style)
            };
            let mut fx_changed = false;
            let mut echo_changed = false;
            let mut reverb_changed = false;
            egui::Frame::none().fill(theme().panel_raised).rounding(egui::Rounding::same(6.0)).inner_margin(egui::Margin::symmetric(8.0,6.0)).stroke(egui::Stroke::new(1.0, theme().strip_border)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("ECHO DELAY").strong().size(10.0).color(theme().accent_gold));
                    echo_changed |= ui.checkbox(&mut d_on, "On").changed();
                    echo_changed |= ui.checkbox(&mut d_sync, "Sync").changed();
                    echo_changed |= ui.checkbox(&mut d_pingpong, "PingPong").changed();
                    egui::ComboBox::from_id_source(("echo_sync_mode_insp", t)).selected_text(match d_sync_mode { lanzadera_core::echo_delay::EchoSyncMode::Notes=>"Notes", lanzadera_core::echo_delay::EchoSyncMode::Triplet=>"Triplet", lanzadera_core::echo_delay::EchoSyncMode::Dotted=>"Dotted", lanzadera_core::echo_delay::EchoSyncMode::Sixteenth=>"16th" }).show_ui(ui, |ui| {
                        for (name,val) in [("Notes",lanzadera_core::echo_delay::EchoSyncMode::Notes),("Triplet",lanzadera_core::echo_delay::EchoSyncMode::Triplet),("Dotted",lanzadera_core::echo_delay::EchoSyncMode::Dotted),("16th",lanzadera_core::echo_delay::EchoSyncMode::Sixteenth)] {
                            if ui.selectable_label(d_sync_mode==val, name).clicked() { d_sync_mode = val; echo_changed = true; }
                        }
                    });
                    if ui.small_button("↗").on_hover_text("Ventana completa de Echo Delay").clicked() {
                        ui.ctx().memory_mut(|m| { let k=egui::Id::new(("fxwin_delay", t)); let v=m.data.get_temp::<bool>(k).unwrap_or(false); m.data.insert_temp(k,!v); });
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    echo_changed |= widgets::knob(ui, &mut d_mix, 0.0, 1.0, 0.25, "Mix");
                    echo_changed |= widgets::knob(ui, &mut d_time, 1.0, 2000.0, 380.0, "Time ms");
                    echo_changed |= widgets::knob(ui, &mut d_fb, 0.0, 1.5, 0.35, "Fbk");
                    echo_changed |= widgets::knob(ui, &mut d_width, 0.0, 2.0, 1.0, "Width");
                });
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("REVERB").strong().size(10.0).color(theme().accent_gold));
                    reverb_changed |= ui.checkbox(&mut rv_on, "On").changed();
                    reverb_changed |= ui.checkbox(&mut rv_freeze, "Freeze").changed();
                    egui::ComboBox::from_id_source(("rv_style_insp", t)).selected_text(match rv_style { lanzadera_core::ReverbStyle::Modern=>"Modern", lanzadera_core::ReverbStyle::Vintage=>"Vintage", lanzadera_core::ReverbStyle::Plate=>"Plate" }).show_ui(ui, |ui| {
                        for (n,v) in [("Modern",lanzadera_core::ReverbStyle::Modern),("Vintage",lanzadera_core::ReverbStyle::Vintage),("Plate",lanzadera_core::ReverbStyle::Plate)] { if ui.selectable_label(rv_style==v,n).clicked(){ rv_style=v; reverb_changed=true; } }
                    });
                    if ui.small_button("↗").on_hover_text("Ventana completa de Reverb").clicked() {
                        ui.ctx().memory_mut(|m| { let k=egui::Id::new(("fxwin_reverb", t)); let v=m.data.get_temp::<bool>(k).unwrap_or(false); m.data.insert_temp(k,!v); });
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    reverb_changed |= widgets::knob(ui, &mut rv_mix, 0.0, 100.0, 30.0, "Mix%");
                    reverb_changed |= widgets::knob(ui, &mut rv_space, 0.2, 10.0, 1.8, "Space s");
                    reverb_changed |= widgets::knob(ui, &mut rv_decay, 25.0, 400.0, 100.0, "Decay%");
                    reverb_changed |= widgets::knob(ui, &mut rv_predelay, 0.0, 500.0, 10.0, "Pre ms");
                    reverb_changed |= widgets::knob(ui, &mut rv_bright, 0.0, 100.0, 50.0, "Bright");
                    reverb_changed |= widgets::knob(ui, &mut rv_width, 0.0, 120.0, 100.0, "Width");
                    reverb_changed |= widgets::knob(ui, &mut rv_duck, 0.0, 100.0, 0.0, "Duck");
                });
            });
            if echo_changed || fx_changed || reverb_changed {
                shared.edit(|st| {
                    if let Some(tr) = st.tracks.get_mut(t) {
                        if echo_changed {
                            let ed = &mut tr.echo_delay;
                            ed.on = d_on;
                            ed.dry_wet = d_mix.clamp(0.0,1.0);
                            ed.delay_l_ms = d_time.clamp(1.0,2000.0);
                            if ed.stereo_link { ed.delay_r_ms = ed.delay_l_ms; }
                            ed.feedback_pct = (d_fb.clamp(0.0,1.5) * 100.0).clamp(0.0,150.0);
                            ed.sync = d_sync;
                            ed.sync_mode = d_sync_mode;
                            ed.channel_mode = if d_pingpong { lanzadera_core::echo_delay::EchoChannelMode::PingPong } else { lanzadera_core::echo_delay::EchoChannelMode::Stereo };
                            ed.stereo_width = d_width.clamp(0.0,2.0);
                            tr.delay_on = ed.on; tr.delay_mix = ed.dry_wet; tr.delay_time_ms = ed.delay_l_ms; tr.delay_feedback = (ed.feedback_pct/100.0).clamp(0.0,0.95);
                        }
                        if reverb_changed {
                            let rv = &mut tr.reverb;
                            rv.on = rv_on; rv.mix_pct = rv_mix.clamp(0.0,100.0); rv.space_s = rv_space.clamp(0.2,10.0); rv.decay_rate_pct = rv_decay.clamp(25.0,400.0);
                            rv.predelay_ms = rv_predelay.clamp(0.0,500.0); rv.brightness_pct = rv_bright.clamp(0.0,100.0); rv.stereo_width_pct = rv_width.clamp(0.0,120.0); rv.ducking_pct = rv_duck.clamp(0.0,100.0); rv.freeze = rv_freeze; rv.style = rv_style;
                            // legacy sync
                            tr.reverb_on = rv.on; tr.reverb_mix = (rv.mix_pct/100.0).clamp(0.0,1.0); tr.reverb_size = ((rv.space_s-0.2)/9.8).clamp(0.0,1.0); tr.reverb_damp = (1.0 - rv.brightness_pct/100.0).clamp(0.0,1.0);
                        }
                        let _ = fx_changed;
                    }
                });
            }

            crate::echo_delay_editor::show(ui.ctx(), shared, t);
            crate::reverb_editor::show(ui.ctx(), shared, t);

            // Entrada de audio para grabar loops analógicos
            ui.separator();
            ui.label(egui::RichText::new("Entrada de audio").size(12.0));
            ui.label(
                egui::RichText::new("Dispositivo para grabar bajo / instrumentos analógicos")
                    .size(9.0)
                    .color(theme().text_dim),
            );
            let devices = lanzadera_engine::audio_input::list_input_devices();
            let current_in = {
                shared
                    .state
                    .lock()
                    .unwrap()
                    .tracks
                    .get(t)
                    .and_then(|tr| tr.input_device.clone())
            };
            let display = current_in.as_deref().unwrap_or("Default In");
            let mut chosen: Option<String> = current_in.clone();
            egui::ComboBox::from_id_source(format!("insp_in_{}", t))
                .selected_text(egui::RichText::new(trunc(display, 22)).size(11.0))
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(chosen.is_none(), "Default In")
                        .clicked()
                    {
                        chosen = None;
                        input_edit = Some((t, None));
                    }
                    for name in &devices {
                        if ui
                            .selectable_label(chosen.as_deref() == Some(name.as_str()), name)
                            .clicked()
                        {
                            chosen = Some(name.clone());
                            input_edit = Some((t, Some(name.clone())));
                        }
                    }
                });
            let arm = {
                shared
                    .state
                    .lock()
                    .unwrap()
                    .tracks
                    .get(t)
                    .map(|tr| tr.arm)
                    .unwrap_or(false)
            };
            if ui
                .add(
                    egui::Button::new(if arm { "● Armado" } else { "○ Armar pista" }).fill(
                        if arm {
                            theme().clip_rec.gamma_multiply(0.55)
                        } else {
                            theme().panel_raised
                        },
                    ),
                )
                .clicked()
            {
                shared.apply_control(ControlCmd::ToggleArm { track: t as u8 });
            }
        }
        if let Some((t, s, c)) = clip_edit {
            shared.edit(|st| st.set_clip(t, s, c));
        }
        if let Some((t, lo, mid, hi, mid_f, mid_q, hpf_on, lpf_on, hpf_hz, lpf_hz)) = eq_edit {
            shared.edit(|st| {
                if let Some(tr) = st.tracks.get_mut(t) {
                    tr.eq_low = lo;
                    tr.eq_mid = mid;
                    tr.eq_high = hi;
                    tr.eq_mid_f = mid_f;
                    tr.eq_mid_q = mid_q;
                    tr.hpf_on = hpf_on;
                    tr.lpf_on = lpf_on;
                    tr.hpf_hz = hpf_hz;
                    tr.lpf_hz = lpf_hz;
                }
            });
        }
        if let Some((t, dev)) = input_edit {
            shared.edit(|st| {
                if let Some(tr) = st.tracks.get_mut(t) {
                    tr.input_device = dev;
                }
            });
        }
        for c in track_cmds {
            shared.apply_control(c);
        }
        if let Some((t, s)) = open_roll {
            self.roll.open_for(t, s);
        }
        if let Some((t, p)) = plugin_load {
            if !p.is_empty() {
                shared.set_plugin(t, Some(p), None);
                self.msg = "Reiniciando audio con el plugin…".into();
            }
        }
        if let Some(t) = plugin_clear {
            shared.set_plugin(t, None, None);
            self.msg = "Plugin quitado (pista sin instrumento)".into();
        }
        if let Some((t, s, p)) = open_modal {
            self.audio_modal = Some((t, s));
            self.audio_path_input = p.unwrap_or_default();
        }
    }
}

impl SessionView {
    /// Muestra la ayuda en el panel informativo al pasar por cualquier punto de la fila.
    fn row_help(&mut self, ui: &egui::Ui, text: &str) {
        let row = egui::Rect::from_x_y_ranges(
            ui.max_rect().x_range(),
            ui.min_rect().expand(3.0).y_range(),
        );
        if ui.rect_contains_pointer(row) {
            self.hover_hint = HoverHint::simple(text);
        }
    }
}
