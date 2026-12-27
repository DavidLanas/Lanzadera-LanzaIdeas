// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! Preferencias de la app: ~/.config/lanzadera/config.json (o $XDG_CONFIG_HOME).
//! Una sola copia en memoria; `update` modifica y guarda en disco de forma atómica.
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::{OnceLock, RwLock};

fn yes() -> bool {
    true
}
fn one() -> f32 {
    1.0
}

/// Un controlador MIDI que se reconecta solo al aparecer (enchufarlo o abrir la app).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MidiAuto {
    /// "keylab" | "mk3" | "generic"
    pub profile: String,
    /// Nombre del puerto de entrada tal como lo lista el sistema.
    pub port: String,
}

/// Override de un atajo de teclado. `key` vacío = acción sin atajo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KeyOverride {
    pub ctx: String,
    pub action: String,
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub command: bool,
    #[serde(default)]
    pub shift: bool,
    #[serde(default)]
    pub alt: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Config {
    /// Buscar también en las carpetas estándar del sistema.
    #[serde(default = "yes")]
    pub use_default_plugin_paths: bool,
    /// Carpetas CLAP añadidas por el usuario.
    #[serde(default)]
    pub clap_paths: Vec<String>,
    /// Carpetas VST3 añadidas por el usuario.
    #[serde(default)]
    pub vst3_paths: Vec<String>,
    #[serde(default)]
    pub midi_auto: Vec<MidiAuto>,
    /// Zoom de la interfaz (1.0 = 100 %).
    #[serde(default = "one")]
    pub ui_scale: f32,
    /// Latencia de ida y vuelta (ms) que se compensa en el audio grabado. None = automática
    /// (dos buffers de audio). También se puede forzar con LANZADERA_REC_LATENCY_MS.
    #[serde(default)]
    pub rec_latency_ms: Option<f32>,
    /// Plantilla de disposición/tamaño de ventanas (por defecto para nuevos proyectos).
    #[serde(default)]
    pub window_layout_template: Option<crate::session::WindowLayoutState>,
    /// Estado del mixer: mostrar la fila CH · IN · MONO.
    #[serde(default = "yes")]
    pub mixer_show_io: bool,
    /// Estado del mixer: vista ancha (medidor dB) o estrecha.
    /// (Legado: se migra a `mixer_layout`.)
    #[serde(default = "yes")]
    pub mixer_wide: bool,
    /// Layout del mixer: compact/compact2/compact_alt/wide/wide2/wide3/wide_alt/extra_large.
    #[serde(default = "default_mixer_layout")]
    pub mixer_layout: String,
    /// Ley de escala de medidores: linear_db | fl_log.
    #[serde(default = "default_meter_scale")]
    pub meter_scale: String,
    /// Orden/visibilidad de la barra superior: "transport,-master,...".
    /// Vacío = layout por defecto.
    #[serde(default)]
    pub toolbar_order: String,
    /// Tamaño de icono de la barra superior: "small" | "medium" | "large".
    #[serde(default = "default_toolbar_icon_size")]
    pub toolbar_icon_size: String,
    /// Mostrar la barra superior.
    #[serde(default = "yes")]
    pub toolbar_visible: bool,
    /// Tema de apariencia: "dark" | "light" | "high_contrast" | "lynx_dark" | ...
    #[serde(default)]
    pub bitwig_skin_applied: bool,
    #[serde(default = "yes")]
    pub arm_on_create_clip: bool,
    #[serde(default = "yes")]
    pub record_on_scene_launch: bool,
    #[serde(default)]
    pub midi_clip_roll: bool,
    #[serde(default = "default_theme_mode")]
    pub theme_mode: String,
    /// Densidad de la UI: "comfortable" | "compact".
    #[serde(default = "default_density")]
    pub density: String,
    /// Ajuste de tono (hue) general del tema en grados (-180..180).
    #[serde(default)]
    pub theme_hue: f32,
    /// Notificaciones emergentes (cambios de modo/parámetros de controladores MIDI).
    #[serde(default = "yes")]
    pub popup_notifications: bool,
    /// Dispositivo de salida de audio (vacío = por defecto del sistema).
    #[serde(default)]
    pub audio_device: String,
    /// Tamaño de buffer de audio en frames (0 = automático/driver).
    #[serde(default = "default_audio_buffer")]
    pub audio_buffer_frames: u32,
    /// Tasa de muestreo preferida (0 = automática).
    #[serde(default)]
    pub audio_sample_rate: u32,
    /// Entrada de audio activa (abre stream de captura). Desactivar reduce carga/grafo.
    /// Sin entrada no se puede grabar audio ni monitorear. La env LANZADERA_NO_AUDIO_IN=1 manda.
    #[serde(default = "yes")]
    pub audio_input_enabled: bool,
    /// Overrides de atajos de teclado (remapeos/persistencia).
    #[serde(default)]
    pub key_overrides: Vec<KeyOverride>,
    /// Favoritos del browser de archivos (rutas absolutas).
    #[serde(default)]
    pub browser_favorites: Vec<String>,
}

fn default_toolbar_icon_size() -> String {
    "medium".to_string()
}
fn default_theme_mode() -> String {
    "bitwig".to_string()
}
fn default_density() -> String {
    "comfortable".to_string()
}
fn default_audio_buffer() -> u32 { 1024 }
fn default_mixer_layout() -> String {
    String::new() // vacío = derivar de mixer_wide (migración)
}
fn default_meter_scale() -> String {
    "linear_db".to_string()
}

impl Default for Config {
    fn default() -> Self {
        Config {
            use_default_plugin_paths: true,
            clap_paths: Vec::new(),
            vst3_paths: Vec::new(),
            midi_auto: Vec::new(),
            ui_scale: 1.0,
            rec_latency_ms: None,
            window_layout_template: None,
            mixer_show_io: true,
            mixer_wide: true,
            mixer_layout: String::new(),
            meter_scale: default_meter_scale(),
            toolbar_order: String::new(),
            toolbar_icon_size: default_toolbar_icon_size(),
            toolbar_visible: true,
            bitwig_skin_applied: false,
            arm_on_create_clip: true,
            record_on_scene_launch: true,
            midi_clip_roll: false,
            theme_mode: default_theme_mode(),
            density: default_density(),
            theme_hue: 0.0,
            popup_notifications: true,
            audio_device: String::new(),
            audio_buffer_frames: 1024,
            audio_sample_rate: 0,
            audio_input_enabled: true,
            key_overrides: Vec::new(),
            browser_favorites: Vec::new(),
        }
    }
}

pub fn config_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("lanzadera"))
}

fn config_file() -> Option<PathBuf> {
    Some(config_dir()?.join("config.json"))
}

static CFG: OnceLock<RwLock<Config>> = OnceLock::new();

fn cell() -> &'static RwLock<Config> {
    CFG.get_or_init(|| RwLock::new(load_from_disk()))
}

fn load_from_disk() -> Config {
    config_file()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_to_disk(c: &Config) {
    let Some(p) = config_file() else { return };
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let tmp = p.with_extension("json.tmp");
    if let Ok(s) = serde_json::to_string_pretty(c) {
        if std::fs::write(&tmp, s).is_ok() {
            let _ = std::fs::rename(&tmp, &p);
        }
    }
}

/// Copia de las preferencias actuales.
pub fn get() -> Config {
    cell().read().map(|c| c.clone()).unwrap_or_default()
}

/// Modifica las preferencias y las guarda en disco.
pub fn update<F: FnOnce(&mut Config)>(f: F) {
    let snapshot = {
        let mut w = match cell().write() {
            Ok(w) => w,
            Err(e) => e.into_inner(),
        };
        f(&mut w);
        w.clone()
    };
    save_to_disk(&snapshot);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_vacio_da_valores_por_defecto() {
        let c: Config = serde_json::from_str("{}").unwrap();
        assert_eq!(c, Config::default());
        assert!(c.use_default_plugin_paths);
        assert_eq!(c.ui_scale, 1.0);
    }

    #[test]
    fn ida_y_vuelta() {
        let mut c = Config::default();
        c.clap_paths.push("/opt/clap".into());
        c.midi_auto.push(MidiAuto {
            profile: "generic".into(),
            port: "Nektar".into(),
        });
        c.ui_scale = 1.25;
        let back: Config = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        assert_eq!(back, c);
    }

    #[test]
    fn campos_desconocidos_no_rompen() {
        let c: Config = serde_json::from_str(r#"{"clap_paths":["/a"],"futuro":123}"#).unwrap();
        assert_eq!(c.clap_paths, vec!["/a".to_string()]);
    }
}
