// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! GUI nativa de plugins LV2 (X11UI).
//!
//! Los plugins LV2 declaran sus UIs en el manifiesto. Muchos (p. ej. LSP)
//! exponen una UI X11 (`ui:X11UI`): el host crea una ventana X11 y el plugin
//! dibuja dentro. Aquí se carga el .so de la UI, se instancia el descriptor
//! LV2UI y se bombea la interfaz `idle` desde el hilo principal.
//!
//! El puente de parámetros reutiliza `Arc<Controls>` (atomics) del motor de
//! audio: la UI escribe puertos de control -> se actualiza Controls; los
//! cambios del host se notifican a la UI con `port_event`.

use std::collections::HashMap;
use std::ffi::{c_char, c_void, CStr, CString};
use std::sync::{Arc, Mutex, OnceLock};

use crate::clap_gui::{self, MAX_PLUGIN_SLOTS};
use crate::lv2_host::{self, Controls};

const UI_PARENT: &str = "http://lv2plug.in/ns/extensions/ui#parent";
const UI_IDLE: &str = "http://lv2plug.in/ns/extensions/ui#idleInterface";
const UI_SHOW: &str = "http://lv2plug.in/ns/extensions/ui#showInterface";
const UI_RESIZE: &str = "http://lv2plug.in/ns/extensions/ui#resize";
const URID_MAP: &str = "http://lv2plug.in/ns/ext/urid#map";
const URID_UNMAP: &str = "http://lv2plug.in/ns/ext/urid#unmap";

type Lv2UiHandle = *mut c_void;
type Lv2UiWidget = usize; // X11 Window id
type Lv2UiWriteFn = unsafe extern "C" fn(
    controller: *mut c_void,
    port_index: u32,
    buffer_size: u32,
    port_protocol: u32,
    buffer: *const c_void,
);
type Lv2UiResizeFn = unsafe extern "C" fn(data: *mut c_void, width: i32, height: i32) -> i32;

#[repr(C)]
struct Lv2Feature {
    uri: *const c_char,
    data: *mut c_void,
}

#[repr(C)]
struct Lv2UiDescriptor {
    uri: *const c_char,
    instantiate: unsafe extern "C" fn(
        descriptor: *const Lv2UiDescriptor,
        plugin_uri: *const c_char,
        bundle_path: *const c_char,
        write_function: Lv2UiWriteFn,
        controller: *mut c_void,
        widget: *mut Lv2UiWidget,
        features: *const *const Lv2Feature,
    ) -> Lv2UiHandle,
    cleanup: unsafe extern "C" fn(ui: Lv2UiHandle),
    port_event: unsafe extern "C" fn(
        ui: Lv2UiHandle,
        port_index: u32,
        buffer_size: u32,
        format: u32,
        buffer: *const c_void,
    ),
    extension_data: Option<unsafe extern "C" fn(uri: *const c_char) -> *const c_void>,
}

#[repr(C)]
struct Lv2UiIdleInterface {
    idle: unsafe extern "C" fn(ui: Lv2UiHandle) -> i32,
}
#[repr(C)]
struct Lv2UiShowInterface {
    show: unsafe extern "C" fn(ui: Lv2UiHandle) -> i32,
    hide: unsafe extern "C" fn(ui: Lv2UiHandle) -> i32,
}
#[repr(C)]
struct Lv2UridMap {
    handle: *mut c_void,
    map: unsafe extern "C" fn(handle: *mut c_void, uri: *const c_char) -> u32,
}
#[repr(C)]
struct Lv2UridUnmap {
    handle: *mut c_void,
    unmap: unsafe extern "C" fn(handle: *mut c_void, urid: u32) -> *const c_char,
}
#[repr(C)]
struct Lv2UiResize {
    handle: *mut c_void,
    ui_resize: Lv2UiResizeFn,
}

// ── URID map mínimo ──

struct UridDict {
    map: HashMap<String, u32>,
    rev: Vec<String>,
}
impl UridDict {
    fn new() -> Self {
        Self { map: HashMap::new(), rev: Vec::new() }
    }
    fn get_or_insert(&mut self, uri: &str) -> u32 {
        if let Some(&id) = self.map.get(uri) {
            return id;
        }
        let id = (self.rev.len() as u32) + 1;
        self.rev.push(uri.to_string());
        self.map.insert(uri.to_string(), id);
        id
    }
}
unsafe extern "C" fn urid_map_cb(handle: *mut c_void, uri: *const c_char) -> u32 {
    if handle.is_null() || uri.is_null() { return 0; }
    let dict = &mut *(handle as *mut UridDict);
    let s = CStr::from_ptr(uri).to_string_lossy();
    dict.get_or_insert(&s)
}
unsafe extern "C" fn urid_unmap_cb(handle: *mut c_void, urid: u32) -> *const c_char {
    if handle.is_null() || urid == 0 { return std::ptr::null(); }
    let dict = &*(handle as *mut UridDict);
    let idx = (urid - 1) as usize;
    if idx >= dict.rev.len() { return std::ptr::null(); }
    dict.rev[idx].as_ptr() as *const c_char
}

// ── Controlador (UI -> Controls) ──

struct Controller {
    controls: Arc<Controls>,
    by_port: HashMap<u32, usize>,
}
impl Controller {
    fn new(controls: Arc<Controls>) -> Self {
        let mut by_port = HashMap::new();
        for (i, p) in controls.params.iter().enumerate() {
            by_port.insert(p.id, i);
        }
        Self { controls, by_port }
    }
    fn write_port(&self, port_index: u32, buffer_size: u32, buffer: *const c_void) {
        if buffer.is_null() || buffer_size < 4 { return; }
        let Some(&i) = self.by_port.get(&port_index) else { return; };
        let value = unsafe { *(buffer as *const f32) };
        if !value.is_finite() { return; }
        let p = &self.controls.params[i];
        self.controls.set(i, value.clamp(p.min, p.max));
    }
}

unsafe extern "C" fn write_function_cb(
    controller: *mut c_void,
    port_index: u32,
    buffer_size: u32,
    _port_protocol: u32,
    buffer: *const c_void,
) {
    if controller.is_null() { return; }
    let c = &*(controller as *const Controller);
    c.write_port(port_index, buffer_size, buffer);
}
unsafe extern "C" fn resize_cb(_data: *mut c_void, _width: i32, _height: i32) -> i32 { 0 }

// ── Descubrimiento (lv2info) ──

#[derive(Clone, Debug)]
pub struct UiInfo {
    pub ui_uri: String,
    pub binary: String,
    pub bundle: String,
}

fn decode_file_uri(s: &str) -> String {
    let s = s.trim().strip_prefix("file://").unwrap_or(s.trim());
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let h = (bytes[i + 1] as char).to_digit(16);
            let l = (bytes[i + 2] as char).to_digit(16);
            if let (Some(h), Some(l)) = (h, l) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

pub fn discover(plugin_uri: &str) -> Option<UiInfo> {
    let out = std::process::Command::new("lv2info").arg(plugin_uri).output().ok()?;
    if !out.status.success() { return None; }
    let text = String::from_utf8_lossy(&out.stdout);
    parse_lv2info_ui(&text)
}

fn parse_lv2info_ui(text: &str) -> Option<UiInfo> {
    let mut in_uis = false;
    let mut cur_uri: Option<String> = None;
    let mut cur_class: Option<String> = None;
    let mut cur_binary: Option<String> = None;
    let mut cur_bundle: Option<String> = None;
    let mut best: Option<UiInfo> = None;

    let flush = |uri: &Option<String>, class: &Option<String>, binary: &Option<String>, bundle: &Option<String>, best: &mut Option<UiInfo>| {
        let (Some(u), Some(c), Some(b)) = (uri, class, binary) else { return; };
        if !c.contains("X11UI") || best.is_some() { return; }
        *best = Some(UiInfo {
            ui_uri: u.clone(),
            binary: decode_file_uri(b),
            bundle: decode_file_uri(bundle.as_deref().unwrap_or("")),
        });
    };

    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed == "UIs:" { in_uis = true; continue; }
        if !in_uis { continue; }
        if !line.starts_with('\t') && !line.starts_with("        ") && !trimmed.is_empty() {
            flush(&cur_uri, &cur_class, &cur_binary, &cur_bundle, &mut best);
            break;
        }
        if trimmed.is_empty() { continue; }
        let indent = line.chars().take_while(|c| *c == '\t').count();
        let is_uri = trimmed.starts_with("http://") || trimmed.starts_with("https://") || trimmed.starts_with("urn:");
        if indent <= 2 && is_uri && !trimmed.starts_with("http://lv2plug.in/ns/extensions/ui#") {
            // nueva UI (heurística: URIs de clase también van con http pero contienen ui#; las de UI reales son las del plugin)
            // mejor: si la línea anterior no era "Class:" contexto, tratamos como uri de UI.
            if cur_uri.is_some() || cur_class.is_some() || cur_binary.is_some() {
                flush(&cur_uri, &cur_class, &cur_binary, &cur_bundle, &mut best);
                cur_uri = Some(trimmed.to_string());
                cur_class = None; cur_binary = None; cur_bundle = None;
            } else {
                cur_uri = Some(trimmed.to_string());
            }
            continue;
        }
        if let Some(v) = trimmed.strip_prefix("Class:") { cur_class = Some(v.trim().to_string()); }
        else if let Some(v) = trimmed.strip_prefix("Binary:") { cur_binary = Some(v.trim().to_string()); }
        else if let Some(v) = trimmed.strip_prefix("Bundle:") { if cur_uri.is_some() { cur_bundle = Some(v.trim().to_string()); } }
    }
    flush(&cur_uri, &cur_class, &cur_binary, &cur_bundle, &mut best);
    best
}

// ── Registro por slot ──

#[derive(Clone)]
struct SlotInfo {
    plugin_uri: String,
    ui: UiInfo,
    controls: Arc<Controls>,
}

static SLOTS: OnceLock<Mutex<Vec<Option<SlotInfo>>>> = OnceLock::new();
fn slots() -> &'static Mutex<Vec<Option<SlotInfo>>> {
    SLOTS.get_or_init(|| Mutex::new(vec![None; MAX_PLUGIN_SLOTS]))
}

pub fn register(gui_id: usize, plugin_uri: &str, controls: Arc<Controls>) {
    if gui_id >= MAX_PLUGIN_SLOTS { return; }
    let uri = plugin_uri.strip_prefix(lv2_host::PREFIX).unwrap_or(plugin_uri);
    let info = discover(uri);
    let mut g = slots().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(ui) = info {
        println!("[lv2-gui] {uri}: UI X11 encontrada ({})", ui.ui_uri);
        g[gui_id] = Some(SlotInfo { plugin_uri: uri.to_string(), ui, controls });
        drop(g);
        clap_gui::set_avail(gui_id, true);
    } else {
        g[gui_id] = None;
    }
}

pub fn unregister(gui_id: usize) {
    if gui_id >= MAX_PLUGIN_SLOTS { return; }
    let mut g = slots().lock().unwrap_or_else(|e| e.into_inner());
    g[gui_id] = None;
    drop(g);
    // Solo limpiamos avail si nadie más lo reclama; en la práctica LV2 y CLAP no comparten slot.
    clap_gui::set_avail(gui_id, false);
    clap_gui::set_open(gui_id, false);
}

pub fn is_lv2_gui(gui_id: usize) -> bool {
    if gui_id >= MAX_PLUGIN_SLOTS { return false; }
    slots().lock().map(|g| g[gui_id].is_some()).unwrap_or(false)
}

fn slot_info(gui_id: usize) -> Option<SlotInfo> {
    slots().lock().ok().and_then(|g| g.get(gui_id).cloned().flatten())
}

// ── Host de UIs abiertas ──

struct OpenUi {
    lib: *mut c_void,
    desc: *const Lv2UiDescriptor,
    ui: Lv2UiHandle,
    idle: Option<unsafe extern "C" fn(Lv2UiHandle) -> i32>,
    show_iface: Option<*const Lv2UiShowInterface>,
    _plugin_uri: CString,
    _bundle_path: CString,
    _feature_uris: Vec<CString>,
    _urid_dict: Box<UridDict>,
    _urid_map: Box<Lv2UridMap>,
    _urid_unmap: Box<Lv2UridUnmap>,
    _resize: Box<Lv2UiResize>,
    _features: Vec<Box<Lv2Feature>>,
    _feature_ptrs: Vec<*const Lv2Feature>,
    _controller: Box<Controller>,
    #[cfg(target_os = "linux")]
    xwin: Option<crate::xwin::XWindow>,
}
unsafe impl Send for OpenUi {}

#[derive(Default)]
pub struct Lv2GuiHost {
    open: HashMap<usize, OpenUi>,
}

impl Drop for Lv2GuiHost {
    fn drop(&mut self) {
        self.close_all();
    }
}

impl Lv2GuiHost {
    pub fn poll(&mut self) {
        let ids: Vec<usize> = self.open.keys().copied().collect();
        for id in ids {
            let mut should_close = false;
            if let Some(ui) = self.open.get_mut(&id) {
                #[cfg(target_os = "linux")]
                if let Some(w) = ui.xwin.as_ref() {
                    if w.poll_close() {
                        should_close = true;
                    }
                }
                if !should_close {
                    if let Some(idle_fn) = ui.idle {
                        let r = unsafe { idle_fn(ui.ui) };
                        if r != 0 {
                            // non-zero = error/close request por algunas implementaciones
                            // pero no todas lo usan así; solo logueamos.
                            // should_close = true;
                            let _ = r;
                        }
                    }
                }
            }
            if should_close {
                self.close(id);
            }
        }
    }

    pub fn close(&mut self, gui_id: usize) {
        if let Some(mut ui) = self.open.remove(&gui_id) {
            unsafe {
                if let Some(si) = ui.show_iface {
                    if !si.is_null() { let _ = ((*si).hide)(ui.ui); }
                }
                ((*ui.desc).cleanup)(ui.ui);
            }
            #[cfg(target_os = "linux")]
            { ui.xwin.take(); } // Drop destruye la ventana X11
            unsafe {
                if !ui.lib.is_null() { libc::dlclose(ui.lib); }
            }
            clap_gui::set_open(gui_id, false);
            println!("[lv2-gui] cerrada GUI slot {gui_id}");
        } else {
            clap_gui::set_open(gui_id, false);
        }
    }

    pub fn close_all(&mut self) {
        let ids: Vec<usize> = self.open.keys().copied().collect();
        for id in ids { self.close(id); }
    }

    pub fn is_open(&self, gui_id: usize) -> bool {
        self.open.contains_key(&gui_id)
    }

    pub fn toggle(&mut self, gui_id: usize, title: &str) -> Result<(), String> {
        if self.open.contains_key(&gui_id) {
            self.close(gui_id);
            return Ok(());
        }
        let info = slot_info(gui_id).ok_or_else(|| "plugin LV2 sin GUI registrada".to_string())?;
        let open = open_ui(&info, title)?;
        self.open.insert(gui_id, open);
        clap_gui::set_open(gui_id, true);
        println!("[lv2-gui] abierta GUI slot {gui_id} ({})", info.plugin_uri);
        Ok(())
    }

    /// Notifica a una UI abierta que un puerto de control cambió.
    pub fn notify_param(&self, gui_id: usize, port_index: u32, value: f32) {
        let Some(ui) = self.open.get(&gui_id) else { return; };
        unsafe {
            ((*ui.desc).port_event)(
                ui.ui,
                port_index,
                std::mem::size_of::<f32>() as u32,
                0,
                (&value as *const f32) as *const c_void,
            );
        }
    }
}

fn open_ui(info: &SlotInfo, title: &str) -> Result<OpenUi, String> {
    // 1) Cargar .so
    let bin = CString::new(info.ui.binary.as_str()).map_err(|_| "ruta UI inválida")?;
    let lib = unsafe { libc::dlopen(bin.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
    if lib.is_null() {
        let err = unsafe {
            let p = libc::dlerror();
            if p.is_null() { "dlopen falló".to_string() } else { CStr::from_ptr(p).to_string_lossy().to_string() }
        };
        return Err(format!("no se pudo cargar UI LV2 '{}': {err}", info.ui.binary));
    }

    // 2) Descriptor
    type DescFn = unsafe extern "C" fn(u32) -> *const Lv2UiDescriptor;
    let sym = unsafe { libc::dlsym(lib, b"lv2ui_descriptor\0".as_ptr() as *const c_char) };
    if sym.is_null() {
        unsafe { libc::dlclose(lib); }
        return Err("la UI LV2 no exporta lv2ui_descriptor".into());
    }
    let desc_fn: DescFn = unsafe { std::mem::transmute(sym) };

    // Elegir descriptor cuyo URI coincida; si no, el primero.
    let mut desc: *const Lv2UiDescriptor = std::ptr::null();
    let mut i = 0u32;
    loop {
        let d = unsafe { desc_fn(i) };
        if d.is_null() { break; }
        let uri = unsafe { CStr::from_ptr((*d).uri) }.to_string_lossy();
        if uri == info.ui.ui_uri || desc.is_null() {
            desc = d;
            if uri == info.ui.ui_uri { break; }
        }
        i += 1;
        if i > 32 { break; }
    }
    if desc.is_null() {
        unsafe { libc::dlclose(lib); }
        return Err("no se encontró descriptor de UI LV2".into());
    }

    // 3) Ventana X11 padre
    #[cfg(target_os = "linux")]
    let xwin = crate::xwin::XWindow::new(title, 900, 600)
        .map_err(|e| { unsafe { libc::dlclose(lib); } e })?;
    #[cfg(not(target_os = "linux"))]
    {
        unsafe { libc::dlclose(lib); }
        return Err("GUI LV2 X11 solo disponible en Linux".into());
    }

    #[cfg(target_os = "linux")]
    let parent_id: usize = xwin.id() as usize;

    // 4) Features
    let mut urid_dict = Box::new(UridDict::new());
    let urid_map = Box::new(Lv2UridMap { handle: (&mut *urid_dict) as *mut UridDict as *mut c_void, map: urid_map_cb });
    let urid_unmap = Box::new(Lv2UridUnmap { handle: (&mut *urid_dict) as *mut UridDict as *mut c_void, unmap: urid_unmap_cb });
    let resize = Box::new(Lv2UiResize { handle: std::ptr::null_mut(), ui_resize: resize_cb });

    let feat_uris: Vec<CString> = vec![
        CString::new(URID_MAP).unwrap(),
        CString::new(URID_UNMAP).unwrap(),
        CString::new(UI_PARENT).unwrap(),
        CString::new(UI_RESIZE).unwrap(),
    ];
    let mut features: Vec<Box<Lv2Feature>> = Vec::new();
    features.push(Box::new(Lv2Feature { uri: feat_uris[0].as_ptr(), data: (&*urid_map as *const Lv2UridMap) as *mut c_void }));
    features.push(Box::new(Lv2Feature { uri: feat_uris[1].as_ptr(), data: (&*urid_unmap as *const Lv2UridUnmap) as *mut c_void }));
    #[cfg(target_os = "linux")]
    features.push(Box::new(Lv2Feature { uri: feat_uris[2].as_ptr(), data: parent_id as *mut c_void }));
    features.push(Box::new(Lv2Feature { uri: feat_uris[3].as_ptr(), data: (&*resize as *const Lv2UiResize) as *mut c_void }));

    let mut feature_ptrs: Vec<*const Lv2Feature> = features.iter().map(|b| &**b as *const Lv2Feature).collect();
    feature_ptrs.push(std::ptr::null()); // terminador

    // 5) Instantiate
    let plugin_uri = CString::new(info.plugin_uri.as_str()).map_err(|_| "uri inválida")?;
    let bundle = if info.ui.bundle.is_empty() {
        // fallback: directorio del binario
        std::path::Path::new(&info.ui.binary)
            .parent()
            .map(|p| { let mut s = p.to_string_lossy().to_string(); if !s.ends_with('/') { s.push('/'); } s })
            .unwrap_or_default()
    } else {
        let mut b = info.ui.bundle.clone();
        if !b.ends_with('/') { b.push('/'); }
        b
    };
    let bundle_path = CString::new(bundle).unwrap_or_else(|_| CString::new("/").unwrap());
    let controller = Box::new(Controller::new(info.controls.clone()));
    let controller_ptr = (&*controller as *const Controller) as *mut c_void;

    let mut widget: Lv2UiWidget = 0;
    let ui_handle = unsafe {
        ((*desc).instantiate)(
            desc,
            plugin_uri.as_ptr(),
            bundle_path.as_ptr(),
            write_function_cb,
            controller_ptr,
            &mut widget as *mut Lv2UiWidget,
            feature_ptrs.as_ptr(),
        )
    };
    if ui_handle.is_null() {
        #[cfg(target_os = "linux")]
        drop(xwin);
        unsafe { libc::dlclose(lib); }
        return Err("la UI LV2 no se pudo instanciar".into());
    }

    // 6) Extensiones (idle / show)
    let idle = unsafe {
        ((*desc).extension_data).and_then(|f| {
            let uri = CString::new(UI_IDLE).unwrap();
            let p = f(uri.as_ptr());
            if p.is_null() { None } else { Some((*(p as *const Lv2UiIdleInterface)).idle) }
        })
    };
    let show_iface = unsafe {
        ((*desc).extension_data).and_then(|f| {
            let uri = CString::new(UI_SHOW).unwrap();
            let p = f(uri.as_ptr());
            if p.is_null() { None } else { Some(p as *const Lv2UiShowInterface) }
        })
    };

    // 7) Mostrar
    if let Some(si) = show_iface {
        unsafe { let _ = ((*si).show)(ui_handle); }
    }

    // La ventana padre ya fue mapeada por XWindow::new. Para X11UI el plugin
    // crea su ventana hija como hijo del parent (feature ui:parent), así que no
    // hace falta reparentar aquí. El widget devuelto es informativo.
    let _ = widget;

    // Notificar valores actuales a la UI (para que muestre el estado real).
    for p in info.controls.params.iter() {
        let v = info.controls.get_by_port(p.id);
        unsafe {
            ((*desc).port_event)(ui_handle, p.id, std::mem::size_of::<f32>() as u32, 0, (&v as *const f32) as *const c_void);
        }
    }

    Ok(OpenUi {
        lib,
        desc,
        ui: ui_handle,
        idle,
        show_iface,
        _plugin_uri: plugin_uri,
        _bundle_path: bundle_path,
        _feature_uris: feat_uris,
        _urid_dict: urid_dict,
        _urid_map: urid_map,
        _urid_unmap: urid_unmap,
        _resize: resize,
        _features: features,
        _feature_ptrs: feature_ptrs,
        _controller: controller,
        #[cfg(target_os = "linux")]
        xwin: Some(xwin),
    })
}
