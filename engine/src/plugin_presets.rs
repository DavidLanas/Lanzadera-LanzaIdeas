use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PluginPreset {
    pub name: String,
    pub plugin_id: String,
    pub format: String, // clap/vst3
    pub state_b64: String,
}

fn presets_dir() -> PathBuf {
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
        return PathBuf::from(xdg).join("lanzadera/presets");
    }
    if let Some(home) = std::env::var_os("HOME") {
        return PathBuf::from(home).join(".config/lanzadera/presets");
    }
    PathBuf::from(".lanzadera/presets")
}

fn sanitize(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .collect::<String>()
        .trim_matches('_')
        .to_string()
}

fn plugin_dir(format: &str, plugin_id: &str) -> PathBuf {
    presets_dir()
        .join(sanitize(format))
        .join(sanitize(plugin_id))
}

pub fn save_preset(
    format: &str,
    plugin_id: &str,
    name: &str,
    state_b64: &str,
) -> Result<PathBuf, String> {
    let dir = plugin_dir(format, plugin_id);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let preset = PluginPreset {
        name: name.to_string(),
        plugin_id: plugin_id.to_string(),
        format: format.to_string(),
        state_b64: state_b64.to_string(),
    };
    let path = dir.join(format!("{}.json", sanitize(name)));
    let data = serde_json::to_vec_pretty(&preset).map_err(|e| e.to_string())?;
    std::fs::write(&path, data).map_err(|e| e.to_string())?;
    Ok(path)
}

pub fn list_presets(format: &str, plugin_id: &str) -> Vec<PluginPreset> {
    let dir = plugin_dir(format, plugin_id);
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(dir) else {
        return out;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.extension().and_then(|x| x.to_str()) != Some("json") {
            continue;
        }
        if let Ok(b) = std::fs::read(&p) {
            if let Ok(preset) = serde_json::from_slice::<PluginPreset>(&b) {
                out.push(preset);
            }
        }
    }
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

pub fn load_preset(path: &std::path::Path) -> Result<PluginPreset, String> {
    let b = std::fs::read(path).map_err(|e| e.to_string())?;
    serde_json::from_slice(&b).map_err(|e| e.to_string())
}

#[derive(Clone, Debug)]
pub struct PendingApply {
    pub track: usize,
    pub kind: u8,
    pub slot_index: usize,
    pub state_b64: String,
}

static PENDING: std::sync::OnceLock<std::sync::Mutex<Vec<PendingApply>>> =
    std::sync::OnceLock::new();

fn pending() -> &'static std::sync::Mutex<Vec<PendingApply>> {
    PENDING.get_or_init(|| std::sync::Mutex::new(Vec::new()))
}

pub fn queue_apply(p: PendingApply) {
    if let Ok(mut g) = pending().lock() {
        g.push(p);
    }
}

pub fn take_pending_applies() -> Vec<PendingApply> {
    if let Ok(mut g) = pending().lock() {
        std::mem::take(&mut *g)
    } else {
        Vec::new()
    }
}
