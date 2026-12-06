use lanzadera_core::PluginKind;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct ScanCache {
    pub version: u32,
    #[serde(default)]
    pub entries: Vec<ScanEntry>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ScanEntry {
    pub format: String, // "clap" | "vst3"
    pub path: String,
    pub id: String,
    pub name: String,
    pub kind: PluginKind,
    pub mtime_secs: u64,
    pub size: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Blacklist {
    pub version: u32,
    #[serde(default)]
    pub items: HashMap<String, BlacklistItem>, // key = path or path#id
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BlacklistItem {
    pub reason: String,
    pub ts: u64,
}

pub type Vst3Ref = (String, String);
pub type ClapRef = (String, String, String);

#[derive(Clone, Debug, Default)]
pub struct ScanSnapshot {
    pub clap: Vec<(ClapRef, PluginKind)>,
    pub vst3: Vec<(Vst3Ref, PluginKind)>,
    pub scanning: bool,
    pub last_error: Option<String>,
    pub from_cache: bool,
}

fn now_ts() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn config_dir() -> PathBuf {
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
        return PathBuf::from(xdg).join("lanzadera");
    }
    if let Some(home) = std::env::var_os("HOME") {
        return PathBuf::from(home).join(".config/lanzadera");
    }
    PathBuf::from(".lanzadera")
}

fn cache_path() -> PathBuf {
    config_dir().join("plugin_scan_cache.json")
}
fn blacklist_path() -> PathBuf {
    config_dir().join("plugin_scan_blacklist.json")
}

fn file_meta(p: &Path) -> (u64, u64) {
    let Ok(m) = std::fs::metadata(p) else {
        return (0, 0);
    };
    let size = m.len();
    let mtime = m
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    (mtime, size)
}

fn load_json<T: for<'de> Deserialize<'de> + Default>(p: &Path) -> T {
    std::fs::read(p)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn save_json<T: Serialize>(p: &Path, v: &T) {
    if let Some(parent) = p.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(s) = serde_json::to_vec_pretty(v) {
        let _ = std::fs::write(p, s);
    }
}

pub fn load_cache() -> ScanCache {
    load_json(&cache_path())
}
pub fn save_cache(c: &ScanCache) {
    save_json(&cache_path(), c);
}
pub fn load_blacklist() -> Blacklist {
    load_json(&blacklist_path())
}
pub fn save_blacklist(b: &Blacklist) {
    save_json(&blacklist_path(), b);
}

pub fn blacklist_key(path: &str, id: &str) -> String {
    if id.is_empty() {
        path.to_string()
    } else {
        format!("{}#{}", path, id)
    }
}

pub fn is_blacklisted(bl: &Blacklist, path: &str, id: &str) -> bool {
    bl.items.contains_key(path) || bl.items.contains_key(&blacklist_key(path, id))
}

pub fn mark_blacklisted(path: &str, id: &str, reason: &str) {
    let mut bl = load_blacklist();
    bl.version = 1;
    bl.items.insert(
        blacklist_key(path, id),
        BlacklistItem {
            reason: reason.to_string(),
            ts: now_ts(),
        },
    );
    save_blacklist(&bl);
}

pub fn clear_blacklist() {
    save_blacklist(&Blacklist {
        version: 1,
        items: HashMap::new(),
    });
}

pub fn clear_cache() {
    let _ = std::fs::remove_file(cache_path());
}

pub fn blacklist_items() -> Vec<(String, BlacklistItem)> {
    let bl = load_blacklist();
    let mut v: Vec<_> = bl.items.into_iter().collect();
    v.sort_by(|a, b| b.1.ts.cmp(&a.1.ts));
    v
}

fn cache_key(format: &str, path: &str, id: &str) -> String {
    format!("{}|{}|{}", format, path, id)
}

pub fn snapshot_from_cache() -> ScanSnapshot {
    let cache = load_cache();
    let bl = load_blacklist();
    let mut snap = ScanSnapshot {
        from_cache: true,
        ..Default::default()
    };
    for e in cache.entries {
        if is_blacklisted(&bl, &e.path, &e.id) {
            continue;
        }
        match e.format.as_str() {
            "vst3" => snap.vst3.push(((e.path, e.name), e.kind)),
            "clap" => snap.clap.push(((e.path, e.id, e.name), e.kind)),
            _ => {}
        }
    }
    snap.vst3
        .sort_by(|a, b| a.0 .1.to_lowercase().cmp(&b.0 .1.to_lowercase()));
    snap.clap
        .sort_by(|a, b| a.0 .2.to_lowercase().cmp(&b.0 .2.to_lowercase()));
    snap
}

/// Escaneo incremental síncrono (llamar desde hilo background).
pub fn scan_all_incremental() -> ScanSnapshot {
    let old = load_cache();
    let bl = load_blacklist();
    let mut old_map: HashMap<String, ScanEntry> = HashMap::new();
    for e in old.entries {
        old_map.insert(cache_key(&e.format, &e.path, &e.id), e);
    }

    let mut new_entries: Vec<ScanEntry> = Vec::new();
    let mut clap_out = Vec::new();
    let mut vst3_out = Vec::new();

    // VST3 (barato: no instancia)
    #[cfg(feature = "vst3")]
    {
        let mut vst3_paths = Vec::new();
        let mut seen = HashSet::new();
        for d in crate::vst3_slot::scan_dirs() {
            if d.exists() {
                crate::vst3_slot::walk_public(&d, &mut vst3_paths, 0, &mut seen);
            }
        }
        vst3_paths.sort();
        vst3_paths.dedup();
        for p in vst3_paths {
            let path = p.to_string_lossy().to_string();
            if is_blacklisted(&bl, &path, "") {
                continue;
            }
            let (mtime, size) = file_meta(&p);
            let name = p
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("VST3")
                .to_string();
            let k = cache_key("vst3", &path, "");
            if let Some(e) = old_map.get(&k) {
                if e.mtime_secs == mtime && e.size == size {
                    vst3_out.push(((path.clone(), e.name.clone()), e.kind));
                    new_entries.push(e.clone());
                    continue;
                }
            }
            let kind = crate::vst3_slot::kind_of(&path);
            vst3_out.push(((path.clone(), name.clone()), kind));
            new_entries.push(ScanEntry {
                format: "vst3".into(),
                path,
                id: String::new(),
                name,
                kind,
                mtime_secs: mtime,
                size,
            });
        }
    }
    #[cfg(not(feature = "vst3"))]
    {
        // mantener entradas VST3 de cache cuando no hay feature
        for e in old_map.values().filter(|e| e.format == "vst3") {
            if is_blacklisted(&bl, &e.path, &e.id) {
                continue;
            }
            vst3_out.push(((e.path.clone(), e.name.clone()), e.kind));
            new_entries.push(e.clone());
        }
    }

    // CLAP (carga bundles: riesgo; respetar blacklist)
    #[cfg(feature = "clap")]
    {
        let mut files = Vec::new();
        for d in crate::clap_host::scan_dirs() {
            crate::clap_host::walk_clap_public(&d, &mut files, 0);
        }
        for f in files.into_iter().take(128) {
            let Some(path) = f.to_str().map(|s| s.to_string()) else {
                continue;
            };
            if is_blacklisted(&bl, &path, "") {
                continue;
            }
            let (mtime, size) = file_meta(&f);
            // incremental: si hay alguna entrada cacheada para este path con mismo mtime/size, reutilizar
            let cached: Vec<ScanEntry> = old_map
                .values()
                .filter(|e| {
                    e.format == "clap" && e.path == path && e.mtime_secs == mtime && e.size == size
                })
                .cloned()
                .collect();
            if !cached.is_empty() {
                for e in &cached {
                    if is_blacklisted(&bl, &e.path, &e.id) {
                        continue;
                    }
                    clap_out.push(((e.path.clone(), e.id.clone(), e.name.clone()), e.kind));
                }
                new_entries.extend(cached);
                continue;
            }
            // Escaneo real de este bundle (puede fallar; no marcamos blacklist automático aquí)
            let refs = crate::clap_host::scan_bundle_kinds(&path);
            for (r, kind) in refs {
                if is_blacklisted(&bl, &r.0, &r.1) {
                    continue;
                }
                new_entries.push(ScanEntry {
                    format: "clap".into(),
                    path: r.0.clone(),
                    id: r.1.clone(),
                    name: r.2.clone(),
                    kind,
                    mtime_secs: mtime,
                    size,
                });
                clap_out.push((r, kind));
            }
        }
    }

    vst3_out.sort_by(|a: &(Vst3Ref, PluginKind), b: &(Vst3Ref, PluginKind)| {
        a.0 .1.to_lowercase().cmp(&b.0 .1.to_lowercase())
    });
    clap_out.sort_by(|a: &(ClapRef, PluginKind), b: &(ClapRef, PluginKind)| {
        a.0 .2.to_lowercase().cmp(&b.0 .2.to_lowercase())
    });
    save_cache(&ScanCache {
        version: 1,
        entries: new_entries,
    });
    ScanSnapshot {
        clap: clap_out,
        vst3: vst3_out,
        scanning: false,
        last_error: None,
        from_cache: false,
    }
}

pub type SharedScan = Arc<Mutex<ScanSnapshot>>;

pub fn new_shared_scan() -> SharedScan {
    Arc::new(Mutex::new(snapshot_from_cache()))
}

pub fn start_async_scan(shared: SharedScan) {
    if let Ok(mut g) = shared.lock() {
        if g.scanning {
            return;
        }
        g.scanning = true;
    }
    std::thread::spawn(move || {
        let result = std::panic::catch_unwind(|| scan_all_incremental());
        let mut snap = match result {
            Ok(s) => s,
            Err(_) => ScanSnapshot {
                last_error: Some("Scan panicked".into()),
                ..snapshot_from_cache()
            },
        };
        snap.scanning = false;
        if let Ok(mut g) = shared.lock() {
            *g = snap;
        }
    });
}

static GLOBAL_SCAN: std::sync::OnceLock<SharedScan> = std::sync::OnceLock::new();

pub fn global_scan() -> SharedScan {
    GLOBAL_SCAN.get_or_init(|| new_shared_scan()).clone()
}

pub fn start_global_scan() {
    start_async_scan(global_scan());
}

pub fn global_snapshot() -> ScanSnapshot {
    global_scan().lock().map(|g| g.clone()).unwrap_or_default()
}
