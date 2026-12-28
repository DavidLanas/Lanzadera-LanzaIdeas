// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! Ventana flotante de plugin con parámetros genéricos + presets.
//!
//! Muestra parámetros (nombre, valor 0..1) de un plugin de instrumento o de
//! cadena (Note FX / FX) y permite guardar/cargar presets de parámetros. El
//! preset de parámetros es una instantánea de valores (no depende de getState),
//! útil para plugins cuyo estado no se guarda bien (p. ej. algunos VST3 bajo Wine).

use crate::theme::theme;
use egui::{Color32, FontId, RichText, Slider, Stroke};
use lanzadera_core::remote::DeviceRef;
use lanzadera_engine::shared::SessionShared;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PluginWindowTarget {
    Instrument { track: usize },
    NoteFx { track: usize, slot: usize },
    Fx { track: usize, slot: usize },
}

impl PluginWindowTarget {
    fn track(self) -> usize {
        match self {
            Self::Instrument { track } | Self::NoteFx { track, .. } | Self::Fx { track, .. } => {
                track
            }
        }
    }
    fn kind_slot(self) -> (u8, usize) {
        match self {
            Self::Instrument { .. } => (0, 0),
            Self::NoteFx { slot, .. } => (1, slot),
            Self::Fx { slot, .. } => (2, slot),
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::Instrument { .. } => "Instrumento",
            Self::NoteFx { .. } => "Note FX",
            Self::Fx { .. } => "FX",
        }
    }
}

#[derive(Clone, Debug)]
struct ParamRow {
    id: String,
    name: String,
    value: f32,
}

#[derive(Clone, Debug)]
struct WindowSnapshot {
    plugin_name: String,
    plugin_path: String,
    plugin_id: String,
    format: String,
    params: Vec<ParamRow>,
    device: DeviceRef,
    gui_id: Option<usize>,
    has_gui: bool,
    gui_open: bool,
    missing: bool,
}

/// Estado de una ventana de plugin.
pub struct PluginParamWindow {
    pub target: PluginWindowTarget,
    pub open: bool,
    pub search: String,
    pub preset_name: String,
    pub selected_preset: Option<String>,
    preset_status: String,
}

impl PluginParamWindow {
    pub fn new(target: PluginWindowTarget) -> Self {
        Self {
            target,
            open: false,
            search: String::new(),
            preset_name: String::new(),
            selected_preset: None,
            preset_status: String::new(),
        }
    }
}

#[derive(Default)]
pub struct PluginWindows {
    pub windows: Vec<PluginParamWindow>,
}

impl PluginWindows {
    pub fn open(&mut self, target: PluginWindowTarget) {
        if let Some(w) = self.windows.iter_mut().find(|w| w.target == target) {
            w.open = true;
            return;
        }
        let mut w = PluginParamWindow::new(target);
        w.open = true;
        self.windows.push(w);
    }

    /// Devuelve los gui_id de plugins nativos CLAP cuya GUI se pidió abrir/cerrar.
    pub fn show(&mut self, ctx: &egui::Context, shared: &SessionShared) -> Vec<usize> {
        let mut native_requests = Vec::new();
        for w in self.windows.iter_mut() {
            if !w.open {
                continue;
            }
            if let Some(r) = show_one(ctx, w, shared) {
                native_requests.push(r);
            }
        }
        native_requests
    }
}

fn plugin_name_from_path(path: &str) -> String {
    lanzadera_core::plugin_stem(path)
        .trim_end_matches(".clap")
        .trim_end_matches(".vst3")
        .to_string()
}

fn format_from_path(path: &str) -> String {
    if path.starts_with("lv2:") {
        return "lv2".into();
    }
    let ext = path.rsplit('.').next().unwrap_or("").to_lowercase();
    match ext.as_str() {
        "clap" => "clap".into(),
        "vst3" => "vst3".into(),
        _ => ext,
    }
}

fn snapshot_for(shared: &SessionShared, target: PluginWindowTarget) -> Option<WindowSnapshot> {
    let st = shared.state.lock().ok()?;
    let t = target.track();
    let tr = st.tracks.get(t)?;
    match target {
        PluginWindowTarget::Instrument { track } => {
            let path = tr.plugin_path.clone().unwrap_or_default();
            if path.is_empty() {
                return Some(WindowSnapshot {
                    plugin_name: "Instrumento".into(),
                    plugin_path: String::new(),
                    plugin_id: String::new(),
                    format: String::new(),
                    params: Vec::new(),
                    device: DeviceRef::Instrument,
                    gui_id: Some(track),
                    has_gui: false,
                    gui_open: false,
                    missing: true,
                });
            }
            let plugin_id = tr.plugin_id.clone().unwrap_or_else(|| plugin_name_from_path(&path));
            let (has_gui, gui_open) = lanzadera_engine::clap_gui::state(track);
            let params = tr
                .plugin_params
                .iter()
                .map(|(id, name, value)| ParamRow {
                    id: id.clone(),
                    name: name.clone(),
                    value: *value,
                })
                .collect();
            Some(WindowSnapshot {
                plugin_name: plugin_name_from_path(&path),
                plugin_path: path.clone(),
                plugin_id,
                format: format_from_path(&path),
                params,
                device: DeviceRef::Instrument,
                gui_id: Some(track),
                has_gui,
                gui_open,
                missing: false,
            })
        }
        PluginWindowTarget::NoteFx { track, slot } | PluginWindowTarget::Fx { track, slot } => {
            let is_note = matches!(target, PluginWindowTarget::NoteFx { .. });
            let chain = if is_note { &tr.note_fx_chain } else { &tr.fx_chain };
            let sl = chain.get(slot)?;
            let path = sl.path.clone();
            let slot_uid = sl.slot_uid;
            let device = if is_note {
                DeviceRef::NoteFx { slot_uid }
            } else {
                DeviceRef::Fx { slot_uid }
            };
            let params = tr
                .remote_controls
                .container_ref(device)
                .map(|c| {
                    c.params
                        .iter()
                        .map(|(id, name, value)| ParamRow {
                            id: id.clone(),
                            name: name.clone(),
                            value: *value,
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            let gui_id = if is_note {
                lanzadera_engine::clap_gui::nfx_gui_id(track, slot)
            } else {
                lanzadera_engine::clap_gui::fx_gui_id(track, slot)
            };
            let (has_gui, gui_open) = lanzadera_engine::clap_gui::state(gui_id);
            let plugin_id = sl.id.clone().unwrap_or_else(|| plugin_name_from_path(&path));
            Some(WindowSnapshot {
                plugin_name: plugin_name_from_path(&path),
                plugin_path: path.clone(),
                plugin_id,
                format: format_from_path(&path),
                params,
                device,
                gui_id: Some(gui_id),
                has_gui,
                gui_open,
                missing: false,
            })
        }
    }
}

fn show_one(
    ctx: &egui::Context,
    w: &mut PluginParamWindow,
    shared: &SessionShared,
) -> Option<usize> {
    // Sampler nativo: editor dedicado.
    if let PluginWindowTarget::Instrument { track } = w.target {
        let is_native = shared
            .state
            .lock()
            .ok()
            .and_then(|st| st.tracks.get(track).map(|tr| lanzadera_core::is_native_sampler_path(tr.plugin_path.as_deref())))
            .unwrap_or(false);
        if is_native {
            crate::native_sampler_editor::show_native_sampler_window(ctx, shared, track, &mut w.open);
            return None;
        }
    }
    let Some(snap) = snapshot_for(shared, w.target) else {
        w.open = false;
        return None;
    };
    if snap.missing {
        w.open = false;
        return None;
    }

    let t = w.target.track();
    let title = format!("{} — {} · P{}", snap.plugin_name, w.target.label(), t + 1);
    let mut native_requested = None;
    let mut open = w.open;
    let mut apply_param_preset: Option<std::path::PathBuf> = None;
    let mut save_params = false;

    egui::Window::new(&title)
        .id(egui::Id::new(("plugin_window", w.target.kind_slot(), t)))
        .open(&mut open)
        .default_size([380.0, 520.0])
        .min_size([280.0, 220.0])
        .resizable(true)
        .collapsible(true)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(&snap.plugin_name)
                        .strong()
                        .size(13.0)
                        .color(theme().accent),
                )
                .on_hover_text(&snap.plugin_path);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if let Some(gui_id) = snap.gui_id {
                        let label = if snap.gui_open { "🖥 Cerrar GUI" } else { "🖥 GUI nativa" };
                        let btn = egui::Button::new(label)
                            .fill(Color32::from_rgb(
                                theme().panel.r().saturating_add(20),
                                theme().panel.g().saturating_add(20),
                                theme().panel.b().saturating_add(24),
                            ))
                            .stroke(Stroke::new(1.0, theme().accent.gamma_multiply(0.6)));
                        if ui
                            .add_enabled(snap.has_gui || snap.gui_open, btn)
                            .on_hover_text("Abre/cierra la interfaz nativa del plugin (si el plugin la ofrece).")
                            .clicked()
                        {
                            native_requested = Some(gui_id);
                        }
                    }
                });
            });

            ui.separator();
            ui.label(RichText::new("Preset de parámetros").size(10.0).color(theme().text_dim));
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut w.preset_name).desired_width(140.0).hint_text("nombre preset"));
                if ui.button("Guardar").on_hover_text("Guarda los valores actuales de los parámetros (no depende del estado interno del plugin).").clicked() {
                    save_params = true;
                }
            });
            let presets = lanzadera_engine::plugin_param_preset_list(&snap.format, &snap.plugin_id);
            ui.horizontal(|ui| {
                let selected = w.selected_preset.clone().unwrap_or_else(|| "(ninguno)".into());
                egui::ComboBox::from_id_source(("param_preset", w.target.kind_slot(), t))
                    .selected_text(trunc(&selected, 24))
                    .show_ui(ui, |ui| {
                        for p in &presets {
                            ui.selectable_value(&mut w.selected_preset, Some(p.name.clone()), &p.name);
                        }
                    });
                if ui.button("Cargar").on_hover_text("Aplica el preset de parámetros seleccionado.").clicked() {
                    if let Some(name) = &w.selected_preset {
                        let dir = {
                            let base = std::env::var_os("XDG_CONFIG_HOME")
                                .map(std::path::PathBuf::from)
                                .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".config")))
                                .unwrap_or_else(|| std::path::PathBuf::from(".lanzadera"));
                            base.join("lanzadera/presets")
                                .join(sanitize(&snap.format))
                                .join(sanitize(&snap.plugin_id))
                                .join("__params")
                                .join(format!("{}.json", sanitize(name)))
                        };
                        apply_param_preset = Some(dir);
                    }
                }
            });
            if !w.preset_status.is_empty() {
                ui.label(RichText::new(&w.preset_status).size(9.0).color(theme().text_dim));
            }
            ui.separator();

            if snap.params.is_empty() {
                ui.label(
                    RichText::new("Sin parámetros expuestos por este plugin.")
                        .size(11.0)
                        .color(theme().text_dim),
                );
            } else {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("🔍").size(11.0));
                    ui.text_edit_singleline(&mut w.search);
                    if ui.small_button("✖").clicked() {
                        w.search.clear();
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let visible = if w.search.is_empty() {
                            snap.params.len()
                        } else {
                            snap.params.iter().filter(|p| filter_match(&p.name, &w.search)).count()
                        };
                        ui.label(RichText::new(format!("{}/{}", visible, snap.params.len())).size(9.0).color(theme().text_dim));
                    });
                });
                ui.add_space(2.0);
                let filter = w.search.to_lowercase();
                egui::ScrollArea::vertical().auto_shrink([false; 2]).max_height(340.0).show(ui, |ui| {
                    egui::Grid::new(("plugin_params_grid", w.target.kind_slot(), t))
                        .num_columns(3)
                        .spacing([6.0, 3.0])
                        .min_col_width(0.0)
                        .show(ui, |ui| {
                            for p in &snap.params {
                                if !filter.is_empty() && !filter_match(&p.name, &filter) {
                                    continue;
                                }
                                ui.label(RichText::new(trunc(&p.name, 20)).size(10.0).color(theme().text_dim));
                                let mut v = p.value;
                                let slider = Slider::new(&mut v, 0.0_f32..=1.0).show_value(false);
                                if ui.add_sized([170.0, 16.0], slider).changed() {
                                    shared.set_remote_param_value(t, snap.device, p.id.clone(), v);
                                }
                                ui.label(RichText::new(format!("{:.3}", v)).size(9.0).color(theme().text_dim).font(FontId::monospace(9.0)));
                                if ui.small_button("↺").on_hover_text("Resetear a 0.5").clicked() {
                                    shared.set_remote_param_value(t, snap.device, p.id.clone(), 0.5);
                                }
                                ui.end_row();
                            }
                        });
                });
            }

            ui.separator();
            ui.horizontal(|ui| {
                let (badge_text, badge_color) = match snap.format.as_str() {
                    "clap" => ("CLAP", Color32::from_rgb(80, 160, 230)),
                    "vst3" => ("VST3", Color32::from_rgb(200, 120, 60)),
                    "lv2" => ("LV2", Color32::from_rgb(120, 180, 90)),
                    _ => ("PLUGIN", theme().text_dim),
                };
                ui.label(RichText::new(badge_text).size(9.0).color(badge_color).background_color(badge_color.gamma_multiply(0.18)));
                ui.label(RichText::new(format!("{} parámetros", snap.params.len())).size(9.0).color(theme().text_dim));
            });
        });

    w.open = open;

    if save_params {
        let name = if w.preset_name.trim().is_empty() { "preset".to_string() } else { w.preset_name.trim().to_string() };
        let params: Vec<(String, f32)> = snap.params.iter().map(|p| (p.id.clone(), p.value)).collect();
        match lanzadera_engine::plugin_param_preset_save(&snap.format, &snap.plugin_id, &name, &params) {
            Ok(path) => {
                w.selected_preset = Some(name.clone());
                w.preset_status = format!("Guardado: {}", path.file_name().and_then(|s| s.to_str()).unwrap_or("preset"));
            }
            Err(e) => w.preset_status = format!("⚠ No se pudo guardar: {}", e),
        }
    }
    if let Some(path) = apply_param_preset {
        match lanzadera_engine::plugin_param_preset_load(&path) {
            Ok(preset) => {
                for (pid, v) in preset.params {
                    shared.set_remote_param_value(t, snap.device, pid, v.clamp(0.0, 1.0));
                }
                w.preset_status = format!("Preset cargado: {}", preset.name);
            }
            Err(e) => w.preset_status = format!("⚠ No se pudo cargar: {}", e),
        }
    }

    native_requested
}

fn sanitize(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' { c } else { '_' })
        .collect::<String>()
        .trim_matches('_')
        .to_string()
}

fn trunc(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let end = s.char_indices().nth(max.saturating_sub(1)).map(|(i, _)| i).unwrap_or(s.len());
        format!("{}…", &s[..end])
    }
}

fn filter_match(name: &str, filter: &str) -> bool {
    name.to_lowercase().contains(&filter.to_lowercase())
}
