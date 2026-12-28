// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! Hosting LV2 (`--features lv2`) sobre lilv, vía el crate `livi`.
//!
//! Un plugin LV2 se guarda en la sesión como `lv2:<URI>`, así que el formato de
//! proyecto no cambia. Soporta instrumentos, Note FX (MIDI), efectos de audio,
//! parámetros (puertos de control), Worker, latencia y guardado de parámetros.
//! Pendiente: interfaces gráficas, extensión State (muestras/presets internos)
//! y posición de transporte/tempo.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use lanzadera_core::PluginKind;

use crate::plugin_events::{EvKind, PluginEvents, MAX_PLUGIN_EVENTS};

pub const PREFIX: &str = "lv2:";
const ATOM_CAPACITY: usize = 32 * 1024;
const MIDI_EVENT_URI: &str = "http://lv2plug.in/ns/ext/midi#MidiEvent";

pub fn is_lv2(path: &str) -> bool {
    path.starts_with(PREFIX)
}

// ── Mundo lilv compartido ──

struct Host {
    world: livi::World,
}
// SAFETY: el mundo lilv solo se toca con el Mutex de `host()` tomado.
unsafe impl Send for Host {}

fn host() -> &'static Mutex<Option<Host>> {
    static HOST: OnceLock<Mutex<Option<Host>>> = OnceLock::new();
    HOST.get_or_init(|| Mutex::new(None))
}

/// Features (mapa URID, bloque y hilo Worker): una sola vez por proceso.
fn features(world: &livi::World, max_block: usize) -> Result<Arc<livi::Features>, String> {
    static FEATURES: OnceLock<Arc<livi::Features>> = OnceLock::new();
    if let Some(f) = FEATURES.get() {
        return Ok(f.clone());
    }
    let built = world
        .try_build_features(livi::FeaturesBuilder {
            min_block_length: 1,
            max_block_length: max_block,
        })
        .map_err(|e| format!("features LV2: {e:?}"))?;
    Ok(FEATURES.get_or_init(|| built).clone())
}

// ── Escaneo ──

fn kind_of(plugin: &livi::Plugin) -> PluginKind {
    let c = plugin.port_counts();
    let midi_in = c.atom_sequence_inputs > 0;
    if c.audio_outputs == 0 {
        if midi_in && c.atom_sequence_outputs > 0 && c.audio_inputs == 0 {
            return PluginKind::NoteFx;
        }
        return PluginKind::Unknown;
    }
    if plugin.is_instrument() || (midi_in && c.audio_inputs == 0) {
        PluginKind::Instrument
    } else if c.audio_inputs > 0 {
        PluginKind::Fx
    } else {
        PluginKind::Unknown
    }
}

/// Plugins LV2 instalados: (("lv2:<URI>", "<URI>", nombre), rol).
/// Vuelve a leer los bundles (rutas estándar o `LV2_PATH`) en cada llamada.
pub fn scan() -> Vec<((String, String, String), PluginKind)> {
    let world = livi::World::new();
    let blacklist = crate::plugin_scan::load_blacklist();
    let mut out: Vec<_> = world
        .iter_plugins()
        .filter_map(|p| {
            let uri = p.uri();
            let path = format!("{PREFIX}{uri}");
            if crate::plugin_scan::is_blacklisted(&blacklist, &path, &uri) {
                return None;
            }
            // Sin salida de audio ni MIDI (analizadores, etc.): no hay dónde usarlos.
            let c = p.port_counts();
            if c.audio_outputs == 0 && c.atom_sequence_outputs == 0 {
                return None;
            }
            Some(((path, uri, p.name()), kind_of(&p)))
        })
        .collect();
    out.sort_by_key(|(r, _)| r.2.to_lowercase());
    if let Ok(mut g) = host().lock() {
        *g = Some(Host { world });
    }
    out
}

// ── Parámetros ──

#[derive(Clone)]
pub struct Param {
    /// Índice del puerto de control (es el ID de parámetro).
    pub id: u32,
    pub symbol: String,
    pub name: String,
    pub min: f32,
    pub max: f32,
    integer: bool,
    toggled: bool,
    logarithmic: bool,
}

impl Param {
    fn plain(&self, norm: f32) -> f32 {
        let n = norm.clamp(0.0, 1.0);
        if self.toggled {
            return if n >= 0.5 { self.max } else { self.min };
        }
        let v = if self.logarithmic && self.min > 0.0 && self.max > self.min {
            self.min * (self.max / self.min).powf(n)
        } else {
            self.min + n * (self.max - self.min)
        };
        if self.integer {
            v.round()
        } else {
            v
        }
    }

    fn normalized(&self, plain: f32) -> f32 {
        if self.max <= self.min {
            return 0.0;
        }
        let n = if self.logarithmic && self.min > 0.0 {
            (plain.max(self.min) / self.min).ln() / (self.max / self.min).ln()
        } else {
            (plain - self.min) / (self.max - self.min)
        };
        n.clamp(0.0, 1.0)
    }
}

/// Valores base de los parámetros, compartidos entre el hilo principal
/// (guardar/cargar estado) y el de audio. Sin locks.
pub struct Controls {
    pub params: Vec<Param>,
    values: Vec<AtomicU32>,
}

impl Controls {
    pub(crate) fn get(&self, i: usize) -> f32 {
        f32::from_bits(self.values[i].load(Ordering::Relaxed))
    }

    pub(crate) fn set(&self, i: usize, v: f32) {
        self.values[i].store(v.to_bits(), Ordering::Relaxed);
    }

    /// Valor plano actual de un puerto de control por su id (índice de puerto).
    pub fn get_by_port(&self, port_id: u32) -> f32 {
        self.params
            .iter()
            .position(|p| p.id == port_id)
            .map(|i| self.get(i))
            .unwrap_or(0.0)
    }

    /// Establece valor plano de un puerto de control por su id.
    pub fn set_by_port(&self, port_id: u32, value: f32) {
        if let Some(i) = self.params.iter().position(|p| p.id == port_id) {
            let p = &self.params[i];
            self.set(i, value.clamp(p.min, p.max));
        }
    }

    /// (id, nombre, valor 0..1) tal como los espera la UI.
    pub fn ui_params(&self) -> Vec<(String, String, f32)> {
        self.params
            .iter()
            .enumerate()
            .map(|(i, p)| (p.id.to_string(), p.name.clone(), p.normalized(self.get(i))))
            .collect()
    }

    /// Estado del proyecto: JSON `[[símbolo, valor], …]`.
    pub fn save_state(&self) -> Option<Vec<u8>> {
        let v: Vec<(&str, f32)> = self
            .params
            .iter()
            .enumerate()
            .map(|(i, p)| (p.symbol.as_str(), self.get(i)))
            .collect();
        serde_json::to_vec(&v).ok()
    }

    pub fn load_state(&self, bytes: &[u8]) -> bool {
        let Ok(v) = serde_json::from_slice::<Vec<(String, f32)>>(bytes) else {
            return false;
        };
        for (symbol, value) in v {
            if let Some(i) = self.params.iter().position(|p| p.symbol == symbol) {
                let p = &self.params[i];
                self.set(i, value.clamp(p.min, p.max));
            }
        }
        true
    }
}

fn read_params(plugin: &livi::Plugin, world: &livi::World) -> (Vec<Param>, Vec<f32>) {
    let lilv = world.raw();
    let node = |uri: &str| lilv.new_uri(uri);
    let integer = node("http://lv2plug.in/ns/lv2core#integer");
    let toggled = node("http://lv2plug.in/ns/lv2core#toggled");
    let enumeration = node("http://lv2plug.in/ns/lv2core#enumeration");
    let sample_rate = node("http://lv2plug.in/ns/lv2core#sampleRate");
    let log = node("http://lv2plug.in/ns/ext/port-props#logarithmic");
    let hidden = node("http://lv2plug.in/ns/ext/port-props#notOnGUI");
    let designation = node("http://lv2plug.in/ns/lv2core#designation");

    let mut params = Vec::new();
    let mut defaults = Vec::new();
    for p in plugin.ports_with_type(livi::PortType::ControlInput) {
        let Some(port) = plugin.raw().port_by_index(p.index.0) else {
            continue;
        };
        // Puertos que gestiona el host (enabled, freewheel…) o sin rango.
        if port.has_property(&hidden)
            || port.has_property(&sample_rate)
            || port.value(&designation).iter().next().is_some()
        {
            continue;
        }
        let toggled = port.has_property(&toggled);
        let (min, max) = match (p.min_value, p.max_value) {
            (Some(a), Some(b)) if a.is_finite() && b.is_finite() && b > a => (a, b),
            _ if toggled => (0.0, 1.0),
            _ => continue,
        };
        let default = if p.default_value.is_finite() {
            p.default_value.clamp(min, max)
        } else {
            min
        };
        defaults.push(default);
        params.push(Param {
            id: p.index.0 as u32,
            symbol: p.symbol,
            name: p.name,
            min,
            max,
            integer: port.has_property(&integer) || port.has_property(&enumeration),
            toggled,
            logarithmic: port.has_property(&log),
        });
    }
    (params, defaults)
}

// ── Instancia ──

pub struct Lv2Slot {
    pub name: String,
    pub kind: PluginKind,
    pub controls: Arc<Controls>,
    /// Latencia declarada por el plugin, en frames.
    pub latency: u32,
    instance: livi::Instance,
    /// Último valor escrito en el plugin (bits).
    applied: Vec<u32>,
    /// Valor modulado para el próximo bloque; sin modulación manda la base.
    modulated: Vec<Option<f32>>,
    midi_urid: u32,
    /// Índice (entre los puertos atom de entrada) del que recibe MIDI.
    midi_port: Option<usize>,
    audio_in: Vec<Vec<f32>>,
    audio_out: Vec<Vec<f32>>,
    atom_in: Vec<livi::event::LV2AtomSequence>,
    atom_out: Vec<livi::event::LV2AtomSequence>,
    cv_in: Vec<Vec<f32>>,
    cv_out: Vec<Vec<f32>>,
}

fn latency_port(plugin: &livi::Plugin) -> Option<livi::PortIndex> {
    if !plugin.raw().has_latency() {
        return None;
    }
    plugin.raw().latency_port_index().map(livi::PortIndex)
}

/// Instancia el plugin `lv2:<URI>`. Hilo principal.
pub fn load(path: &str, sample_rate: u32, max_block: u32) -> Result<Lv2Slot, String> {
    let uri = path.strip_prefix(PREFIX).unwrap_or(path);
    let empty = host().lock().map_err(|_| "LV2 bloqueado")?.is_none();
    if empty {
        scan();
    }
    let guard = host().lock().map_err(|_| "LV2 bloqueado")?;
    let world = &guard.as_ref().ok_or("LV2 no disponible")?.world;
    let plugin = world
        .plugin_by_uri(uri)
        .ok_or_else(|| format!("plugin LV2 no instalado o no soportado: {uri}"))?;
    let max_block = max_block as usize;
    let features = features(world, max_block)?;
    // SAFETY: el plugin viene del sistema del usuario; los buffers que se le
    // conectan viven en el propio slot y duran toda cada llamada a `run`.
    let instance = unsafe { plugin.instantiate(features.clone(), sample_rate as f64) }
        .map_err(|e| format!("no se pudo instanciar: {e:?}"))?;

    let midi = world.raw().new_uri(MIDI_EVENT_URI);
    let midi_port = plugin
        .ports_with_type(livi::PortType::AtomSequenceInput)
        .position(|p| {
            plugin
                .raw()
                .port_by_index(p.index.0)
                .is_some_and(|port| port.supports_event(&midi))
        });
    let (params, defaults) = read_params(&plugin, world);
    let c = *plugin.port_counts();
    let buffers = |n: usize| (0..n).map(|_| vec![0.0f32; max_block]).collect::<Vec<_>>();
    let atoms = |n: usize| {
        (0..n)
            .map(|_| livi::event::LV2AtomSequence::new(&features, ATOM_CAPACITY))
            .collect::<Vec<_>>()
    };
    let mut slot = Lv2Slot {
        name: plugin.name(),
        kind: kind_of(&plugin),
        applied: defaults.iter().map(|v| v.to_bits()).collect(),
        modulated: vec![None; defaults.len()],
        controls: Arc::new(Controls {
            params,
            values: defaults.iter().map(|v| AtomicU32::new(v.to_bits())).collect(),
        }),
        latency: 0,
        midi_urid: features.midi_urid(),
        midi_port,
        audio_in: buffers(c.audio_inputs),
        audio_out: buffers(c.audio_outputs),
        atom_in: atoms(c.atom_sequence_inputs),
        atom_out: atoms(c.atom_sequence_outputs),
        cv_in: buffers(c.cv_inputs),
        cv_out: buffers(c.cv_outputs),
        instance,
    };
    // Un bloque en silencio: el puerto de latencia solo es válido tras `run`.
    if slot.run(max_block.min(256)) {
        slot.latency = latency_port(&plugin)
            .and_then(|i| slot.instance.control_output(i))
            .map_or(0, |v| v.max(0.0) as u32);
    }
    Ok(slot)
}

impl Lv2Slot {
    /// Escribe en el plugin los parámetros que hayan cambiado.
    fn sync_controls(&mut self) {
        for i in 0..self.applied.len() {
            let target = self.modulated[i]
                .take()
                .unwrap_or_else(|| self.controls.get(i));
            if target.to_bits() != self.applied[i] {
                self.applied[i] = target.to_bits();
                let port = livi::PortIndex(self.controls.params[i].id as usize);
                self.instance.set_control_input(port, target);
            }
        }
    }

    /// Cambio del usuario (UI / controlador): pasa a ser el valor base.
    pub fn set_param_normalized(&mut self, id: u32, norm: f32) {
        if let Some(i) = self.controls.params.iter().position(|p| p.id == id) {
            let v = self.controls.params[i].plain(norm);
            self.controls.set(i, v);
        }
    }

    /// Igual, pero por posición en la lista de parámetros.
    pub fn set_param_by_index(&mut self, i: usize, norm: f32) {
        if let Some(p) = self.controls.params.get(i) {
            let v = p.plain(norm);
            self.controls.set(i, v);
        }
    }

    /// Modulación: valor efectivo del próximo bloque, sin tocar la base guardada.
    pub fn modulate_param(&mut self, id: u32, norm: f32) {
        if let Some(i) = self.controls.params.iter().position(|p| p.id == id) {
            self.modulated[i] = Some(self.controls.params[i].plain(norm));
        }
    }

    fn run(&mut self, frames: usize) -> bool {
        self.sync_controls();
        let ports = livi::PortConnections {
            audio_inputs: self.audio_in.iter().map(Vec::as_slice),
            audio_outputs: self.audio_out.iter_mut().map(Vec::as_mut_slice),
            atom_sequence_inputs: self.atom_in.iter(),
            atom_sequence_outputs: self.atom_out.iter_mut(),
            cv_inputs: self.cv_in.iter().map(Vec::as_slice),
            cv_outputs: self.cv_out.iter_mut().map(Vec::as_mut_slice),
        };
        // SAFETY: todos los buffers son del slot, con capacidad >= `frames`.
        unsafe { self.instance.run(frames, ports) }.is_ok()
    }

    fn write_midi(&mut self, events: Option<&PluginEvents>, frames: usize) {
        for seq in &mut self.atom_in {
            seq.clear();
        }
        let (Some(q), Some(port)) = (events, self.midi_port) else {
            return;
        };
        let seq = &mut self.atom_in[port];
        for e in q.as_slice() {
            let msg = match e.kind {
                EvKind::NoteOn => [0x90 | (e.c & 0x0f), e.a, e.b],
                EvKind::NoteOff => [0x80 | (e.c & 0x0f), e.a, e.b],
                EvKind::Midi3 => [e.a, e.b, e.c],
                EvKind::Param | EvKind::NoteExpr => continue,
            };
            // Program change y channel pressure ocupan 2 bytes.
            let len = if matches!(msg[0] & 0xf0, 0xc0 | 0xd0) { 2 } else { 3 };
            let frame = (e.frame as usize).min(frames.saturating_sub(1)) as i64;
            let _ = seq.push_midi_event::<3>(frame, self.midi_urid, &msg[..len]);
        }
    }

    /// Instrumento (`input = None`) o efecto. Deja la salida estéreo en `out`.
    /// Devuelve false (sin tocar `out`) si el plugin no produjo audio.
    pub fn process(
        &mut self,
        events: Option<&PluginEvents>,
        input: Option<(&[f32], &[f32])>,
        frames: usize,
        out: &mut [[f32; crate::audio_io::MAX_BLOCK]; 2],
    ) -> bool {
        if frames == 0 || self.audio_out.is_empty() {
            return false;
        }
        if let Some((l, r)) = input {
            if self.audio_in.len() == 1 {
                // Efecto mono: recibe la mezcla de ambos canales.
                for f in 0..frames {
                    self.audio_in[0][f] = 0.5 * (l[f] + r[f]);
                }
            } else if self.audio_in.len() >= 2 {
                self.audio_in[0][..frames].copy_from_slice(&l[..frames]);
                self.audio_in[1][..frames].copy_from_slice(&r[..frames]);
            }
        }
        self.write_midi(events, frames);
        if !self.run(frames) {
            return false;
        }
        let right = 1.min(self.audio_out.len() - 1);
        out[0][..frames].copy_from_slice(&self.audio_out[0][..frames]);
        out[1][..frames].copy_from_slice(&self.audio_out[right][..frames]);
        true
    }

    /// Note FX: reemplaza las notas/MIDI de `q` por la salida del plugin.
    pub fn process_midi(&mut self, q: &mut PluginEvents, frames: usize) {
        if frames == 0 || self.atom_out.is_empty() || self.midi_port.is_none() {
            return;
        }
        self.write_midi(Some(q), frames);
        if !self.run(frames) {
            return; // si falla, las notas pasan sin transformar
        }
        // Conservar los eventos que no viajan como MIDI.
        let mut kept = 0usize;
        let mut keep = [None; MAX_PLUGIN_EVENTS];
        for e in q.as_slice() {
            if matches!(e.kind, EvKind::Param | EvKind::NoteExpr) {
                keep[kept] = Some(*e);
                kept += 1;
            }
        }
        q.clear();
        for e in keep.iter().take(kept).flatten() {
            q.push_ev(*e);
        }
        for ev in self.atom_out[0].iter() {
            if ev.event.body.type_ != self.midi_urid || ev.data.len() < 2 {
                continue;
            }
            let frame = (ev.event.time_in_frames.max(0) as usize).min(frames - 1) as u32;
            let (status, d1) = (ev.data[0], ev.data[1]);
            let d2 = ev.data.get(2).copied().unwrap_or(0);
            match status & 0xf0 {
                0x90 if d2 > 0 => q.note_on(frame, d1, d2, status & 0x0f),
                0x80 | 0x90 => q.note_off(frame, d1, d2, status & 0x0f),
                _ => q.midi3(frame, status, d1, d2),
            }
        }
        q.sort_by_frame();
    }
}
