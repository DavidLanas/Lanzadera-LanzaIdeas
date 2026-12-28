// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! Audio I/O con cpal (Fase 3B). Render por bloques:
//!   1) frame a frame: ClipEngine (sample-accurate) + notas MIDI + archivo + sinte
//!   2) por pista con plugin CLAP: process() del bloque con eventos time-stamped
//!   3) frame a frame: EQ → pan/volumen → master
//! Sin locks, sin alloc ni I/O en el callback: todos los buffers se reservan
//! antes de arrancar el stream.
use std::sync::Arc;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use lanzadera_core::control::ControlCmd;
use lanzadera_core::{ClipState, SessionAudio, TrackKind, MAX_TRACKS, TICKS_PER_BAR};
use ringbuf::traits::Consumer;
use std::sync::Mutex;

type RecSlot = Option<(usize, usize, crate::audio_record::RecordedClip)>;

/// Slot de grabación completada: el RT deposita al parar, el loader drena.
/// Handoff inspirado en Maolan (BSD-2) y MAGDA (GPL-3): el I/O de disco
/// nunca corre en el callback de audio.
pub static REC_SLOT: Mutex<RecSlot> = Mutex::new(None);

/// Pistas cuyo clip activo debe morir ya (borrado desde la UI).
/// La UI hace push; el RT drena con try_lock en array fijo, sin alloc.
/// Mismo handoff que REC_SLOT, inspirado en Maolan (BSD-2).
pub static KILL_TRACKS: Mutex<Vec<usize>> = Mutex::new(Vec::new());

/// Flag de stop global (⏹ Todo). La UI lo pone; el RT lo consume al
/// detectar la transición playing→stop. Pausa (⏸) NO lo pone, así que
/// el reloj no se resetea y al volver a Play retoma donde quedó.
pub static STOP_ALL_REQ: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

use crate::caja_drums::{default_kit_state, CajaEngine, CajaLoader, CajaScheduler, CajaStore};
use crate::clip_engine::{ClipEngine, ClipEvent};
use crate::eq::{EqBank, EqParams};
use crate::midi::{MidiMsg, MidiOut, MidiVoice};
use crate::rec::RecNote;
use crate::shared::{SampleData, SessionShared};
use crate::synth::Synth;
use caja_core::kit::{PadCfg, PadLive, ALL_LOCK, NUM_PADS};

#[derive(Clone, Copy, Default)]
struct GmBiquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: f32,
    z2: f32,
}
impl GmBiquad {
    #[inline]
    fn reset(&mut self) {
        self.z1 = 0.0;
        self.z2 = 0.0;
    }
    #[inline]
    fn set_lpf(&mut self, sr: f32, freq: f32, q: f32) {
        let f = freq.clamp(20.0, sr * 0.45);
        let w0 = 2.0 * std::f32::consts::PI * f / sr.max(1.0);
        let c = w0.cos();
        let s = w0.sin();
        let alpha = s / (2.0 * q.max(0.1));
        let b0 = (1.0 - c) * 0.5;
        let b1 = 1.0 - c;
        let b2 = (1.0 - c) * 0.5;
        let a0 = 1.0 + alpha;
        let a1 = -2.0 * c;
        let a2 = 1.0 - alpha;
        self.b0 = b0 / a0;
        self.b1 = b1 / a0;
        self.b2 = b2 / a0;
        self.a1 = a1 / a0;
        self.a2 = a2 / a0;
    }
    #[inline]
    fn set_hpf(&mut self, sr: f32, freq: f32, q: f32) {
        let f = freq.clamp(20.0, sr * 0.45);
        let w0 = 2.0 * std::f32::consts::PI * f / sr.max(1.0);
        let c = w0.cos();
        let s = w0.sin();
        let alpha = s / (2.0 * q.max(0.1));
        let b0 = (1.0 + c) * 0.5;
        let b1 = -(1.0 + c);
        let b2 = (1.0 + c) * 0.5;
        let a0 = 1.0 + alpha;
        let a1 = -2.0 * c;
        let a2 = 1.0 - alpha;
        self.b0 = b0 / a0;
        self.b1 = b1 / a0;
        self.b2 = b2 / a0;
        self.a1 = a1 / a0;
        self.a2 = a2 / a0;
    }
    #[inline]
    fn process(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }
}

/// Tamaño máximo de bloque que procesamos de una vez (los callbacks mayores
/// se trocean). Los plugins se activan con este max_frames_count.
pub const MAX_BLOCK: usize = 4096;
#[cfg(feature = "clap")]
const MAX_EVENTS: usize = crate::plugin_events::MAX_PLUGIN_EVENTS;

#[cfg(feature = "clap")]
use crate::clap_host::{self, Processor};
#[cfg(feature = "lv2")]
use crate::lv2_host;
#[cfg(feature = "vst3")]
use crate::vst3_slot;
#[cfg(feature = "clap")]
use clack_host::events::io::EventBuffer;
#[cfg(feature = "clap")]
use clack_host::prelude::*;

pub struct AudioHandle {
    /// Mantiene vivo el stream; con la feature clap el Drop lo suelta
    /// explícitamente para devolver los procesadores al hilo principal.
    #[allow(dead_code)]
    stream: Option<cpal::Stream>,
    pub sample_rate: u32,
    #[allow(dead_code)] // mantiene vivo el hilo del loader
    caja_loader: Option<CajaLoader>,
    #[cfg(feature = "clap")]
    /// (indice de pista, instancia). El indice permite abrir la GUI de la
    /// pista correcta: el orden de carga no es el orden de pista.
    instances: Vec<(usize, clap_host::Instance)>,
    /// Instancias de Note FX y FX CLAP. Id pseudo-pista (MAX_TRACKS + t para Note FX,
    /// 2*MAX_TRACKS + t para FX) para no chocar con las tablas por pista del instrumento.
    #[cfg(feature = "clap")]
    fx_instances: Vec<(usize, clap_host::Instance)>,
    #[cfg(feature = "clap")]
    retire_rx: Option<std::sync::mpsc::Receiver<clap_host::Stopped>>,
    /// Ventanas X11 de las GUI CLAP embebidas (plugins sin GUI flotante).
    #[cfg(feature = "clap")]
    clap_embed: crate::clap_gui::EmbedHost,
    /// Plugins VST3 vivos (pista, plugin compartido con el hilo de audio).
    /// Esta copia del Arc se suelta la ULTIMA (Drop), en el hilo principal.
    #[cfg(feature = "vst3")]
    vst3_handles: Vec<(
        usize,
        std::sync::Arc<std::sync::Mutex<vst3_host::plugin::Plugin>>,
    )>,
    #[cfg(feature = "vst3")]
    vst3_gui: crate::vst3_slot::Vst3Gui,
    /// FX VST3 vivos (se sueltan en el hilo de teardown junto a los demás).
    #[cfg(feature = "vst3")]
    fx_vst3_handles: Vec<(
        usize,
        std::sync::Arc<std::sync::Mutex<vst3_host::plugin::Plugin>>,
    )>,
    /// (pista, tipo, índice de slot, parámetros) de cada plugin LV2 cargado.
    #[cfg(feature = "lv2")]
    lv2_controls: Vec<(usize, u8, usize, Arc<lv2_host::Controls>)>,
    #[cfg(feature = "lv2")]
    lv2_gui_host: crate::lv2_gui::Lv2GuiHost,
    /// (pista, ranura 0=instrumento 1=Note FX 2=FX, ruta) de cada plugin cargado: sirve para
    /// saber a qué plugin pertenece el estado que se captura.
    loaded: Vec<(usize, u8, usize, String)>,
    #[allow(dead_code)] // mantiene vivo el stream de entrada
    in_stream: Option<crate::audio_input::AudioInputStream>,
    master_rec_writer: Option<hound::WavWriter<std::io::BufWriter<std::fs::File>>>,
    master_rec_path: String,
}

impl AudioHandle {
    /// Pide a cada plugin su estado y lo guarda (base64) en la sesión viva, para que el
    /// proyecto lo incluya y sobreviva a un reinicio del audio. Hilo principal.
    /// Solo se guarda el estado de plugins cuya ruta sigue siendo la de la pista.
    pub fn capture_plugin_states(&mut self, shared: &SessionShared) {
        // (pista, tipo 0=instrumento 1=Note FX 2=FX, índice de slot, estado en base64)
        #[allow(unused_mut)] // sin las features clap/vst3 no se añade nada
        let mut got: Vec<(usize, u8, usize, String)> = Vec::new();
        #[cfg(feature = "clap")]
        {
            for (t, inst) in self.instances.iter_mut() {
                if let Some(b) = clap_host::save_state(inst) {
                    got.push((*t, 0, 0, lanzadera_core::b64::encode(&b)));
                }
            }
            for (id, inst) in self.fx_instances.iter_mut() {
                if let Some((t, kind, i)) = crate::clap_gui::gui_id_slot(*id) {
                    if let Some(b) = clap_host::save_state(inst) {
                        got.push((t, kind, i, lanzadera_core::b64::encode(&b)));
                    }
                }
            }
        }
        #[cfg(feature = "vst3")]
        {
            for (t, h) in self.vst3_handles.iter() {
                if let Ok(pl) = h.lock() {
                    if let Ok(b) = pl.save_state() {
                        got.push((*t, 0, 0, lanzadera_core::b64::encode(&b)));
                    }
                }
            }
            for (id, h) in self.fx_vst3_handles.iter() {
                if let Some((t, kind, i)) = crate::clap_gui::gui_id_slot(*id) {
                    if let Ok(pl) = h.lock() {
                        if let Ok(b) = pl.save_state() {
                            got.push((t, kind, i, lanzadera_core::b64::encode(&b)));
                        }
                    }
                }
            }
        }
        #[cfg(feature = "lv2")]
        for (t, kind, i, c) in &self.lv2_controls {
            if let Some(b) = c.save_state() {
                got.push((*t, *kind, *i, lanzadera_core::b64::encode(&b)));
            }
        }
        if got.is_empty() {
            return;
        }
        let loaded = self.loaded.clone();
        shared.edit(|st| {
            for (t, kind, i, b) in got {
                let cur = if t == crate::clap_gui::MASTER_BUS {
                    st.master_fx_chain.get(i).map(|sl| sl.path.clone())
                } else if t == crate::clap_gui::GROOVE_BUS {
                    st.groove_fx_chain.get(i).map(|sl| sl.path.clone())
                } else {
                    let Some(tr) = st.tracks.get(t) else { continue };
                    match kind {
                        0 => tr.plugin_path.clone(),
                        1 => tr.note_fx_chain.get(i).map(|sl| sl.path.clone()),
                        _ => tr.fx_chain.get(i).map(|sl| sl.path.clone()),
                    }
                };
                if !loaded.iter().any(|(lt, lk, li, lp)| {
                    *lt == t && *lk == kind && *li == i && Some(lp) == cur.as_ref()
                }) {
                    continue;
                }
                if t == crate::clap_gui::MASTER_BUS {
                    if let Some(sl) = st.master_fx_chain.get_mut(i) {
                        sl.state = Some(b);
                    }
                } else if t == crate::clap_gui::GROOVE_BUS {
                    if let Some(sl) = st.groove_fx_chain.get_mut(i) {
                        sl.state = Some(b);
                    }
                } else if let Some(tr) = st.tracks.get_mut(t) {
                    match kind {
                        0 => tr.plugin_state = Some(b),
                        1 => {
                            if let Some(sl) = tr.note_fx_chain.get_mut(i) {
                                sl.state = Some(b);
                            }
                        }
                        _ => {
                            if let Some(sl) = tr.fx_chain.get_mut(i) {
                                sl.state = Some(b);
                            }
                        }
                    }
                }
            }
        });
    }

    /// Aplica un estado (base64) al plugin vivo. Devuelve true si se aplicó.
    pub fn apply_plugin_state_live(
        &mut self,
        track: usize,
        kind: u8,
        slot_index: usize,
        state_b64: &str,
    ) -> bool {
        let Some(bytes) = lanzadera_core::b64::decode(state_b64) else {
            return false;
        };
        #[cfg(feature = "lv2")]
        if let Some((.., c)) = self
            .lv2_controls
            .iter()
            .find(|(t, k, i, _)| *t == track && *k == kind && (kind == 0 || *i == slot_index))
        {
            return c.load_state(&bytes);
        }
        #[cfg(feature = "clap")]
        {
            if kind == 0 {
                if let Some((_, inst)) = self.instances.iter_mut().find(|(i, _)| *i == track) {
                    return clap_host::load_state(inst, &bytes);
                }
            } else {
                let id = match kind {
                    1 => crate::clap_gui::nfx_gui_id(track, slot_index),
                    _ => crate::clap_gui::fx_gui_id(track, slot_index),
                };
                if let Some((_, inst)) = self.fx_instances.iter_mut().find(|(i, _)| *i == id) {
                    return clap_host::load_state(inst, &bytes);
                }
            }
        }
        #[cfg(feature = "vst3")]
        {
            if kind == 0 {
                if let Some((_, h)) = self.vst3_handles.iter().find(|(i, _)| *i == track) {
                    if let Ok(mut pl) = h.lock() {
                        return pl.load_state(&bytes).is_ok();
                    }
                }
            } else {
                let id = match kind {
                    1 => crate::clap_gui::nfx_gui_id(track, slot_index),
                    _ => crate::clap_gui::fx_gui_id(track, slot_index),
                };
                if let Some((_, h)) = self.fx_vst3_handles.iter().find(|(i, _)| *i == id) {
                    if let Ok(mut pl) = h.lock() {
                        return pl.load_state(&bytes).is_ok();
                    }
                }
            }
        }
        let _ = (track, kind, slot_index, bytes);
        false
    }
}

#[cfg(feature = "clap")]
impl AudioHandle {
    /// Atiende la peticion de abrir/cerrar la interfaz de un plugin (CLAP o
    /// VST3) y mantiene vivas las GUI abiertas. Se llama CADA frame desde el
    /// hilo principal (App::update), nunca desde RT.
    pub fn poll_gui_requests(&mut self, shared: &SessionShared) {
        // Ventanas flotantes que el usuario cerro desde su propio boton: hay
        // que acusar recibo con destroy mientras la instancia sigue viva.
        for (t, destroyed) in crate::clap_gui::take_closed() {
            if let Some((_, inst)) = self.instances.iter_mut().find(|(i, _)| *i == t) {
                crate::clap_gui::ack_closed(inst, t, destroyed);
            } else if let Some((_, inst)) = self.fx_instances.iter_mut().find(|(i, _)| *i == t) {
                crate::clap_gui::ack_closed(inst, t, destroyed);
            } else {
                // La instancia ya no existe; limpiar estado para no bloquear reapertura.
                crate::clap_gui::set_open(t, false);
                crate::clap_gui::set_created(t, false);
            }
        }
        // GUI CLAP embebidas: cierre por la X y resizes del plugin.
        crate::clap_services::poll(&mut self.instances);
        crate::clap_services::poll(&mut self.fx_instances);
        crate::clap_gui::poll_embedded(&mut self.instances, &mut self.clap_embed);
        crate::clap_gui::poll_embedded(&mut self.fx_instances, &mut self.clap_embed);

        // GUI VST3: run loop del plugin + cierre por la X.
        #[cfg(feature = "vst3")]
        for t in self.vst3_gui.poll(&self.vst3_handles) {
            crate::clap_gui::set_open(t, false);
            println!("[gui] pista {}: el usuario cerro la ventana VST3", t + 1);
        }
        #[cfg(feature = "vst3")]
        for id in self.vst3_gui.poll(&self.fx_vst3_handles) {
            crate::clap_gui::set_open(id, false);
            println!(
                "[gui] FX pista {}: el usuario cerro la ventana VST3",
                crate::clap_gui::gui_id_track(id) + 1
            );
        }

        // GUI LV2 (X11UI): idle + cierre por la X.
        #[cfg(feature = "lv2")]
        self.lv2_gui_host.poll();

        // Reflejar cambios de GUI -> parámetros expuestos (ventana params / Device).
        // Limitado a ~8 Hz: leer todos los parámetros cada frame bloqueaba el hilo principal.
        let reflect = crate::clap_gui::reflect_due();
        for (t, inst) in self.instances.iter_mut() {
            if reflect && crate::clap_gui::state(*t).1 {
                let params = crate::clap_host::read_params(inst);
                if !params.is_empty() {
                    let v: Vec<(String, String, f32)> = params
                        .iter()
                        .map(|p| (p.id.to_string(), p.name.clone(), p.value))
                        .collect();
                    shared.set_plugin_params(*t, v);
                }
            }
        }
        for (id, inst) in self.fx_instances.iter_mut() {
            if reflect && crate::clap_gui::state(*id).1 {
                let params = crate::clap_host::read_params(inst);
                if !params.is_empty() {
                    if let Some((t, kind, slot)) = crate::clap_gui::gui_id_slot(*id) {
                        let device = shared.state.lock().ok().and_then(|st| {
                            st.tracks.get(t).and_then(|tr| {
                                let chain = if kind == 1 { &tr.note_fx_chain } else { &tr.fx_chain };
                                chain.get(slot).map(|sl| {
                                    if kind == 1 {
                                        lanzadera_core::remote::DeviceRef::NoteFx { slot_uid: sl.slot_uid }
                                    } else {
                                        lanzadera_core::remote::DeviceRef::Fx { slot_uid: sl.slot_uid }
                                    }
                                })
                            })
                        });
                        if let Some(device) = device {
                            let v: Vec<(String, String, f32)> = params
                                .iter()
                                .map(|p| (p.id.to_string(), p.name.clone(), p.value))
                                .collect();
                            shared.set_chain_plugin_params(t, device, v);
                        }
                    }
                }
            }
        }
        #[cfg(feature = "vst3")]
        for (t, handle) in self.vst3_handles.iter() {
            if reflect && crate::clap_gui::state(*t).1 {
                if let Ok(pl) = handle.try_lock() {
                    let params = crate::vst3_slot::describe_params(&pl);
                    if !params.is_empty() {
                        let v: Vec<(String, String, f32)> = params
                            .iter()
                            .map(|p| (p.id.to_string(), p.name.clone(), p.value as f32))
                            .collect();
                        drop(pl);
                        shared.set_plugin_params(*t, v);
                    }
                }
            }
        }
        #[cfg(feature = "vst3")]
        for (id, handle) in self.fx_vst3_handles.iter() {
            if reflect && crate::clap_gui::state(*id).1 {
                if let Ok(pl) = handle.try_lock() {
                    let params = crate::vst3_slot::describe_params(&pl);
                    if !params.is_empty() {
                        let v: Vec<(String, String, f32)> = params
                            .iter()
                            .map(|p| (p.id.to_string(), p.name.clone(), p.value as f32))
                            .collect();
                        drop(pl);
                        if let Some((t, kind, slot)) = crate::clap_gui::gui_id_slot(*id) {
                            let device = shared.state.lock().ok().and_then(|st| {
                                st.tracks.get(t).and_then(|tr| {
                                    let chain = if kind == 1 { &tr.note_fx_chain } else { &tr.fx_chain };
                                    chain.get(slot).map(|sl| {
                                        if kind == 1 {
                                            lanzadera_core::remote::DeviceRef::NoteFx { slot_uid: sl.slot_uid }
                                        } else {
                                            lanzadera_core::remote::DeviceRef::Fx { slot_uid: sl.slot_uid }
                                        }
                                    })
                                })
                            });
                            if let Some(device) = device {
                                shared.set_chain_plugin_params(t, device, v);
                            }
                        }
                    }
                }
            }
        }

        // Reflejar params de plugins LV2 con GUI abierta (UI nativa -> ventana genérica).
        #[cfg(feature = "lv2")]
        if reflect {
            for (t, kind, slot_index, controls) in &self.lv2_controls {
                let gui_id = match *kind {
                    0 => *t,
                    1 => crate::clap_gui::nfx_gui_id(*t, *slot_index),
                    _ => crate::clap_gui::fx_gui_id(*t, *slot_index),
                };
                if !self.lv2_gui_host.is_open(gui_id) { continue; }
                let v = controls.ui_params();
                if v.is_empty() { continue; }
                if *kind == 0 {
                    shared.set_plugin_params(*t, v);
                } else {
                    let device = shared.state.lock().ok().and_then(|st| {
                        st.tracks.get(*t).and_then(|tr| {
                            let chain = if *kind == 1 { &tr.note_fx_chain } else { &tr.fx_chain };
                            chain.get(*slot_index).map(|sl| {
                                if *kind == 1 { lanzadera_core::remote::DeviceRef::NoteFx { slot_uid: sl.slot_uid } }
                                else { lanzadera_core::remote::DeviceRef::Fx { slot_uid: sl.slot_uid } }
                            })
                        })
                    });
                    if let Some(device) = device {
                        shared.set_chain_plugin_params(*t, device, v);
                    }
                }
            }
        }

        let Some(t) = crate::clap_gui::take_request() else {
            return;
        };
        // Abrir una GUI recién cerrada: esperar a que el plugin termine de desmontar la
        // anterior (ventana, hilo, contexto GL). La petición se reencola y se reintenta.
        if !crate::clap_gui::state(t).1 && crate::clap_gui::reopen_wait(t).is_some() {
            crate::clap_gui::request_toggle(t);
            return;
        }
        let title = if t == crate::clap_gui::MASTER_BUS {
            "Lanzadera · Master FX".to_string()
        } else if t == crate::clap_gui::GROOVE_BUS {
            "Lanzadera · Groove FX".to_string()
        } else {
            format!("Lanzadera · pista {}", t + 1)
        };

        #[cfg(feature = "vst3")]
        if let Some((_, plugin)) = self.vst3_handles.iter().find(|(i, _)| *i == t) {
            match self.vst3_gui.toggle(t, plugin) {
                Ok(open) => {
                    crate::clap_gui::set_open(t, open);
                    println!(
                        "[gui] pista {}: {}",
                        t + 1,
                        if open {
                            "abierta (VST3)"
                        } else {
                            "cerrada (VST3)"
                        }
                    );
                }
                Err(e) => crate::clap_gui::notify(format!("[gui] pista {}: {}", t + 1, e)),
            }
            return;
        }
        // ── VST3 FX (pseudo-id del hueco) ──
        #[cfg(feature = "vst3")]
        if let Some((_, plugin)) = self.fx_vst3_handles.iter().find(|(i, _)| *i == t) {
            let pista = crate::clap_gui::gui_id_track(t);
            match self.vst3_gui.toggle(t, plugin) {
                Ok(open) => {
                    crate::clap_gui::set_open(t, open);
                    println!(
                        "[gui] FX pista {}: {}",
                        pista + 1,
                        if open {
                            "abierta (VST3)"
                        } else {
                            "cerrada (VST3)"
                        }
                    );
                }
                Err(e) => crate::clap_gui::notify(format!("[gui] FX pista {}: {}", pista + 1, e)),
            }
            return;
        }

        if let Some((_, inst)) = self.instances.iter_mut().find(|(i, _)| *i == t) {
            match crate::clap_gui::toggle(inst, t, &title, &mut self.clap_embed) {
                Ok(()) => {
                    let (_, open) = crate::clap_gui::state(t);
                    println!(
                        "[gui] pista {}: {}",
                        t + 1,
                        if open { "abierta" } else { "cerrada" }
                    );
                }
                Err(e) => crate::clap_gui::notify(format!("[gui] pista {}: {}", t + 1, e)),
            }
            return;
        }
        if let Some((_, inst)) = self.fx_instances.iter_mut().find(|(i, _)| *i == t) {
            let pista = crate::clap_gui::gui_id_track(t);
            let kind = if t >= crate::clap_gui::fx_gui_id(0, 0) {
                "FX"
            } else {
                "Note FX"
            };
            let ftitle = if kind == "FX" && pista == crate::clap_gui::MASTER_BUS {
                "Lanzadera · Master FX".to_string()
            } else if kind == "FX" && pista == crate::clap_gui::GROOVE_BUS {
                "Lanzadera · Groove FX".to_string()
            } else {
                format!("Lanzadera · {} pista {}", kind, pista + 1)
            };
            match crate::clap_gui::toggle(inst, t, &ftitle, &mut self.clap_embed) {
                Ok(()) => {
                    let (_, open) = crate::clap_gui::state(t);
                    println!(
                        "[gui] {} {}: {}",
                        kind,
                        bus_label(pista),
                        if open { "abierta" } else { "cerrada" }
                    );
                }
                Err(e) => {
                    crate::clap_gui::notify(format!("[gui] {} {}: {}", kind, bus_label(pista), e))
                }
            }
            return;
        }
        #[cfg(feature = "lv2")]
        if crate::lv2_gui::is_lv2_gui(t) {
            match self.lv2_gui_host.toggle(t, &title) {
                Ok(()) => {}
                Err(e) => crate::clap_gui::notify(format!("[gui] LV2 {}: {}", bus_label(crate::clap_gui::gui_id_track(t)), e)),
            }
            return;
        }
        crate::clap_gui::notify(format!(
            "[gui] {} no tiene plugin cargado",
            bus_label(crate::clap_gui::gui_id_track(t))
        ));
    }
}

#[cfg(feature = "clap")]
impl AudioHandle {
    /// No-RT: abre/cierra WAV y drena ring buffer (llamar desde hilo UI).
    pub fn poll_master_rec_io(&mut self, shared: &SessionShared) {
        use std::sync::atomic::Ordering as O;
        if shared.master_rec_stop.swap(false, O::Relaxed) {
            while let Some(v) = shared.master_rec_rb.pop() {
                if let Some(w) = &mut self.master_rec_writer {
                    let _ = w.write_sample(v);
                }
            }
            if let Some(w) = self.master_rec_writer.take() {
                let done = shared.master_rec_frames.load(O::Relaxed);
                let secs = done as f64 / self.sample_rate.max(1) as f64;
                let path = self.master_rec_path.clone();
                let msg = match w.finalize() {
                    Ok(_) => format!("REC guardado · {} · {:.1}s", path, secs),
                    Err(e) => format!("REC: no se pudo cerrar el WAV: {e}"),
                };
                if let Ok(mut i) = shared.master_rec_info.lock() {
                    *i = msg;
                }
            }
            shared.master_rec_active.store(false, O::Relaxed);
        }
        if shared.master_rec_start.swap(false, O::Relaxed) {
            if let Some(w) = self.master_rec_writer.take() {
                let _ = w.finalize();
            }
            shared.master_rec_rb.clear();
            let path = shared
                .master_rec_path
                .try_lock()
                .map(|p| p.clone())
                .unwrap_or_default();
            self.master_rec_path = path.clone();
            if !path.is_empty() {
                let file = std::path::Path::new(&path);
                if let Some(dir) = file.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                let spec = hound::WavSpec {
                    channels: 2,
                    sample_rate: self.sample_rate,
                    bits_per_sample: 16,
                    sample_format: hound::SampleFormat::Int,
                };
                match std::fs::File::create(file).and_then(|f| {
                    let buf = std::io::BufWriter::with_capacity(1 << 19, f);
                    hound::WavWriter::new(buf, spec)
                        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))
                }) {
                    Ok(w) => {
                        self.master_rec_writer = Some(w);
                        shared.master_rec_frames.store(0, O::Relaxed);
                        shared.master_rec_active.store(true, O::Relaxed);
                        if let Ok(mut i) = shared.master_rec_info.lock() {
                            *i = "REC grabando…".into();
                        }
                    }
                    Err(e) => {
                        let msg = format!("REC: no se pudo crear {}: {e}", path);
                        if let Ok(mut i) = shared.master_rec_info.lock() {
                            *i = msg;
                        }
                    }
                }
            }
        }
        if self.master_rec_writer.is_some() {
            let mut n = 0usize;
            while let Some(v) = shared.master_rec_rb.pop() {
                if let Some(w) = &mut self.master_rec_writer {
                    let _ = w.write_sample(v);
                }
                n += 1;
                if n > 96000 {
                    break;
                }
            }
        }
    }
}

#[cfg(feature = "clap")]
impl Drop for AudioHandle {
    fn drop(&mut self) {
        // 0) Cerrar las GUI abiertas ANTES de soltar nada: la ventana del
        //    plugin debe destruirse mientras la instancia sigue viva.
        crate::clap_gui::close_all(&mut self.instances, &mut self.clap_embed);
        crate::clap_gui::close_all(&mut self.fx_instances, &mut self.clap_embed);
        for t in 0..crate::clap_gui::MAX_PLUGIN_SLOTS {
            crate::clap_services::clear_track(t);
        }
        #[cfg(feature = "vst3")]
        {
            for (t, _) in self.vst3_handles.iter() {
                crate::clap_gui::set_open(*t, false);
            }
            for (id, _) in self.fx_vst3_handles.iter() {
                crate::clap_gui::set_open(*id, false);
            }
        }
        // 1) Soltar el stream dropea el Renderer, que devuelve los procesadores.
        self.stream.take();
        // 1b) Teardown VST3 en HILO APARTE: cerrar un editor o destruir un
        //     plugin yabridge/wine puede bloquearse (teardown del bridge).
        //     Hacerlo en el hilo principal congelaba la app al cambiar de
        //     plugin. En un hilo suelto, un bloqueo se queda ahí: la app
        //     sigue viva con el nuevo handle de audio.
        #[cfg(feature = "vst3")]
        {
            let mut gui = std::mem::take(&mut self.vst3_gui);
            let handles = std::mem::take(&mut self.vst3_handles);
            let fx_handles = std::mem::take(&mut self.fx_vst3_handles);
            std::thread::Builder::new()
                .name("vst3-teardown".into())
                .spawn(move || {
                    gui.close_all(); // editores primero (la vista antes que el plugin)
                    drop(handles); // luego los plugins (teardown wine)
                    drop(fx_handles); // y los FX
                })
                .ok();
        }
        // 2) Desactivar cada procesador con su instancia (hilo principal).
        if let Some(rx) = &self.retire_rx {
            while let Ok(p) = rx.recv_timeout(std::time::Duration::from_millis(300)) {
                if let Some((_, inst)) = self.instances.iter_mut().find(|(_, i)| p.matches(i)) {
                    inst.deactivate(p);
                } else if let Some((_, inst)) =
                    self.fx_instances.iter_mut().find(|(_, i)| p.matches(i))
                {
                    inst.deactivate(p);
                }
            }
        }
    }
}

struct TrackVoice {
    audio: Option<Arc<SampleData>>,
    midi: Option<MidiVoice>,
}

/// Nota en vivo pendiente de cerrar en la grabación.
/// `sustain_held` marca el note-off ocurrido con el pedal pisado: la duración
/// definitiva se escribe cuando se suelta el pedal (o al cerrar la grabación).
#[derive(Clone, Copy)]
struct RecPendingNote {
    note: u8,
    vel: u8,
    tick: u32,
    sustain_held: bool,
}

/// Duración grabada en ticks. Con overdub el note-off puede caer en la vuelta
/// siguiente, así que envolvemos sobre el largo del loop.
fn recorded_duration(overdub: bool, loop_ticks: u32, start: u32, now: u32) -> u32 {
    if overdub {
        let lt = loop_ticks.max(1);
        if now >= start {
            now - start
        } else {
            lt.saturating_sub(start) + now
        }
    } else {
        now.saturating_sub(start)
    }
}

pub(crate) struct Renderer {
    engine: ClipEngine,
    /// Para dejar el estado de reproducción al destruirse el motor (reinicio de audio).
    snap_sink: Option<std::sync::Arc<SessionShared>>,
    /// Eventos de reanudación que se inyectan en el primer bloque tras un reinicio.
    restore_events: Vec<ClipEvent>,
    arrange: crate::arrange_engine::ArrangeEngine,
    arrange_rt_arc: Option<std::sync::Arc<crate::arrange_engine::ArrangementRt>>,
    synth: Synth,
    eq: EqBank,
    groove_eq: crate::eq::TrackEq,
    voices: [TrackVoice; MAX_TRACKS],
    events: Vec<ClipEvent>,
    midi_out: MidiOut,
    gains: [(f32, f32, bool); MAX_TRACKS],
    /// Evaluador de modulación: estado de fase/hold, sin locks ni allocs.
    mod_rt: crate::modulation_rt::ModRuntime,
    peaks: [f32; MAX_TRACKS + 1],
    groove_peak: f32,
    // PDC por pista (delay lines preasignadas, sin alloc en RT)
    pdc_l: Vec<f32>,
    pdc_r: Vec<f32>,
    pdc_len: usize,
    pdc_cap: usize,
    pdc_pos: usize,
    pdc_delay: [usize; MAX_TRACKS],
    // Sidechain (primer FX): fuente por pista (255 = none)
    sc_source: [u8; MAX_TRACKS],
    sc_in: Box<[[f32; MAX_BLOCK]; 2]>,
    sc_error: [bool; MAX_TRACKS],
    sc_supported: [bool; MAX_TRACKS],
    wsola: [crate::time_stretch::Wsola; MAX_TRACKS],
    loop_gate_gain: [f32; MAX_TRACKS],
    loop_gate_step: f32,
    /// Firma de la ventana de loop por pista: (escena, inicio absoluto, largo,
    /// loop activo). Al cambiar, la voz MIDI se reinicia en el inicio de la
    /// ventana sin dejar notas colgadas.
    loop_sig: [(u8, i64, u32, bool); MAX_TRACKS],
    // FX nativos por pista
    delay_buf_l: Vec<f32>,
    delay_buf_r: Vec<f32>,
    delay_pos: [usize; MAX_TRACKS],
    delay_max: usize,
    // Delay nativo Echo (port del plugin echo_clap)
    echo_params: Box<[crate::echo_delay::Params; MAX_TRACKS]>,
    echo_procs: Box<[crate::echo_delay::processor::Processor; MAX_TRACKS]>,
    rv_buf: Vec<f32>,
    rv_pos: [usize; MAX_TRACKS * 4],
    was_playing: bool,
    /// Notas en vivo pendientes de cerrar (grabación).
    rec_pending: [Option<RecPendingNote>; 32],
    /// Pedal de sustain por pista (solo sinte interno; los plugins reciben el CC 64).
    sustain_down: [bool; MAX_TRACKS],
    /// Notas con note-off retenido por el pedal, por pista. Arrays fijos: sin alloc en RT.
    sustained: [[bool; 128]; MAX_TRACKS],
    rec_on: bool,
    /// (pista, escena) del clip que se está grabando, fijado al empezar la grabación.
    rec_clip: Option<(usize, usize)>,
    /// Último `rec_seq` atendido: cambia cuando se pide una grabación nueva sin parar la anterior.
    rec_seq_seen: u32,
    /// Frontera (tick global) en la que termina una toma cuyo cierre se pidió a mitad de
    /// compás: la captura sigue hasta ahí para no cortar acordes ni expresión.
    rec_stop_at: Option<u64>,
    /// Tick global del bloque anterior (detecta que el reloj retrocedió: reinicio de escena).
    rec_stop_prev: u64,
    /// (pista, escena) cuya toma de AUDIO está en curso (se fija al empezar; el cursor puede moverse).
    rec_audio_slot: Option<(usize, usize)>,
    /// Origen del loop de grabación (global_ticks al abrir la puerta).
    /// Las notas se graban relativas a este origen para que el primer
    /// ataque caiga en tick 0 del clip, no en el compás 2 del transporte.
    rec_origin_ticks: u64,
    /// Pista donde se está grabando MIDI libre (overdub OFF); se finaliza en la UI al soltar Rec.
    rec_free_midi: Option<(usize, usize)>,
    /// Último global_ticks visto: si retrocede (escena relanzada en play), Groove se reinicia.
    last_global_ticks: u64,
    channels: usize,
    sample_rate: u32,
    bufs: Box<[[[f32; MAX_BLOCK]; 2]; crate::clap_gui::CHAIN_TRACKS]>,
    #[cfg(feature = "clap")]
    plugins: [Option<Processor>; MAX_TRACKS],
    #[cfg(feature = "vst3")]
    vst3_plugins: [Option<vst3_slot::Vst3Slot>; MAX_TRACKS],
    #[cfg(feature = "lv2")]
    lv2_plugins: [Option<lv2_host::Lv2Slot>; MAX_TRACKS],
    /// Note FX LV2 por pista; se procesan después de los CLAP.
    #[cfg(feature = "lv2")]
    lv2_note_fx: [Vec<(u64, lv2_host::Lv2Slot)>; MAX_TRACKS],
    /// Cadena de Note FX CLAP por pista: transforman las notas, en orden, antes del instrumento.
    #[cfg(feature = "clap")]
    note_fx: [Vec<Processor>; MAX_TRACKS],
    /// Cadena de FX de audio por pista (CLAP o VST3 mezclados), procesada en orden de inserción.
    /// Los índices MASTER_BUS y GROOVE_BUS son cadenas de bus.
    fx_chains: [Vec<FxInst>; crate::clap_gui::CHAIN_TRACKS],
    // Scratch fijo del procesado de Note FX / FX: se reserva una vez, sin alloc en RT.
    #[cfg(feature = "clap")]
    nfx_in: EventBuffer,
    #[cfg(feature = "clap")]
    nfx_out: EventBuffer,
    #[cfg(feature = "clap")]
    nfx_src: Box<crate::plugin_events::PluginEvents>,
    #[cfg(feature = "clap")]
    nfx_keep: Box<crate::plugin_events::PluginEvents>,
    #[cfg(feature = "clap")]
    fxin: Box<[[f32; MAX_BLOCK]; 2]>,
    #[cfg(feature = "clap")]
    fx_ports: AudioPorts,
    #[cfg(feature = "clap")]
    ev: [EventBuffer; MAX_TRACKS],
    /// Cola neutral donde escriben los sitios de eventos. Solo flush_clap()
    /// la traduce al formato del plugin, justo antes de process().
    /// También la consume el sampler nativo (después de los Note FX).
    pev: Box<[crate::plugin_events::PluginEvents; MAX_TRACKS]>,
    /// Motor de sampler nativo por pista (voces + FX).
    sampler_tracks: Box<[crate::native_sampler::NativeSamplerTrack; MAX_TRACKS]>,
    /// Pista con sampler nativo activo en el bloque actual (snapshot POD).
    sampler_active_rt: [bool; MAX_TRACKS],
    #[cfg(feature = "clap")]
    pbuf: Box<[[f32; MAX_BLOCK]; 2]>,
    #[cfg(feature = "clap")]
    out_ports: AudioPorts,
    #[cfg(feature = "clap")]
    steady: u64,
    #[cfg(feature = "clap")]
    retire: Option<std::sync::mpsc::Sender<clap_host::Stopped>>,
    // ── Motor de drums de Caja (Fase 4A) ──
    caja_engine: CajaEngine,
    caja_store: std::sync::Arc<CajaStore>,
    caja_kit: Vec<PadCfg>,
    /// Snapshot del GrooveKit (gain/pan/mute/solo por pad), actualizado por bloque.
    caja_kit_live: [crate::groove_kit::PadMix; NUM_PADS],
    caja_host: [(u32, u8, u8); NUM_PADS],
    caja_buf: Box<[[f32; MAX_BLOCK]; 2]>,
    caja_trigs: [(u32, u8, f32); 64],
    caja_trig_count: usize,
    caja_scheduler: CajaScheduler,
    // FX globales del bus Groove
    groove_fx_filter_l: GmBiquad,
    groove_fx_filter_r: GmBiquad,
    groove_fx_delay_l: Box<[f32; 131072]>,
    groove_fx_delay_r: Box<[f32; 131072]>,
    groove_fx_delay_w: usize,
    groove_fx_tape_env: f32,
    /// Bus de retorno compartido por los sends del mixer.
    fx_return: crate::fx_return::FxReturn,
    fx_send_l: Box<[f32; MAX_BLOCK]>,
    fx_send_r: Box<[f32; MAX_BLOCK]>,
    fx_wet_l: Box<[f32; MAX_BLOCK]>,
    fx_wet_r: Box<[f32; MAX_BLOCK]>,
    record_engine: crate::audio_record::RecordEngine,
    was_recording: bool,
    audio_in_cons: Option<ringbuf::HeapCons<f32>>,
    audio_in_ch: u16,
    audio_in_scratch: Vec<f32>,
    rec_mono: Vec<f32>,
    /// Envelope residual del click del metrónomo (decay por sample).
    metro_env: f32,
    metro_freq: f32,
    metro_phase: f32,
}

/// Un plugin FX dentro de la cadena de una pista.
#[allow(dead_code)]
enum FxInst {
    #[cfg(feature = "clap")]
    Clap { proc: Processor, uid: u64 },
    #[cfg(feature = "vst3")]
    Vst3 { slot: vst3_slot::Vst3Slot, uid: u64 },
    #[cfg(feature = "lv2")]
    Lv2 { slot: lv2_host::Lv2Slot, uid: u64 },
}

#[cfg(feature = "lv2")]
fn restore_lv2_state(slot: &lv2_host::Lv2Slot, state: Option<&str>) {
    if let Some(bytes) = state.and_then(lanzadera_core::b64::decode) {
        slot.controls.load_state(&bytes);
    }
}

/// Nombre legible de una pista o de un bus con cadena FX propia.
#[inline]
fn bus_label(t: usize) -> String {
    if t == crate::clap_gui::MASTER_BUS {
        "Master".into()
    } else if t == crate::clap_gui::GROOVE_BUS {
        "Groove".into()
    } else {
        format!("pista {}", t + 1)
    }
}

#[cfg(feature = "clap")]
impl Drop for Renderer {
    fn drop(&mut self) {
        if let Some(sh) = &self.snap_sink {
            if let Ok(mut g) = sh.playback_snap.lock() {
                *g = Some(self.engine.snapshot());
            }
        }
        if let Some(tx) = &self.retire {
            for slot in self.plugins.iter_mut() {
                if let Some(p) = slot.take() {
                    let _ = tx.send(p.into_stopped());
                }
            }
            for chain in self.note_fx.iter_mut() {
                for p in chain.drain(..) {
                    let _ = tx.send(p.into_stopped());
                }
            }
            for chain in self.fx_chains.iter_mut() {
                for fx in chain.drain(..) {
                    match fx {
                        FxInst::Clap { proc, .. } => {
                            let _ = tx.send(proc.into_stopped());
                        }
                        #[cfg(feature = "vst3")]
                        FxInst::Vst3 { .. } => {}
                        #[cfg(feature = "lv2")]
                        FxInst::Lv2 { .. } => {}
                    }
                }
            }
        }
    }
}

impl Renderer {
    /// Constructor compartido (stream real y benchmark offline). Sin I/O ni cpal.
    #[allow(clippy::too_many_arguments)]
    fn new_for_stream(
        sample_rate: u32,
        channels: usize,
        pdc_cap: usize,
        pdc_len: usize,
        pdc_delay: [usize; MAX_TRACKS],
        sc_source: [u8; MAX_TRACKS],
        sc_supported: [bool; MAX_TRACKS],
        audio_in_cons: Option<ringbuf::HeapCons<f32>>,
        audio_in_ch: u16,
        caja_store: std::sync::Arc<CajaStore>,
        caja_kit: Vec<PadCfg>,
        caja_host: [(u32, u8, u8); NUM_PADS],
        caja_scheduler: CajaScheduler,
        #[cfg(feature = "clap")] plugins: [Option<Processor>; MAX_TRACKS],
        #[cfg(feature = "vst3")] vst3_plugins: [Option<vst3_slot::Vst3Slot>; MAX_TRACKS],
        #[cfg(feature = "clap")] note_fx: [Vec<Processor>; MAX_TRACKS],
        fx_chains: [Vec<FxInst>; crate::clap_gui::CHAIN_TRACKS],
        #[cfg(feature = "clap")] retire: Option<std::sync::mpsc::Sender<clap_host::Stopped>>,
    ) -> Self {
        Self {
            engine: ClipEngine::new(sample_rate as f64),
            snap_sink: None,
            restore_events: Vec::new(),
            arrange: crate::arrange_engine::ArrangeEngine::new(),
            arrange_rt_arc: None,
            synth: Synth::new(sample_rate as f32),
            eq: EqBank::new(),
            groove_eq: crate::eq::TrackEq::new(),
            voices: std::array::from_fn(|_| TrackVoice { audio: None, midi: None }),
            events: Vec::with_capacity(256),
            midi_out: MidiOut::new(),
            gains: [(0.0, 0.0, false); MAX_TRACKS],
            mod_rt: crate::modulation_rt::ModRuntime::default(),
            peaks: [0.0; MAX_TRACKS + 1],
            groove_peak: 0.0,
            pdc_l: vec![0.0f32; MAX_TRACKS * pdc_len],
            pdc_r: vec![0.0f32; MAX_TRACKS * pdc_len],
            pdc_len,
            pdc_cap,
            pdc_pos: 0,
            pdc_delay,
            sc_source,
            sc_in: Box::new([[0.0; MAX_BLOCK]; 2]),
            sc_error: [false; MAX_TRACKS],
            sc_supported,
            wsola: core::array::from_fn(|_| crate::time_stretch::Wsola::new()),
            loop_gate_gain: [1.0; MAX_TRACKS],
            loop_gate_step: 1.0 / (0.003 * (sample_rate as f32).max(1.0)),
            loop_sig: [(u8::MAX, 0, 0, false); MAX_TRACKS],
            delay_max: ((sample_rate as usize) * 2).max(96000),
            delay_buf_l: vec![0.0f32; MAX_TRACKS * ((sample_rate as usize) * 2).max(96000)],
            delay_buf_r: vec![0.0f32; MAX_TRACKS * ((sample_rate as usize) * 2).max(96000)],
            delay_pos: [0usize; MAX_TRACKS],
            echo_params: Box::new(std::array::from_fn(|_| crate::echo_delay::Params::new())),
            echo_procs: Box::new(std::array::from_fn(|_| crate::echo_delay::processor::Processor::new(sample_rate as f32))),
            rv_buf: vec![0.0f32; MAX_TRACKS * 4 * 4096],
            rv_pos: [0usize; MAX_TRACKS * 4],
            was_playing: false,
            rec_pending: [None; 32],
            sustain_down: [false; MAX_TRACKS],
            sustained: [[false; 128]; MAX_TRACKS],
            rec_on: false,
            rec_clip: None,
            rec_seq_seen: 0,
            rec_stop_at: None,
            rec_stop_prev: 0,
            rec_audio_slot: None,
            rec_origin_ticks: 0,
            rec_free_midi: None,
            last_global_ticks: 0,
            channels,
            sample_rate,
            bufs: Box::new([[[0.0; MAX_BLOCK]; 2]; crate::clap_gui::CHAIN_TRACKS]),
            #[cfg(feature = "clap")]
            plugins,
            #[cfg(feature = "vst3")]
            vst3_plugins,
            #[cfg(feature = "clap")]
            note_fx,
            #[cfg(feature = "lv2")]
            lv2_plugins: std::array::from_fn(|_| None),
            #[cfg(feature = "lv2")]
            lv2_note_fx: std::array::from_fn(|_| Vec::new()),
            fx_chains,
            #[cfg(feature = "clap")]
            nfx_in: EventBuffer::with_capacity(MAX_EVENTS),
            #[cfg(feature = "clap")]
            nfx_out: EventBuffer::with_capacity(MAX_EVENTS),
            #[cfg(feature = "clap")]
            nfx_src: Box::new(crate::plugin_events::PluginEvents::new()),
            #[cfg(feature = "clap")]
            nfx_keep: Box::new(crate::plugin_events::PluginEvents::new()),
            #[cfg(feature = "clap")]
            fxin: Box::new([[0.0; MAX_BLOCK]; 2]),
            #[cfg(feature = "clap")]
            fx_ports: AudioPorts::with_capacity(2, 1),
            #[cfg(feature = "clap")]
            ev: std::array::from_fn(|_| EventBuffer::with_capacity(MAX_EVENTS)),
            pev: Box::new(std::array::from_fn(|_| crate::plugin_events::PluginEvents::new())),
            sampler_tracks: Box::new(std::array::from_fn(|_| {
                crate::native_sampler::NativeSamplerTrack::new(sample_rate)
            })),
            sampler_active_rt: [false; MAX_TRACKS],
            #[cfg(feature = "clap")]
            pbuf: Box::new([[0.0; MAX_BLOCK]; 2]),
            #[cfg(feature = "clap")]
            out_ports: AudioPorts::with_capacity(2, 1),
            #[cfg(feature = "clap")]
            steady: 0,
            #[cfg(feature = "clap")]
            retire,
            caja_engine: CajaEngine::new(sample_rate as f32),
            caja_store,
            caja_kit,
            caja_kit_live: [crate::groove_kit::PadMix::default(); NUM_PADS],
            caja_host,
            caja_buf: Box::new([[0.0; MAX_BLOCK]; 2]),
            caja_trigs: std::array::from_fn(|_| (0, 0, 0.0)),
            caja_trig_count: 0,
            caja_scheduler,
            groove_fx_filter_l: GmBiquad::default(),
            groove_fx_filter_r: GmBiquad::default(),
            groove_fx_delay_l: Box::new([0.0; 131072]),
            groove_fx_delay_r: Box::new([0.0; 131072]),
            groove_fx_delay_w: 0,
            groove_fx_tape_env: 1.0,
            fx_return: crate::fx_return::FxReturn::new(sample_rate as f32),
            fx_send_l: Box::new([0.0; MAX_BLOCK]),
            fx_send_r: Box::new([0.0; MAX_BLOCK]),
            fx_wet_l: Box::new([0.0; MAX_BLOCK]),
            fx_wet_r: Box::new([0.0; MAX_BLOCK]),
            audio_in_cons,
            audio_in_ch,
            audio_in_scratch: Vec::with_capacity(MAX_BLOCK * (audio_in_ch.max(2) as usize)),
            rec_mono: Vec::with_capacity(MAX_BLOCK),
            metro_env: 0.0,
            metro_freq: 1000.0,
            metro_phase: 0.0,
            record_engine: crate::audio_record::RecordEngine::new(sample_rate, 180),
            was_recording: false,
        }
    }

    /// Constructor para benchmark offline (Fase 0): sin entrada, sin plugins, sin FX chains.
    pub fn new_for_bench(shared: std::sync::Arc<SessionShared>, sample_rate: u32) -> Self {
        {
            let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
            shared.sampler.set_sample_rate(sample_rate, &st);
        }
        let caja_store = shared.caja_store.clone();
        let caja_kit = default_kit_state().pads;
        let caja_host: [(u32, u8, u8); NUM_PADS] = std::array::from_fn(|i| (PadLive::default_for(i).seed, 0, ALL_LOCK));
        let caja_scheduler = CajaScheduler::new(shared.caja_sched.clone(), sample_rate as f64);
        let fx_chains: [Vec<FxInst>; crate::clap_gui::CHAIN_TRACKS] = std::array::from_fn(|_| Vec::new());
        Self::new_for_stream(
            sample_rate, 2, sample_rate as usize, sample_rate as usize,
            [0usize; MAX_TRACKS], [255u8; MAX_TRACKS], [false; MAX_TRACKS],
            None, 0,
            caja_store, caja_kit, caja_host, caja_scheduler,
            #[cfg(feature = "clap")] std::array::from_fn(|_| None),
            #[cfg(feature = "vst3")] std::array::from_fn(|_| None),
            #[cfg(feature = "clap")] std::array::from_fn(|_| Vec::new()),
            fx_chains,
            #[cfg(feature = "clap")] None,
        )
    }

    /// Procesa la cadena de inserts de audio de `t` sobre `self.bufs[t]`.
    /// `t` puede ser una pista o un bus (MASTER_BUS / GROOVE_BUS).
    fn route_tracks(&mut self, audio: &SessionAudio, n: usize, frames: usize) {
        for t in 0..n {
            let ta = &audio.tracks[t];
            if ta.kind == TrackKind::Master || ta.kind == TrackKind::Return {
                continue;
            }
            let Some(out_id) = ta.output else {
                continue;
            };
            let Some(target) = (0..n).find(|&i| audio.tracks[i].id == out_id) else {
                continue;
            };
            if target == t {
                continue;
            }
            if audio.tracks[target].kind != TrackKind::Group {
                continue;
            }
            for f in 0..frames {
                let sl = self.bufs[t][0][f];
                let sr = self.bufs[t][1][f];
                self.bufs[t][0][f] = 0.0;
                self.bufs[t][1][f] = 0.0;
                self.bufs[target][0][f] += sl;
                self.bufs[target][1][f] += sr;
            }
        }
    }

    fn process_inserts(&mut self, t: usize, frames: usize) {
        for ci in 0..self.fx_chains[t].len() {
            match &mut self.fx_chains[t][ci] {
                #[cfg(feature = "lv2")]
                FxInst::Lv2 { slot, .. } => {
                    let buf = &mut self.bufs[t];
                    let input = Some((&buf[0][..frames], &buf[1][..frames]));
                    if slot.process(None, input, frames, &mut self.pbuf) {
                        buf[0][..frames].copy_from_slice(&self.pbuf[0][..frames]);
                        buf[1][..frames].copy_from_slice(&self.pbuf[1][..frames]);
                    }
                }
                #[cfg(feature = "vst3")]
                FxInst::Vst3 { slot, .. } => {
                    let sc_src = self.sc_source[t] as usize;
                    let use_sc = ci == 0 && sc_src < MAX_TRACKS && sc_src != t;
                    let ok = if use_sc {
                        // copiar SC a scratch para evitar aliasing con bufs[t]
                        let [sl, sr] = &mut *self.sc_in;
                        sl[..frames].copy_from_slice(&self.bufs[sc_src][0][..frames]);
                        sr[..frames].copy_from_slice(&self.bufs[sc_src][1][..frames]);
                        vst3_slot::process_with_sidechain(
                            slot,
                            &[],
                            frames,
                            &self.bufs[t][0][..frames],
                            &self.bufs[t][1][..frames],
                            &sl[..frames],
                            &sr[..frames],
                        )
                    } else {
                        vst3_slot::process(
                            slot,
                            &[],
                            frames,
                            &self.bufs[t][0][..frames],
                            &self.bufs[t][1][..frames],
                        )
                    };
                    if !ok {
                        continue;
                    }
                    if slot.buffers.outputs.is_empty() {
                        continue;
                    }
                    let out_bus = &slot.buffers.outputs[0];
                    let ch_count = out_bus.channels.len().min(2);
                    if ch_count == 0 {
                        continue;
                    }
                    let buf = &mut self.bufs[t];
                    for f in 0..frames {
                        let l = out_bus.channels[0][f];
                        let r = if ch_count >= 2 {
                            out_bus.channels[1][f]
                        } else {
                            l
                        };
                        buf[0][f] = l;
                        buf[1][f] = r;
                    }
                }
                #[cfg(feature = "clap")]
                FxInst::Clap { proc, .. } => {
                    let Ok(started) = proc.ensure_processing_started() else {
                        continue;
                    };
                    let sc_src = self.sc_source[t] as usize;
                    let use_sc =
                        ci == 0 && self.sc_supported[t] && sc_src < MAX_TRACKS && sc_src != t;
                    let ok = {
                        let [il, ir] = &mut *self.fxin;
                        il[..frames].copy_from_slice(&self.bufs[t][0][..frames]);
                        ir[..frames].copy_from_slice(&self.bufs[t][1][..frames]);
                        let [pl, pr] = &mut *self.pbuf;
                        pl[..frames].fill(0.0);
                        pr[..frames].fill(0.0);
                        self.nfx_in.clear();
                        let input_events = self.nfx_in.as_input();
                        let mut output_events = OutputEvents::void();
                        if use_sc {
                            let [sl, sr] = &mut *self.sc_in;
                            sl[..frames].copy_from_slice(&self.bufs[sc_src][0][..frames]);
                            sr[..frames].copy_from_slice(&self.bufs[sc_src][1][..frames]);
                            let in_bufs = self.fx_ports.with_input_buffers([
                                AudioPortBuffer {
                                    latency: 0,
                                    channels: AudioPortBufferType::f32_input_only(
                                        [
                                            InputChannel::variable(&mut il[..frames]),
                                            InputChannel::variable(&mut ir[..frames]),
                                        ]
                                        .into_iter(),
                                    ),
                                },
                                AudioPortBuffer {
                                    latency: 0,
                                    channels: AudioPortBufferType::f32_input_only(
                                        [
                                            InputChannel::variable(&mut sl[..frames]),
                                            InputChannel::variable(&mut sr[..frames]),
                                        ]
                                        .into_iter(),
                                    ),
                                },
                            ]);
                            let mut audio_out =
                                self.out_ports.with_output_buffers([AudioPortBuffer {
                                    latency: 0,
                                    channels: AudioPortBufferType::f32_output_only(
                                        [&mut pl[..frames], &mut pr[..frames]].into_iter(),
                                    ),
                                }]);
                            started
                                .process(
                                    &in_bufs,
                                    &mut audio_out,
                                    &input_events,
                                    &mut output_events,
                                    Some(self.steady),
                                    None,
                                )
                                .is_ok()
                        } else {
                            let in_bufs = self.fx_ports.with_input_buffers([AudioPortBuffer {
                                latency: 0,
                                channels: AudioPortBufferType::f32_input_only(
                                    [
                                        InputChannel::variable(&mut il[..frames]),
                                        InputChannel::variable(&mut ir[..frames]),
                                    ]
                                    .into_iter(),
                                ),
                            }]);
                            let mut audio_out =
                                self.out_ports.with_output_buffers([AudioPortBuffer {
                                    latency: 0,
                                    channels: AudioPortBufferType::f32_output_only(
                                        [&mut pl[..frames], &mut pr[..frames]].into_iter(),
                                    ),
                                }]);
                            started
                                .process(
                                    &in_bufs,
                                    &mut audio_out,
                                    &input_events,
                                    &mut output_events,
                                    Some(self.steady),
                                    None,
                                )
                                .is_ok()
                        }
                    };
                    if !ok {
                        if use_sc {
                            self.sc_error[t] = true;
                        }
                        continue;
                    } // si el efecto falla, ese slot no altera la señal
                    if use_sc {
                        self.sc_error[t] = false;
                    }
                    let buf = &mut self.bufs[t];
                    for f in 0..frames {
                        buf[0][f] = self.pbuf[0][f];
                        buf[1][f] = self.pbuf[1][f];
                    }
                }
                #[cfg(not(any(feature = "clap", feature = "vst3")))]
                _ => {}
            }
        }
    }

    #[inline]
    fn has_plugin(&self, t: usize) -> bool {
        #[cfg(feature = "clap")]
        if self.plugins[t].is_some() {
            return true;
        }
        #[cfg(feature = "vst3")]
        if self.vst3_plugins[t].is_some() {
            return true;
        }
        #[cfg(feature = "lv2")]
        if self.lv2_plugins[t].is_some() {
            return true;
        }
        #[cfg(not(any(feature = "clap", feature = "vst3")))]
        let _ = t;
        false
    }

    /// `true` si la pista tiene sampler nativo activo en este bloque.
    #[inline]
    fn has_sampler(&self, t: usize) -> bool {
        self.sampler_active_rt.get(t).copied().unwrap_or(false)
    }

    /// `true` si la pista tiene cualquier instrumento (plugin externo o sampler nativo).
    #[inline]
    fn has_instrument(&self, t: usize) -> bool {
        self.has_plugin(t) || self.has_sampler(t)
    }

    fn push_note_expr(
        &mut self,
        t: usize,
        frame: u32,
        note: u8,
        ch: u8,
        gain: f32,
        pan: f32,
        pitch_cents: f32,
        timbre: f32,
        pressure: f32,
    ) {
        #[cfg(feature = "clap")]
        {
            use crate::plugin_events::NoteExprKind;
            if (gain - 1.0).abs() > 0.0001 {
                self.pev[t].note_expr(
                    frame,
                    note,
                    ch,
                    NoteExprKind::Volume,
                    (gain.max(0.0001) as f64).ln() * 20.0 / std::f64::consts::LN_10,
                );
            }
            if pan.abs() > 0.0001 {
                self.pev[t].note_expr(
                    frame,
                    note,
                    ch,
                    NoteExprKind::Pan,
                    ((pan.clamp(-1.0, 1.0) as f64) + 1.0) * 0.5,
                );
            }
            if pitch_cents.abs() > 0.01 {
                self.pev[t].note_expr(
                    frame,
                    note,
                    ch,
                    NoteExprKind::Tuning,
                    (pitch_cents as f64) / 100.0,
                );
            }
            if timbre.abs() > 0.0001 {
                self.pev[t].note_expr(
                    frame,
                    note,
                    ch,
                    NoteExprKind::Brightness,
                    ((timbre.clamp(-1.0, 1.0) as f64) + 1.0) * 0.5,
                );
            }
            if pressure.abs() > 0.0001 {
                self.pev[t].note_expr(
                    frame,
                    note,
                    ch,
                    NoteExprKind::Pressure,
                    pressure.clamp(0.0, 1.0) as f64,
                );
            }
        }
        #[cfg(not(feature = "clap"))]
        let _ = (t, frame, note, ch, gain, pan, pitch_cents, timbre, pressure);
    }

    /// Nota hacia el plugin (evento time-stamped) o hacia el sinte interno.
    fn note(&mut self, t: usize, frame: u32, msg: MidiMsg) {
        let _ = frame; // solo se usa con la feature clap
                       // Toda nota (clip, teclado en vivo, grabación) dispara también las
                       // envolventes ADSR de la pista, con independencia del plugin usado.
        match msg {
            MidiMsg::On { note, vel, .. } => self.mod_rt.note_on(t, note, vel),
            MidiMsg::Off { note, .. } => self.mod_rt.note_off(t, note),
        }
        // CLAP/VST3/LV2 y el sampler nativo leen la misma cola neutral `pev[t]`.
        // (Antes solo se miraba `plugins[t]` (CLAP): las notas de una pista
        // VST3 caian al sinte interno y el plugin VST3 nunca sonaba.)
        if self.has_instrument(t) {
            // Cola neutral: aqui ya no hay tipos de clack. El tope de eventos
            // lo aplica PluginEvents internamente.
            match msg {
                MidiMsg::On {
                    note,
                    vel,
                    ch,
                    gain,
                    pan,
                    pitch_cents,
                    timbre,
                    pressure,
                } => {
                    self.pev[t].note_on(frame, note, vel, ch);
                    self.push_note_expr(
                        t,
                        frame,
                        note,
                        ch,
                        gain,
                        pan,
                        pitch_cents,
                        timbre,
                        pressure,
                    );
                }
                MidiMsg::Off { note, vel, ch } => self.pev[t].note_off(frame, note, vel, ch),
            }
            return;
        }
        // Sin plugin de instrumento no hay voz: las pistas nuevas quedan vacías
        // (antes sonaba un sinte interno de desarrollo).
    }

    /// Tick relativo al origen de la grabación (o al playhead del clip activo).
    /// Overdub ON: envuelve en el loop del clip. Overdub OFF: grabación libre,
    /// el tick crece sin envolver para que el músico decida la duración.
    fn rec_tick(&self, audio: &SessionAudio, t: usize) -> u32 {
        if !(audio.overdub || audio.rec_into_existing) {
            let abs = self
                .engine
                .global_ticks()
                .saturating_sub(self.rec_origin_ticks);
            return abs.min(u32::MAX as u64) as u32;
        }
        let lt = audio.rec_loop_ticks.max(1) as u64;
        if let Some(a) = self.engine.active(t) {
            return a.playhead % lt as u32;
        }
        let abs = self
            .engine
            .global_ticks()
            .saturating_sub(self.rec_origin_ticks);
        (abs % lt) as u32
    }

    /// Cierra una nota pendiente y la publica en el anillo de grabación.
    fn flush_rec_note(&mut self, shared: &SessionShared, audio: &SessionAudio, slot: usize) {
        let Some(p) = self.rec_pending[slot].take() else {
            return;
        };
        let (t, sc) = self
            .rec_clip
            .unwrap_or((audio.rec_track as usize, audio.rec_scene as usize));
        let now = self.rec_tick(audio, t);
        let dur = recorded_duration(
            audio.overdub || audio.rec_into_existing,
            audio.rec_loop_ticks,
            p.tick,
            now,
        )
        .max(1);
        let _ = shared.rec_rx.push(RecNote {
            track: t as u8,
            scene: sc as u8,
            note: p.note,
            vel: p.vel,
            tick: p.tick,
            dur,
        });
    }

    /// Cierra la primera nota pendiente que coincide con `note`.
    fn flush_rec_note_by_pitch(&mut self, shared: &SessionShared, audio: &SessionAudio, note: u8) {
        let Some(slot) = self
            .rec_pending
            .iter()
            .position(|s| matches!(s, Some(p) if p.note == note))
        else {
            return;
        };
        self.flush_rec_note(shared, audio, slot);
    }

    /// Cierra todas las notas retenidas por el pedal.
    fn flush_sustained_rec_notes(&mut self, shared: &SessionShared, audio: &SessionAudio) {
        for slot in 0..self.rec_pending.len() {
            let held = matches!(self.rec_pending[slot], Some(p) if p.sustain_held);
            if held {
                self.flush_rec_note(shared, audio, slot);
            }
        }
    }

    /// Escribe los valores efectivos (base + offset) en los plugins. No toca
    /// el estado persistente: mañana el bloque vuelve a calcular desde la base.
    fn apply_mod_params(
        &mut self,
        audio: &lanzadera_core::audio_state::SessionAudio,
        acc: &crate::modulation_rt::ModParamAccum,
    ) {
        use crate::modulation_rt::ModRuntime;
        for e in acc.entries.iter().take(acc.count) {
            let Some(base) =
                ModRuntime::param_base(audio, e.track, e.dev_kind, e.slot_uid, e.native_id)
            else {
                continue;
            };
            let effective = (base + e.offset).clamp(0.0, 1.0);
            #[cfg(feature = "vst3")]
            {
                if e.dev_kind == 0 {
                    if let Some(slot) = self.vst3_plugins[e.track].as_mut() {
                        let _ = vst3_slot::set_param_normalized(slot, e.native_id, effective);
                    }
                } else if e.dev_kind == 2 {
                    for inst in &mut self.fx_chains[e.track] {
                        if let FxInst::Vst3 { slot, uid } = inst {
                            if *uid == e.slot_uid {
                                let _ =
                                    vst3_slot::set_param_normalized(slot, e.native_id, effective);
                            }
                        }
                    }
                }
            }
            #[cfg(feature = "lv2")]
            {
                if e.dev_kind == 0 {
                    if let Some(slot) = self.lv2_plugins[e.track].as_mut() {
                        slot.modulate_param(e.native_id, effective);
                    }
                } else if e.dev_kind == 2 {
                    for inst in &mut self.fx_chains[e.track] {
                        if let FxInst::Lv2 { slot, uid } = inst {
                            if *uid == e.slot_uid {
                                slot.modulate_param(e.native_id, effective);
                            }
                        }
                    }
                }
            }
            #[cfg(feature = "clap")]
            {
                let translated = if e.dev_kind == 0 {
                    crate::clap_params::param_plain_by_id(e.track, e.native_id, effective)
                } else {
                    crate::clap_params::param_plain_by_id_chain(
                        e.track,
                        e.dev_kind,
                        e.slot as usize,
                        e.native_id,
                        effective,
                    )
                };
                if let Some((id, plain)) = translated {
                    self.pev[e.track].param(0, id, plain);
                }
            }
            #[cfg(not(any(feature = "clap", feature = "vst3")))]
            let _ = effective;
        }
    }

    pub(crate) fn render(&mut self, out: &mut [f32], shared: &SessionShared) {
        let audio_base = *shared.audio.latest();
        // Refrescar SC runtime (atomics, sin locks)
        for i in 0..MAX_TRACKS {
            self.sc_source[i] =
                shared.track_fx_sidechain_source[i].load(std::sync::atomic::Ordering::Relaxed);
            self.sc_supported[i] =
                shared.track_fx_sidechain_supported[i].load(std::sync::atomic::Ordering::Relaxed);
        }
        // Hot PDC: si la latencia reportada cambia y cabe en buffer preasignado, aplica sin reinicio.
        let pdc_max = shared
            .pdc_samples
            .load(std::sync::atomic::Ordering::Relaxed) as usize;
        let pdc_applied = shared
            .pdc_applied_samples
            .load(std::sync::atomic::Ordering::Relaxed) as usize;
        if pdc_max != pdc_applied && pdc_max <= self.pdc_cap {
            for i in 0..MAX_TRACKS {
                let v = shared.track_latency_samples[i].load(std::sync::atomic::Ordering::Relaxed)
                    as usize;
                self.pdc_delay[i] = pdc_max.saturating_sub(v);
            }
            shared
                .pdc_applied_samples
                .store(pdc_max as u32, std::sync::atomic::Ordering::Relaxed);
        }

        // Leer el snapshot POD publicado por GrooveKit, sin locks.
        self.caja_kit_live = shared.kit.mix_snapshot();

        // Parámetros de dado/síntesis y estado en vivo (seed, slot, locks).
        // Todo POD: copia por valor, sin locks ni asignaciones. Así el motor
        // de Caja ve el kit real en vez de los defaults con los que arrancó.
        let eng = shared.kit.engine_snapshot();
        let live = shared.kit.snapshot_live();
        for i in 0..NUM_PADS {
            let k = &mut self.caja_kit[i];
            k.cfg = eng[i].param;
            k.bank = eng[i].bank;
            k.poly = eng[i].poly;
            k.choke_group = eng[i].choke_group;
            k.choker = eng[i].choker;
            k.solo = eng[i].solo;
            self.caja_host[i] = (live[i].seed, live[i].slot, live[i].mode);
        }

        // Publicar la mezcla al motor usando arrays fijos.
        let mute = std::array::from_fn(|i| self.caja_kit_live[i].mute);
        let solo = std::array::from_fn(|i| self.caja_kit_live[i].solo);
        let pan = std::array::from_fn(|i| self.caja_kit_live[i].pan);
        let gain = std::array::from_fn(|i| self.caja_kit_live[i].gain);
        let rate = std::array::from_fn(|i| eng[i].rate);
        let tone = std::array::from_fn(|i| eng[i].tone);
        let punch = std::array::from_fn(|i| eng[i].punch);
        self.caja_engine.set_mixer(&mute, &solo, &pan, &gain, &rate, &tone, &punch);

        let n = audio_base.track_count as usize;
        let frames = (out.len() / self.channels.max(1)).min(MAX_BLOCK);
        let channels = self.channels;

        // GM5: snapshot con automation ANTES de modulación/Caja; `Arc` no se crea en RT.
        let rt_arc = shared.arrangement_rt.load_full();
        let rt_default = crate::arrange_engine::ArrangementRt::default();
        let rt = rt_arc.as_deref().unwrap_or(&rt_default);
        let audio_owned = crate::arrange_engine::apply_arranger_automation_with_params(
            audio_base,
            rt,
            self.engine.position_ticks(),
            Some(&shared.param_rx),
        );
        let audio = &audio_owned;

        // Modulación: evalúa fuentes y calcula destinos de mezcla/Groove.
        // Todo desde el snapshot POD; ni un lock ni una asignación en RT.
        let global_ticks = self.engine.global_ticks() as u32;
        // Seek (Arranger → motor): consume `SessionShared::seek_req` (0 = none,
        // si no tick+1) y salta el transporte en el hilo de audio. Se aplica antes
        // de leer los ticks del bloque para que el playhead quede alineado.
        let seek_tick = shared.seek_req.load(std::sync::atomic::Ordering::Relaxed);
        if seek_tick > 0 {
            self.engine.seek_ticks(seek_tick - 1);
            shared
                .seek_req
                .store(0, std::sync::atomic::Ordering::Relaxed);
        }
        shared.transport_ticks.store(
            self.engine.global_ticks(),
            std::sync::atomic::Ordering::Relaxed,
        );
        shared.capture_tick.store(
            self.engine.timeline_ticks(),
            std::sync::atomic::Ordering::Relaxed,
        );
        self.mod_rt.eval_block_with_cc(
            audio,
            frames,
            self.sample_rate as f32,
            global_ticks,
            Some(&shared.midi_cc_bank),
        );
        let mod_mix = self.mod_rt.mix(audio);
        // Feedback lock-free para que la GUI pinte el valor efectivo (base +
        // modulación) junto al valor base de los controles.
        shared.rt.set_mod_groove_master(mod_mix.groove_master);
        for t in 0..n {
            shared
                .rt
                .set_mod_mix(t, mod_mix.volume[t], mod_mix.pan[t], mod_mix.sends[t][0]);
            let srcs = audio.mod_snapshot.patches[t].source_count as usize;
            for i in 0..srcs {
                shared.rt.set_mod_source(t, i, self.mod_rt.value(t, i));
            }
        }

        // Caja: recoge parámetros del kit una vez por bloque.
        self.caja_engine
            .begin_block(&self.caja_kit, &self.caja_host);

        for t in 0..n {
            let ta = &audio.tracks[t];
            let audible = !ta.mute && (!audio.any_solo || ta.solo);
            let pan = mod_mix.pan[t].clamp(-1.0, 1.0);
            let vol = mod_mix.volume[t].clamp(0.0, 1.0);
            let ang = (pan + 1.0) * std::f32::consts::FRAC_PI_4;
            self.gains[t] = (ang.cos() * vol, ang.sin() * vol, audible);
            self.eq.bands[t].update(EqParams {
                sr: self.sample_rate as f32,
                low: ta.eq_low,
                mid: ta.eq_mid,
                high: ta.eq_high,
                mid_f: ta.eq_mid_f,
                mid_q: ta.eq_mid_q,
                hpf_on: ta.hpf_on,
                lpf_on: ta.lpf_on,
                hpf_hz: ta.hpf_hz,
                lpf_hz: ta.lpf_hz,
            });
            let buf = &mut self.bufs[t];
            buf[0][..frames].fill(0.0);
            buf[1][..frames].fill(0.0);
        }
        for t in 0..n {
            self.pev[t].clear();
        }
        // Snapshot POD del sampler nativo: activo/inactivo por pista.
        self.sampler_active_rt = [false; MAX_TRACKS];
        for t in 0..n {
            self.sampler_active_rt[t] = audio.tracks[t].sampler.active;
        }

        // ── Cambios de parámetros por ID nativo (remote controls / Fase M) ──
        // La cola ParamMsg viene de UI/control; se drena una vez por bloque en
        // arrays fijos (sin alloc). CLAP recibe eventos ParamValue; VST3 toma
        // el valor normalizado justo antes de process(). Solo loads atómicos.
        let mut pending_params: [Option<crate::param_queue::ParamMsg>; 64] = [None; 64];
        let mut pending_n = 0usize;
        while pending_n < pending_params.len() {
            let Some(msg) = shared.param_rx.pop() else {
                break;
            };
            pending_params[pending_n] = Some(msg);
            pending_n += 1;
        }
        for msg in pending_params.iter().take(pending_n).flatten() {
            let t = msg.track as usize;
            if t >= n {
                continue;
            }
            let norm = f32::from_bits(msg.value_bits).clamp(0.0, 1.0);
            let dev = msg.dev_kind;
            #[cfg(feature = "vst3")]
            {
                if dev == crate::param_queue::ParamDevKind::Instrument as u8 {
                    if let Some(slot) = self.vst3_plugins[t].as_mut() {
                        let _ = vst3_slot::set_param_normalized(slot, msg.param_id, norm);
                    }
                } else if dev == crate::param_queue::ParamDevKind::Fx as u8 {
                    for inst in &mut self.fx_chains[t] {
                        if let FxInst::Vst3 { slot, uid } = inst {
                            if *uid == msg.slot_uid {
                                let _ = vst3_slot::set_param_normalized(slot, msg.param_id, norm);
                            }
                        }
                    }
                }
            }
            #[cfg(feature = "lv2")]
            {
                if dev == crate::param_queue::ParamDevKind::Instrument as u8 {
                    if let Some(slot) = self.lv2_plugins[t].as_mut() {
                        slot.set_param_normalized(msg.param_id, norm);
                    }
                } else if dev == crate::param_queue::ParamDevKind::Fx as u8 {
                    for inst in &mut self.fx_chains[t] {
                        if let FxInst::Lv2 { slot, uid } = inst {
                            if *uid == msg.slot_uid {
                                slot.set_param_normalized(msg.param_id, norm);
                            }
                        }
                    }
                } else {
                    for (uid, slot) in &mut self.lv2_note_fx[t] {
                        if *uid == msg.slot_uid {
                            slot.set_param_normalized(msg.param_id, norm);
                        }
                    }
                }
            }
            #[cfg(feature = "clap")]
            {
                let translated = if dev == crate::param_queue::ParamDevKind::Instrument as u8 {
                    crate::clap_params::param_plain_by_id(t, msg.param_id, norm)
                } else {
                    crate::clap_params::param_plain_by_id_chain(
                        t,
                        dev,
                        msg.slot as usize,
                        msg.param_id,
                        norm,
                    )
                };
                if let Some((id, plain)) = translated {
                    self.pev[t].param(0, id, plain);
                }
            }
            #[cfg(not(any(feature = "clap", feature = "vst3")))]
            let _ = (t, norm, dev, msg);
        }

        // Modulación de parámetros: offsets sobre la base de cada plugin.
        let mut mod_params = crate::modulation_rt::ModParamAccum::default();
        self.mod_rt.collect_param_offsets(&audio, &mut mod_params);
        self.apply_mod_params(&audio, &mod_params);

        // Al parar el transporte: soltar notas, volver a 1.1 y resetear el
        // scheduler de Groove Machine. Así el siguiente Play arranca el
        // loop de batería y los clips en el mismo downbeat (no en el
        // compás 2).
        if self.was_playing && !audio.playing {
            for t in 0..n {
                self.mod_rt.all_off(t);
                if self.has_instrument(t) {
                    if let Some(mv) = &mut self.voices[t].midi {
                        self.midi_out.clear();
                        mv.all_off(&mut self.midi_out);
                        for i in 0..self.midi_out.len {
                            let m = self.midi_out.msgs[i];
                            self.note(t, 0, m);
                        }
                    }
                    if self.has_sampler(t) {
                        self.pev[t].midi3(0, 0xB0, 123, 0);
                    }
                } else {
                    self.synth.all_off(t as u8);
                }
                // Reset también sin STOP_ALL: sustain no puede dejar notas pegadas en Arranger.
                self.synth.all_off(t as u8);
                self.mod_rt.all_off(t);
                self.sustain_down[t] = false;
                self.sustained[t] = [false; 128];
                #[cfg(feature = "clap")]
                if self.has_plugin(t) {
                    self.pev[t].midi3(0, 0xB0, 123, 0);
                }
            }
            // Pausa (⏸) NO resetea el reloj: al volver a Play retoma en el
            // mismo compás, alineado al ciclo de Groove. Solo el stop global
            // (⏹ Todo) vuelve todo a 1.1.
            if STOP_ALL_REQ.swap(false, std::sync::atomic::Ordering::Relaxed) {
                self.engine.reset_transport();
                self.caja_scheduler.reset();
                for t in 0..n {
                    self.synth.all_off(t as u8);
                    if self.has_sampler(t) {
                        self.pev[t].midi3(0, 0xB0, 123, 0);
                    }
                    self.mod_rt.all_off(t);
                    self.sustain_down[t] = false;
                    self.sustained[t] = [false; 128];
                }
            }
        }
        self.was_playing = audio.playing;

        // Ciclo de Groove (para alinear grabación y lanzamientos al mismo fraseo).
        let groove_loop = if shared
            .caja_sched
            .enabled
            .load(std::sync::atomic::Ordering::Relaxed)
        {
            shared.caja_sched.schedule.load_full().loop_ticks
        } else {
            0
        };
        self.engine.set_groove_loop_ticks(groove_loop);

        // Una grabación NUEVA pedida sin haber parado la anterior (pulsar otra ranura vacía de
        // una pista armada mientras se graba): este bloque se ve «parado», lo que cierra la toma
        // actual y reinicia la puerta de captura. El bloque siguiente ya espera la frontera.
        // Fin de toma cuantizado (como Bitwig): si el pad/botón se pulsa a mitad de compás
        // (p. ej. en 8.3), la toma NO se corta ahí; la captura sigue hasta la frontera del
        // quantize (el final de 8.4). Así los acordes y la expresión que aún suenan se graban
        // completos y el loop o la toma siguiente empiezan en la frontera, sin hueco.
        let now_t = self.engine.global_ticks();
        let user_ending = self.rec_on
            && self.rec_clip.is_some()
            && (!audio.recording || audio.rec_seq != self.rec_seq_seen);
        let stop_q = audio.rec_q_ticks as u64;
        let block_ticks = ((frames as f64 / self.engine.samples_per_tick().max(1.0)).ceil() as u64)
            .max(1);
        let mut defer_stop = false;
        let mut closing_chained = false;
        if user_ending && stop_q > 0 && audio.playing {
            let b = match self.rec_stop_at {
                Some(b) => b,
                None => {
                    let b = ((now_t + stop_q - 1) / stop_q) * stop_q;
                    self.rec_stop_at = Some(b);
                    b
                }
            };
            if now_t >= self.rec_stop_prev && now_t + block_ticks < b {
                defer_stop = true;
            } else {
                // Este bloque contiene la frontera (o el reloj retrocedió): la toma se cierra ya.
                self.rec_stop_at = None;
                closing_chained = audio.recording;
            }
        } else {
            self.rec_stop_at = None;
        }
        self.rec_stop_prev = now_t;
        let audio_defer;
        let audio: &SessionAudio = if defer_stop {
            let (rt, rs) = self
                .rec_clip
                .unwrap_or((audio.rec_track as usize, audio.rec_scene as usize));
            audio_defer = SessionAudio {
                recording: true,
                rec_seq: self.rec_seq_seen,
                rec_track: rt as u8,
                rec_scene: rs as u8,
                ..*audio
            };
            &audio_defer
        } else {
            audio
        };

        let forced_stop =
            audio.recording && self.rec_clip.is_some() && audio.rec_seq != self.rec_seq_seen;
        let audio_stopped;
        let audio: &SessionAudio = if forced_stop {
            self.rec_seq_seen = audio.rec_seq;
            audio_stopped = SessionAudio {
                recording: false,
                ..*audio
            };
            &audio_stopped
        } else {
            audio
        };
        if audio.recording && self.rec_clip.is_none() {
            self.rec_seq_seen = audio.rec_seq;
        }

        // Puerta de captura: quantize del clip alineado al ciclo de la batería.
        let mut rec_q = audio.rec_q_ticks;
        if rec_q > 0 && groove_loop > 0 {
            let gcd = |mut x: u64, mut y: u64| {
                while y != 0 {
                    let t = y;
                    y = x % y;
                    x = t;
                }
                x.max(1)
            };
            let q = rec_q as u64;
            let period = gcd(audio.rec_loop_ticks.max(1) as u64, groove_loop as u64);
            rec_q = (q / gcd(q, period) * period) as u32;
        }
        // Overdub sobre un clip que YA está sonando: se graba al instante, sin esperar la
        // frontera (como Bitwig). Si estaba parado, se lanza y la puerta espera con él.
        if audio.rec_into_existing
            && self
                .engine
                .active(audio.rec_track as usize)
                .map(|a| a.scene == audio.rec_scene)
                .unwrap_or(false)
        {
            rec_q = 0;
        }
        // Anticipación de la puerta de captura. `rec_gate` se evalúa una vez por bloque con el
        // tick del INICIO del bloque, así que la puerta abría hasta un bloque después de la
        // frontera y descartaba las notas tocadas justo en el 1.1 (o un poco antes, por la
        // latencia MIDI y la anticipación natural al tocar). Se adelanta el reloj de la puerta
        // lo que dura el bloque más un margen de 30 ms; el origen de la toma se calcula con ese
        // mismo reloj, de modo que las notas anticipadas caen en el tick 0.
        let gate_lookahead: u64 = if rec_q > 0 {
            let spt = self.engine.samples_per_tick().max(1.0);
            let frames_ahead = frames as f64 + 0.030 * self.sample_rate as f64;
            ((frames_ahead / spt).ceil() as u64).min(rec_q as u64 / 2)
        } else {
            0
        };
        let gate_now = self.engine.global_ticks() + gate_lookahead;
        let rec_live = rec_gate(audio.recording, audio.playing, rec_q, gate_now);
        if closing_chained {
            // La toma siguiente ya esperó hasta esta frontera: que abra en el bloque que sigue
            // en vez de esperar otro compás completo.
            REC_PRE_ARMED.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        // Pre-roll de captura: una proporción del quantize (1/16 del compás con quantize de 1
        // compás = una semicorchea), con un mínimo de 30 ms y un máximo de medio quantize. Las
        // notas tocadas en esa ventana, justo ANTES de la frontera, se graban en el tick 0 de la
        // toma. La puerta, el estado `Recording` y la parada del clip anterior siguen abriendo
        // en la frontera real; solo se adelanta la captura de notas.
        let mut pre_origin: Option<u64> = None;
        if audio.recording && audio.playing && !rec_live && rec_q > 0 {
            let spt = self.engine.samples_per_tick().max(1.0);
            let ms_ticks = ((0.030 * self.sample_rate as f64) / spt).ceil() as u64;
            let pre_ticks = (rec_q as u64 / 16).max(ms_ticks).min(rec_q as u64 / 2);
            let pre_now = self.engine.global_ticks() + pre_ticks;
            if rec_gate_peek(rec_q, pre_now) {
                pre_origin = Some((pre_now / rec_q as u64) * rec_q as u64);
            }
        }
        // La identidad del clip que se graba se fija al empezar: el cursor de grabación
        // (rec_track / rec_scene) sigue a la selección y cambia, por ejemplo, al lanzar otro
        // clip de la pista.
        let armed_now = audio.recording && self.rec_clip.is_none();
        if armed_now {
            self.rec_clip = Some((audio.rec_track as usize, audio.rec_scene as usize));
        }
        // Feedback del estado de grabación hacia la GUI y los LEDs.
        if let Some((rt_t, rt_s)) = self.rec_clip {
            if audio.recording {
                if !rec_live {
                    shared.rt.set_clip_state(rt_t, rt_s, ClipState::RecQueued);
                } else if !self.rec_on {
                    let st = if audio.rec_into_existing {
                        ClipState::Overdubbing
                    } else {
                        ClipState::Recording
                    };
                    shared.rt.set_clip_state(rt_t, rt_s, st);
                }
            } else {
                let displaced =
                    (rt_t, rt_s) != (audio.rec_track as usize, audio.rec_scene as usize);
                let st = if displaced || !self.rec_on {
                    ClipState::Empty
                } else {
                    ClipState::Playing
                };
                shared.rt.set_clip_state(rt_t, rt_s, st);
            }
        }

        // Final de grabación libre (overdub OFF): emitir marcador con duración real para ajustar loop_bars.
        // Sobre un clip con contenido el loop es fijo (overdub), con el ajuste global o sin él.
        let free_rec_now = audio.recording && !(audio.overdub || audio.rec_into_existing);
        let was_free_midi = self.rec_free_midi.is_some();
        if let Some((ft, fs)) = self.rec_free_midi {
            if !(free_rec_now && rec_live) {
                let now = self.rec_tick(audio, ft);
                self.rec_clip = Some((ft, fs));
                for slot in 0..self.rec_pending.len() {
                    if self.rec_pending[slot].is_some() {
                        self.flush_rec_note(shared, audio, slot);
                    }
                }
                let _ = shared.rec_rx.push(RecNote {
                    track: ft as u8,
                    scene: fs as u8,
                    note: 0,
                    vel: 0,
                    tick: now,
                    dur: 0,
                });
                self.rec_free_midi = None;
            }
        }
        if free_rec_now && rec_live {
            self.rec_free_midi = self.rec_clip;
        }

        if self.rec_on && !rec_live && !was_free_midi {
            let (t, sc) = self
                .rec_clip
                .unwrap_or((audio.rec_track as usize, audio.rec_scene as usize));
            let now = self.rec_tick(audio, t);
            for slot in 0..self.rec_pending.len() {
                if self.rec_pending[slot].is_some() {
                    self.flush_rec_note(shared, audio, slot);
                }
            }
            if !(audio.overdub || audio.rec_into_existing) {
                let _ = shared.rec_rx.push(RecNote {
                    track: t as u8,
                    scene: sc as u8,
                    note: 0,
                    vel: 0,
                    tick: now,
                    dur: 0,
                });
            }
        }
        let old_rec_on = self.rec_on;
        self.rec_on = rec_live;
        if !audio.recording {
            self.rec_clip = None;
            // Notas del pre-roll de una toma cancelada antes de abrir: se descartan.
            if !rec_live {
                for slot in self.rec_pending.iter_mut() {
                    *slot = None;
                }
            }
        }
        let rec_live_midi = rec_live || pre_origin.is_some();

        // Fijar origen de ticks al armar la grabación. La parada del clip anterior
        // solo ocurre cuando la puerta de captura se abre realmente.
        if armed_now {
            let now = gate_now;
            self.rec_origin_ticks = if rec_q > 0 {
                (now / rec_q as u64) * rec_q as u64
            } else {
                now
            };
        }
        let mut force_stop_track: Option<usize> = None;
        if rec_live && !old_rec_on && !audio.rec_into_existing {
            force_stop_track = Some(audio.rec_track as usize);
            let now = gate_now;
            self.rec_origin_ticks = if rec_q > 0 {
                (now / rec_q as u64) * rec_q as u64
            } else {
                now
            };
        }

        // Durante el pre-roll el origen es la frontera que viene, no la anterior.
        if let Some(o) = pre_origin {
            if !rec_live {
                self.rec_origin_ticks = o;
            }
        }

        // Borrados pedidos por la UI: matar el clip activo de esa pista de
        // inmediato, sin esperar la frontera de quantize. Array fijo, sin
        // alloc en RT; try_lock para no bloquear el callback.
        let mut kill = [0usize; MAX_TRACKS];
        let mut kill_n = 0usize;
        if let Ok(mut q) = KILL_TRACKS.try_lock() {
            for t in q.drain(..) {
                if kill_n < MAX_TRACKS && t < MAX_TRACKS {
                    kill[kill_n] = t;
                    kill_n += 1;
                }
            }
        }

        self.events.clear();
        // ── Arranger M3 scheduling + GM5 automatización read ──
        self.arrange.process_block(
            &audio_base,
            rt,
            self.engine.position_ticks(),
            frames as u32,
            self.engine.samples_per_tick(),
            &mut self.events,
        );
        self.arrange_rt_arc = rt_arc.clone();
        if !self.restore_events.is_empty() {
            // Primer bloque tras reiniciar el audio: recrea las voces de los clips que sonaban.
            self.events.extend(self.restore_events.drain(..));
        }
        for f in 0..frames {
            self.engine
                .process(audio, &shared.trig_rx, &mut self.events, 1);
            if f == 0 {
                for i in 0..kill_n {
                    self.engine.stop_track_immediate(kill[i], &mut self.events);
                    let kt = kill[i];
                    self.synth.all_off(kt as u8);
                    self.sustain_down[kt] = false;
                    self.sustained[kt] = [false; 128];
                    if self.has_instrument(kt) {
                        self.pev[kt].midi3(0, 0xB0, 123, 0);
                    }
                }
            }
            if let Some(t) = force_stop_track.take() {
                self.engine.stop_track_immediate(t, &mut self.events);
            }

            // Recorremos por índice copiando el evento (ClipEvent es Copy):
            // así no mantenemos prestado self.events mientras llamamos a
            // métodos de self (has_plugin / note). Sin alloc.
            let mut ei = 0;
            while ei < self.events.len() {
                let ev = self.events[ei];
                ei += 1;
                match ev {
                    ClipEvent::NoteOn {
                        track,
                        note,
                        vel,
                        channel,
                        offset,
                        gain,
                        pan,
                        pitch_cents,
                        timbre,
                        pressure,
                    } => {
                        let t = track as usize;
                        if t < n {
                            self.note(
                                t,
                                offset,
                                crate::midi::MidiMsg::On {
                                    note,
                                    vel,
                                    ch: channel,
                                    gain,
                                    pan,
                                    pitch_cents,
                                    timbre,
                                    pressure,
                                },
                            );
                        }
                    }
                    ClipEvent::NoteOff {
                        track,
                        note,
                        channel,
                        offset,
                        release_vel,
                    } => {
                        let t = track as usize;
                        if t < n {
                            self.note(
                                t,
                                offset,
                                crate::midi::MidiMsg::Off {
                                    note,
                                    vel: release_vel,
                                    ch: channel,
                                },
                            );
                        }
                    }
                    ClipEvent::StateChange { .. } => {}
                }
                if let ClipEvent::StateChange {
                    track,
                    scene,
                    new_state,
                } = ev
                {
                    let t = track as usize;
                    shared.rt.set_clip_state(t, scene as usize, new_state);
                    // M3 captura real-time launcher → arranger. Sin locks/alloc en callback.
                    if shared
                        .arranger_capture
                        .load(std::sync::atomic::Ordering::Relaxed)
                    {
                        let kind = match new_state {
                            ClipState::Playing => Some(crate::capture::CAPTURE_START),
                            // `Stopping` solo es la petición; el corte real llega con `Empty`.
                            ClipState::Empty => Some(crate::capture::CAPTURE_STOP),
                            _ => None,
                        };
                        if let Some(kind) = kind {
                            let _ = shared.capture_rx.push(crate::capture::CaptureEvent {
                                track,
                                scene,
                                at_tick: self.engine.timeline_ticks(),
                                kind,
                            });
                        }
                    }
                    match new_state {
                        ClipState::Playing => {
                            self.voices[t].audio = shared.samples.load(t, scene as usize);
                            self.voices[t].midi =
                                shared.notes.load(t, scene as usize).map(|data| {
                                    let a = self.engine.active(t);
                                    let (lt, ph, pass) =
                                        a.map(|a| (a.loop_ticks, a.playhead, a.pass)).unwrap_or((1920, 0, 0));
                                    let meta = audio.clip_meta(t, scene as usize);
                                    MidiVoice::new_with_pass(data, lt, ph, meta.seed, pass, meta.steps_len, meta.steps_mask)
                                });
                            let meta = audio.clip_meta(t, scene as usize);
                            self.loop_sig[t] = (
                                scene,
                                meta.loop_window_start(),
                                meta.effective_loop_ticks().min(u32::MAX as u64) as u32,
                                meta.loop_enabled,
                            );
                        }
                        ClipState::Empty => {
                            self.mod_rt.all_off(t);
                            if self.has_instrument(t) {
                                if let Some(mv) = &mut self.voices[t].midi {
                                    self.midi_out.clear();
                                    mv.all_off(&mut self.midi_out);
                                    for i in 0..self.midi_out.len {
                                        let m = self.midi_out.msgs[i];
                                        self.note(t, f as u32, m);
                                    }
                                }
                                if self.has_sampler(t) {
                                    self.pev[t].midi3(f as u32, 0xB0, 123, 0);
                                }
                            } else {
                                self.synth.all_off(t as u8);
                            }
                            self.voices[t].audio = None;
                            self.voices[t].midi = None;
                            self.loop_sig[t] = (u8::MAX, 0, 0, false);
                        }
                        _ => {}
                    }
                }
            }

            self.events.clear();

            // Audio del clip activo: tras un overdub de audio el loader publica la mezcla nueva;
            // se enchufa sin relanzar (mismo largo, la posición sale del playhead).
            if f == 0 {
                for t in 0..n {
                    if let Some(a) = self.engine.active(t) {
                        if self.voices[t].audio.is_some() {
                            if let Some(cur) = shared.samples.load(t, a.scene as usize) {
                                let same = self.voices[t]
                                    .audio
                                    .as_ref()
                                    .map(|v| std::sync::Arc::ptr_eq(v, &cur))
                                    .unwrap_or(false);
                                if !same {
                                    self.voices[t].audio = Some(cur);
                                }
                            }
                        }
                    }
                }
            }

            // Notas del clip activo (playhead del motor).
            for t in 0..n {
                if audio.tracks[t].source_mode == 1 {
                    continue;
                } // arranger ownership
                let Some(a) = self.engine.active(t) else {
                    continue;
                };
                let meta = audio.clip_meta(t, a.scene as usize);
                // ¿Cambió la ventana de loop (barra movida/redimensionada o loop
                // on/off)? Reinicio limpio: all-off de lo que suena y voz nueva
                // anclada al inicio de la ventana. Solo con el transporte en
                // marcha: parado, el motor aún no reposicionó el playhead.
                let sig = (
                    a.scene,
                    meta.loop_window_start(),
                    meta.effective_loop_ticks().min(u32::MAX as u64) as u32,
                    meta.loop_enabled,
                );
                if audio.playing && self.loop_sig[t] != sig {
                    self.loop_sig[t] = sig;
                    if let Some(mv) = &mut self.voices[t].midi {
                        self.midi_out.clear();
                        mv.all_off(&mut self.midi_out);
                    }
                    for i in 0..self.midi_out.len {
                        let m = self.midi_out.msgs[i];
                        self.note(t, f as u32, m);
                    }
                    if let Some(data) = shared.notes.load(t, a.scene as usize) {
                        self.voices[t].midi = Some(MidiVoice::new_with_pass(
                            data,
                            a.loop_ticks,
                            0,
                            meta.seed,
                            a.pass,
                            meta.steps_len,
                            meta.steps_mask,
                        ));
                    }
                }
                let Some(mv) = &mut self.voices[t].midi else {
                    continue;
                };
                if f == 0 {
                    // Las notas nuevas (overdub, piano roll) suenan en la siguiente pasada sin
                    // relanzar el clip: la voz cambia de `Arc` si el almacén se actualizó.
                    if let Some(cur) = shared.notes.load(t, a.scene as usize) {
                        mv.refresh_data(cur);
                    }
                }
                mv.set_loop_steps(meta.steps_len, meta.steps_mask);
                mv.set_loop_offset(meta.loop_window_start());
                self.midi_out.clear();
                mv.advance(a.playhead, a.loop_ticks, &mut self.midi_out);
                for i in 0..self.midi_out.len {
                    let m = self.midi_out.msgs[i];
                    self.note(t, f as u32, m);
                }
            }

            // Notas en vivo del teclado: suenan aunque el transporte esté parado.
            if n > 0 {
                for _ in 0..32 {
                    let Some(raw) = shared.live_rx.pop() else {
                        break;
                    };
                    let Some(cmd) = ControlCmd::decode(raw) else {
                        continue;
                    };
                    match cmd {
                        ControlCmd::LiveNoteOn { track, note, vel } => {
                            let t = track as usize;
                            if t >= n {
                                continue;
                            } // sin pista armada: silencio
                              // Si la nota estaba retenida por el pedal, se re-ataca limpia.
                            self.sustained[t][(note & 0x7F) as usize] = false;
                            self.note(
                                t,
                                f as u32,
                                MidiMsg::On {
                                    note,
                                    vel,
                                    ch: 0,
                                    gain: 1.0,
                                    pan: 0.0,
                                    pitch_cents: 0.0,
                                    timbre: 0.0,
                                    pressure: 0.0,
                                },
                            );
                            if rec_live_midi && t == audio.rec_track as usize {
                                // Un re-ataque cierra la nota anterior aunque el pedal
                                // estuviera abajo: si no, se perdería en el anillo.
                                self.flush_rec_note_by_pitch(shared, audio, note);
                                let tick = self.rec_tick(audio, t);
                                if let Some(slot) =
                                    self.rec_pending.iter_mut().find(|s| s.is_none())
                                {
                                    *slot = Some(RecPendingNote {
                                        note,
                                        vel,
                                        tick,
                                        sustain_held: false,
                                    });
                                }
                            }
                        }
                        ControlCmd::LiveNoteOff { track, note } => {
                            let t = track as usize;
                            if t >= n {
                                continue;
                            } // sin pista armada: silencio
                              // Sinte interno sin instrumento: el note-off queda retenido
                              // por pedal. Instrumentos (plugin externo o sampler nativo)
                              // reciben el off y gestionan sustain por CC64.
                            if self.sustain_down[t] && !self.has_instrument(t) {
                                self.sustained[t][(note & 0x7F) as usize] = true;
                            } else {
                                self.note(
                                    t,
                                    f as u32,
                                    MidiMsg::Off {
                                        note,
                                        vel: 64,
                                        ch: 0,
                                    },
                                );
                            }
                            if rec_live_midi && t == audio.rec_track as usize {
                                if self.sustain_down[t] {
                                    // El off real (y la duración grabada) ocurre al soltar el pedal.
                                    if let Some(p) = self
                                        .rec_pending
                                        .iter_mut()
                                        .find(|s| matches!(s, Some(p) if p.note == note))
                                    {
                                        if let Some(p) = p.as_mut() {
                                            p.sustain_held = true;
                                        }
                                    }
                                } else {
                                    self.flush_rec_note_by_pitch(shared, audio, note);
                                }
                            }
                        }
                        ControlCmd::LiveSustain { track, value } => {
                            let t = track as usize;
                            if t >= n {
                                continue;
                            }
                            let down = value >= 64;
                            let was_down = self.sustain_down[t];
                            // El estado del pedal se sigue también con plugin: la
                            // grabación necesita saber cuándo cerrar las notas, aunque
                            // el sostenido audible lo aplique el propio plugin.
                            self.sustain_down[t] = down;
                            if self.has_plugin(t) {
                                #[cfg(feature = "clap")]
                                self.pev[t].midi3(f as u32, 0xB0, 64, value);
                            } else if self.has_sampler(t) {
                                self.pev[t].midi3(f as u32, 0xB0, 64, value);
                            } else if was_down && !down {
                                // Pedal suelto: liberar todas las notas retenidas (sinte interno).
                                for nn in 0..128usize {
                                    if self.sustained[t][nn] {
                                        self.sustained[t][nn] = false;
                                        self.note(
                                            t,
                                            f as u32,
                                            MidiMsg::Off {
                                                note: nn as u8,
                                                vel: 64,
                                                ch: 0,
                                            },
                                        );
                                    }
                                }
                            }
                            if was_down && !down && rec_live_midi && t == audio.rec_track as usize {
                                // Aquí se materializa la "expresión" del pedal: las
                                // notas grabadas duran hasta el note-off real del pedal.
                                self.flush_sustained_rec_notes(shared, audio);
                            }
                        }
                        ControlCmd::LivePitchBend { track, value } => {
                            let t = track as usize;
                            if t >= n {
                                continue;
                            }
                            if self.has_plugin(t) {
                                #[cfg(feature = "clap")]
                                self.pev[t].midi3(
                                    f as u32,
                                    0xE0,
                                    (value & 0x7F) as u8,
                                    ((value >> 7) & 0x7F) as u8,
                                );
                            } else if !self.has_sampler(t) {
                                self.synth.pitch_bend(t as u8, value);
                            }
                        }
                        ControlCmd::LiveModWheel { track, value } => {
                            let t = track as usize;
                            if t >= n {
                                continue;
                            }
                            if self.has_plugin(t) {
                                #[cfg(feature = "clap")]
                                self.pev[t].midi3(f as u32, 0xB0, 1, value);
                            } else if !self.has_sampler(t) {
                                self.synth.mod_wheel(t as u8, value);
                            }
                        }
                        ControlCmd::LivePadOn { pad, vel } => {
                            if (pad as usize) < NUM_PADS && self.caja_trig_count < 64 {
                                self.caja_trigs[self.caja_trig_count] =
                                    (f as u32, pad, vel as f32 / 127.0);
                                self.caja_trig_count += 1;
                            }
                        }
                        ControlCmd::LivePadOff { .. } => {} // Caja usa muestras one-shot
                        ControlCmd::SetPluginParam {
                            track,
                            param_idx,
                            value,
                        } => {
                            #[cfg(feature = "lv2")]
                            {
                                let t = (track as usize).min(n.saturating_sub(1));
                                if let Some(slot) = self.lv2_plugins[t].as_mut() {
                                    slot.set_param_by_index(param_idx as usize, value);
                                }
                            }

                            #[cfg(feature = "clap")]
                            {
                                let t = (track as usize).min(n.saturating_sub(1));
                                if self.has_plugin(t) {
                                    if let Some((id, plain)) = crate::clap_params::param_plain(
                                        t,
                                        param_idx as usize,
                                        value,
                                    ) {
                                        // La cola guarda (id, plain). El Pckn neutro y el
                                        // ParamValueEvent se construyen al traducir, en
                                        // plugin_events::flush_clap.
                                        self.pev[t].param(f as u32, id, plain);
                                    }
                                }
                            }

                            #[cfg(not(feature = "clap"))]
                            let _ = (track, param_idx, value);
                        }
                        _ => {}
                    }
                }
            }

            self.synth.advance();
            let spt = self.engine.samples_per_tick();
            for t in 0..n {
                let mut l = 0.0f32;
                let mut r = 0.0f32;
                // Sin instrumento la pista no genera voz (sinte interno retirado).
                // Arranger mode: clips de arranger toman ownership; launcher se silencia.
                if audio.tracks[t].source_mode == 1 {
                    if let Some(info) = self.arrange_rt_arc.as_ref().and_then(|rt| {
                        crate::arrange_engine::ArrangeEngine::active_audio(
                            rt,
                            t,
                            self.engine.position_ticks(),
                            spt,
                            self.sample_rate as f64,
                        )
                    }) {
                        if let Some(sd) = shared.arrange_samples.load(info.source_id) {
                            let ch = sd.channels.max(1) as usize;
                            let df = sd.data.len() / ch;
                            if df > 0 {
                                let loop_len = info.loop_frames.max(1.0).min(df as f64).max(1.0);
                                let p = info.start_frame as f64 + info.phase_frames;
                                let gain = info.gain * info.fade;
                                // WSOLA solo cuando hay estiramiento real (rate != 1), igual que el
                                // launcher. A velocidad original se lee directo con interpolación
                                // lineal: es bit-exacto y no pasa por granos/ventanas.
                                if info.preserve_pitch
                                    && !info.reverse
                                    && (info.playback_rate as f64 - 1.0).abs() > 0.01
                                {
                                    let ratio = (info.sample_rate as f64 / self.sample_rate.max(1) as f64)
                                        * (info.playback_rate as f64).clamp(0.25, 4.0);
                                    let (sl, sr) = self.wsola[t].next(&sd.data, ch, df, p, ratio);
                                    l += sl * gain;
                                    r += sr * gain;
                                } else {
                                    let i0 = (p as usize).min(df - 1);
                                    let i1 = if info.reverse {
                                        i0.saturating_sub(1)
                                    } else {
                                        (i0 + 1) % df
                                    };
                                    let fr = (p - i0 as f64) as f32;
                                    if ch == 1 {
                                        let a = sd.data[i0];
                                        let b = sd.data[i1];
                                        let smp = a + (b - a) * fr;
                                        l += smp * gain;
                                        r += smp * gain;
                                    } else {
                                        let a = sd.data[i0 * ch];
                                        let b = sd.data[i1 * ch];
                                        let c = sd.data[i0 * ch + 1];
                                        let d = sd.data[i1 * ch + 1];
                                        l += (a + (b - a) * fr) * gain;
                                        r += (c + (d - c) * fr) * gain;
                                    }
                                }
                            }
                        }
                    }
                } else if let Some(sd) = &self.voices[t].audio {
                    if let (Some(a), Some(pos)) =
                        (self.engine.active(t), self.engine.phase_frames(t))
                    {
                        let ch = sd.channels.max(1) as usize;
                        let df = sd.data.len() / ch;
                        if df > 0 {
                            let loop_ticks = (a.loop_ticks.max(1)) as f64;
                            let loop_frames = (loop_ticks * spt).max(1.0);
                            let local_tick =
                                ((pos % loop_frames) / spt.max(1.0)).clamp(0.0, loop_ticks);
                            let rate = (a.playback_rate as f64).clamp(0.25, 4.0);
                            let src_tick = if a.warp_count > 0 {
                                let ms = &a.warp_markers[..a.warp_count as usize];
                                let x = local_tick;
                                let (x0, y0) = (ms[0].local_tick as f64, ms[0].source_tick as f64);
                                let (xn, yn) = (
                                    ms[ms.len() - 1].local_tick as f64,
                                    ms[ms.len() - 1].source_tick as f64,
                                );
                                if x <= x0 {
                                    y0 + (x - x0) * rate
                                } else if x >= xn {
                                    yn + (x - xn) * rate
                                } else {
                                    let mut y = x * rate;
                                    let mut i = 0usize;
                                    while i + 1 < ms.len() {
                                        let (lx, ly) =
                                            (ms[i].local_tick as f64, ms[i].source_tick as f64);
                                        let (rx, ry) = (
                                            ms[i + 1].local_tick as f64,
                                            ms[i + 1].source_tick as f64,
                                        );
                                        if x >= lx && x <= rx && (rx - lx).abs() > 0.0001 {
                                            let t = (x - lx) / (rx - lx);
                                            y = ly + (ry - ly) * t;
                                            break;
                                        }
                                        i += 1;
                                    }
                                    y
                                }
                            } else {
                                local_tick * rate
                            };
                            // Loop parcial: empieza en loop_start_sec y envuelve al llegar al final
                            // del archivo. Asi el clip puede loopear menos de lo que dura el WAV.
                            let start_f = ((a.loop_start_sec as f64 * sd.sample_rate as f64)
                                as usize)
                                .min(df.saturating_sub(1));
                            let src_frames = src_tick
                                * spt
                                * (sd.sample_rate as f64 / self.sample_rate.max(1) as f64);
                            let eff = (loop_frames * rate).min((df - start_f) as f64).max(1.0);
                            let p = start_f as f64 + (src_frames % eff);
                            if a.preserve_pitch && (rate - 1.0).abs() > 0.01 {
                                let data = &self.voices[t].audio.as_ref().unwrap().data;
                                let ratio = rate * (sd.sample_rate as f64 / self.sample_rate.max(1) as f64);
                                let (sl, sr) = self.wsola[t].next(data, ch, df, p, ratio);
                                l += sl;
                                r += sr;
                            } else {
                                let i0 = (p as usize).min(df - 1);
                                let i1 = (i0 + 1) % df;
                                let fr = (p - i0 as f64) as f32;
                                if ch == 1 {
                                    let s = sd.data[i0] + (sd.data[i1] - sd.data[i0]) * fr;
                                    l += s;
                                    r += s;
                                } else {
                                    l += sd.data[i0 * ch]
                                        + (sd.data[i1 * ch] - sd.data[i0 * ch]) * fr;
                                    r += sd.data[i0 * ch + 1]
                                        + (sd.data[i1 * ch + 1] - sd.data[i0 * ch + 1]) * fr;
                                }
                            }
                        }
                    }
                }
                // Loop-steps gate (launcher audio): rampa 3ms, no reinicia lectura.
                if audio.tracks[t].source_mode != 1 {
                    let target = if let Some(a) = self.engine.active(t) {
                        let meta = audio.clip_meta(t, a.scene as usize);
                        if meta.loop_step_plays(a.pass) { 1.0f32 } else { 0.0f32 }
                    } else {
                        1.0f32
                    };
                    let g = self.loop_gate_gain[t];
                    let step = self.loop_gate_step;
                    let ng = if g < target { (g + step).min(target) } else if g > target { (g - step).max(target) } else { g };
                    self.loop_gate_gain[t] = ng;
                    l *= ng;
                    r *= ng;
                }

                // Delay nativo Echo se aplica por bloque (post-pass) para preservar calidad.
                let trk = &audio.tracks[t];
                if trk.reverb_on && trk.reverb_mix > 0.0001 {
                    // Reverb simple: 4 combs por pista (estéreo cruzado), RT-safe/preallocado
                    const COMB_L: [usize; 4] = [1557, 1617, 1491, 1422];
                    const COMB_R: [usize; 4] = [1277, 1356, 1188, 1116];
                    let mix = trk.reverb_mix.clamp(0.0, 1.0);
                    let size = trk.reverb_size.clamp(0.0, 0.98);
                    let damp = trk.reverb_damp.clamp(0.0, 0.99);
                    let mut acc_l = 0.0f32;
                    let mut acc_r = 0.0f32;
                    let inp = (l + r) * 0.25;
                    for i in 0..4 {
                        let base = ((t * 4 + i) * 4096) as usize;
                        let len = if i % 2 == 0 { COMB_L[i] } else { COMB_R[i] }.min(4095).max(1);
                        let p = self.rv_pos[t * 4 + i] % len;
                        let idx = base + p;
                        let v = self.rv_buf[idx];
                        // one-pole damping
                        let nv = inp + v * size * (1.0 - damp * 0.3);
                        self.rv_buf[idx] = nv;
                        self.rv_pos[t * 4 + i] = (p + 1) % len;
                        if i % 2 == 0 { acc_l += v; } else { acc_r += v; }
                    }
                    let wet_l = acc_l * 0.5;
                    let wet_r = acc_r * 0.5;
                    l = l * (1.0 - mix) + wet_l * mix;
                    r = r * (1.0 - mix) + wet_r * mix;
                }

                let buf = &mut self.bufs[t];
                buf[0][f] += l;
                buf[1][f] += r;
            }
        }

        // ── Delay nativo Echo (por pista, bloque completo) ──
        for t in 0..n {
            let ed = &audio.tracks[t].echo_delay;
            if !ed.on {
                continue;
            }
            let p = &self.echo_params[t];
            p.set(crate::echo_delay::params::P_INPUT_GAIN, ed.input_gain_db);
            p.set(crate::echo_delay::params::P_CLIP_D, if ed.clip { 1.0 } else { 0.0 });
            p.set(crate::echo_delay::params::P_CHANNEL_MODE, ed.channel_mode as f32);
            p.set(crate::echo_delay::params::P_SYNC, if ed.sync { 1.0 } else { 0.0 });
            p.set(crate::echo_delay::params::P_SYNC_MODE, ed.sync_mode as f32);
            p.set(crate::echo_delay::params::P_DELAY_L, ed.delay_l_ms);
            p.set(crate::echo_delay::params::P_DELAY_R, ed.delay_r_ms);
            p.set(crate::echo_delay::params::P_OFFSET_L, ed.offset_l_pct);
            p.set(crate::echo_delay::params::P_OFFSET_R, ed.offset_r_pct);
            p.set(crate::echo_delay::params::P_STEREO_LINK, if ed.stereo_link { 1.0 } else { 0.0 });
            p.set(crate::echo_delay::params::P_FEEDBACK, ed.feedback_pct);
            p.set(crate::echo_delay::params::P_FEEDBACK_INVERT, if ed.feedback_invert { 1.0 } else { 0.0 });
            p.set(crate::echo_delay::params::P_HP_FREQ, ed.hp_freq);
            p.set(crate::echo_delay::params::P_HP_RES, ed.hp_res);
            p.set(crate::echo_delay::params::P_LP_FREQ, ed.lp_freq);
            p.set(crate::echo_delay::params::P_LP_RES, ed.lp_res);
            p.set(crate::echo_delay::params::P_LFO_WAVE, ed.lfo_wave as f32);
            p.set(crate::echo_delay::params::P_LFO_SYNC, if ed.lfo_sync { 1.0 } else { 0.0 });
            p.set(crate::echo_delay::params::P_LFO_FREQ, ed.lfo_freq_hz);
            p.set(crate::echo_delay::params::P_LFO_PHASE, ed.lfo_phase_deg);
            p.set(crate::echo_delay::params::P_MOD_DELAY, ed.mod_delay);
            p.set(crate::echo_delay::params::P_MOD_DELAY_X4, if ed.mod_delay_x4 { 1.0 } else { 0.0 });
            p.set(crate::echo_delay::params::P_MOD_FILTER, ed.mod_filter);
            p.set(crate::echo_delay::params::P_ENV_MIX, ed.env_mix);
            p.set(crate::echo_delay::params::P_NOISE, ed.noise);
            p.set(crate::echo_delay::params::P_NOISE_MORPH, ed.noise_morph);
            p.set(crate::echo_delay::params::P_WOBBLE, ed.wobble);
            p.set(crate::echo_delay::params::P_WOBBLE_MORPH, ed.wobble_morph);
            p.set(crate::echo_delay::params::P_GATE_ON, if ed.gate_on { 1.0 } else { 0.0 });
            p.set(crate::echo_delay::params::P_GATE_THRESH, ed.gate_thresh_db);
            p.set(crate::echo_delay::params::P_GATE_RELEASE, ed.gate_release_s);
            p.set(crate::echo_delay::params::P_DUCK_ON, if ed.duck_on { 1.0 } else { 0.0 });
            p.set(crate::echo_delay::params::P_DUCK_THRESH, ed.duck_thresh_db);
            p.set(crate::echo_delay::params::P_DUCK_RELEASE, ed.duck_release_s);
            p.set(crate::echo_delay::params::P_REVERB_AMOUNT, ed.reverb_amount);
            p.set(crate::echo_delay::params::P_REVERB_DECAY, ed.reverb_decay);
            p.set(crate::echo_delay::params::P_REVERB_LOCATION, ed.reverb_location as f32);
            p.set(crate::echo_delay::params::P_STEREO_WIDTH, ed.stereo_width);
            p.set(crate::echo_delay::params::P_DRY_WET, ed.dry_wet);
            p.set(crate::echo_delay::params::P_OUTPUT_GAIN, ed.output_gain_db);
            let [lbuf, rbuf] = &mut self.bufs[t];
            self.echo_procs[t].process(p, &mut lbuf[..frames], &mut rbuf[..frames], audio.tempo as f32);
        }

        // ── Note FX CLAP: transforman las notas de la pista ANTES del instrumento ──
        // Entran las notas/MIDI crudo de pev[t]; los Param se conservan intactos. La
        // salida del plugin reemplaza las notas en pev[t] (ordenada por frame), así
        // que el instrumento (CLAP o VST3) ya recibe las notas transformadas en el
        // mismo bloque: latencia añadida = 0. Buffers fijos, sin alloc ni locks.
        #[cfg(feature = "clap")]
        for t in 0..n {
            if self.note_fx[t].is_empty() || !self.has_instrument(t) {
                continue;
            }
            for ci in 0..self.note_fx[t].len() {
                let Some(proc) = self.note_fx[t].get_mut(ci) else {
                    continue;
                };
                let Ok(started) = proc.ensure_processing_started() else {
                    continue;
                };
                self.nfx_src.clear();
                self.nfx_keep.clear();
                for e in self.pev[t].as_slice() {
                    if e.kind == crate::plugin_events::EvKind::Param {
                        self.nfx_keep.push_ev(*e);
                    } else {
                        self.nfx_src.push_ev(*e);
                    }
                }
                crate::plugin_events::flush_clap(&self.nfx_src, &mut self.nfx_in);
                self.nfx_out.clear();
                let ok = {
                    // Un plugin de notas no tiene audio, pero process() deduce el número
                    // de frames de los buffers: se le da el mismo puerto de salida de
                    // trabajo que a los instrumentos y se descarta.
                    let [pl, pr] = &mut *self.pbuf;
                    pl[..frames].fill(0.0);
                    pr[..frames].fill(0.0);
                    let mut audio_out = self.out_ports.with_output_buffers([AudioPortBuffer {
                        latency: 0,
                        channels: AudioPortBufferType::f32_output_only(
                            [&mut pl[..frames], &mut pr[..frames]].into_iter(),
                        ),
                    }]);
                    let input_events = self.nfx_in.as_input();
                    let mut output_events = self.nfx_out.as_output();
                    started
                        .process(
                            &InputAudioBuffers::empty(),
                            &mut audio_out,
                            &input_events,
                            &mut output_events,
                            Some(self.steady),
                            None,
                        )
                        .is_ok()
                };
                if !ok {
                    continue;
                } // si el plugin falla, las notas pasan sin transformar
                self.pev[t].clear();
                for e in self.nfx_keep.as_slice() {
                    self.pev[t].push_ev(*e);
                }
                crate::plugin_events::read_clap(&self.nfx_out, &mut self.pev[t]);
                self.pev[t].sort_by_frame();
            } // cadena Note FX
        }

        // ── Note FX LV2 ──
        #[cfg(feature = "lv2")]
        for t in 0..n {
            if self.lv2_note_fx[t].is_empty() || !self.has_instrument(t) {
                continue;
            }
            for (_, slot) in &mut self.lv2_note_fx[t] {
                slot.process_midi(&mut self.pev[t], frames);
            }
        }

        // ── Sampler nativo (Rhodes): voces + FX, consumiendo pev[t] tras Note FX ──
        for t in 0..n {
            let map = if self.sampler_active_rt[t] {
                shared.sampler.map_arc(t)
            } else {
                None
            };
            let evs = self.pev[t].as_slice();
            let st = &mut self.sampler_tracks[t];
            let [l_buf, r_buf] = &mut self.bufs[t];
            st.process_block(
                map.as_deref(),
                evs,
                &audio.tracks[t].sampler,
                audio.tempo as f32,
                frames,
                &mut l_buf[..frames],
                &mut r_buf[..frames],
            );
        }
        crate::native_sampler::publish_active_masks(&shared.sampler, &*self.sampler_tracks);

        // ── Instrumentos LV2: su salida se suma a la pista ──
        #[cfg(feature = "lv2")]
        for t in 0..n {
            let Some(slot) = self.lv2_plugins[t].as_mut() else {
                continue;
            };
            if slot.process(Some(&self.pev[t]), None, frames, &mut self.pbuf) {
                for f in 0..frames {
                    self.bufs[t][0][f] += self.pbuf[0][f];
                    self.bufs[t][1][f] += self.pbuf[1][f];
                }
            }
        }

        // ── Plugins VST3: un process_bus_audio() por pista y bloque ──
        // Efectos: la señal de la pista entra por los buses de audio del plugin
        // y la salida sustituye al dry (no se suma dos veces). Instrumentos:
        // generan desde MIDI y su salida se suma a la pista.
        #[cfg(feature = "vst3")]
        for t in 0..n {
            let Some(slot) = self.vst3_plugins[t].as_mut() else {
                continue;
            };
            let is_fx = !slot.is_instrument;
            let (in_l, in_r): (&[f32], &[f32]) = if is_fx {
                (&self.bufs[t][0][..frames], &self.bufs[t][1][..frames])
            } else {
                (&[], &[])
            };
            if !vst3_slot::process(slot, self.pev[t].as_slice(), frames, in_l, in_r) {
                continue;
            }

            if !slot.buffers.outputs.is_empty() {
                let out_bus = &slot.buffers.outputs[0];
                let buf = &mut self.bufs[t];
                if is_fx {
                    for f in 0..frames {
                        buf[0][f] = 0.0;
                        buf[1][f] = 0.0;
                    }
                }
                let ch_count = out_bus.channels.len().min(2);
                for f in 0..frames {
                    if ch_count >= 1 {
                        buf[0][f] += out_bus.channels[0][f];
                    }
                    if ch_count >= 2 {
                        buf[1][f] += out_bus.channels[1][f];
                    } else {
                        buf[1][f] += out_bus.channels[0][f];
                    }
                }
            }
        }

        // ── Plugins CLAP: un process() por pista y bloque ──
        #[cfg(feature = "clap")]
        for t in 0..n {
            if self.plugins[t].is_none() {
                continue;
            }
            let Some(proc) = self.plugins[t].as_mut() else {
                continue;
            };
            let Ok(started) = proc.ensure_processing_started() else {
                continue;
            };
            {
                let [pl, pr] = &mut *self.pbuf;
                pl[..frames].fill(0.0);
                pr[..frames].fill(0.0);
                let mut audio_out = self.out_ports.with_output_buffers([AudioPortBuffer {
                    latency: 0,
                    channels: AudioPortBufferType::f32_output_only(
                        [&mut pl[..frames], &mut pr[..frames]].into_iter(),
                    ),
                }]);
                // Traduccion cola neutral -> CLAP. Sin alloc: EventBuffer ya
                // tiene MAX_EVENTS reservado. Unico punto que conoce el formato.
                crate::plugin_events::flush_clap(&self.pev[t], &mut self.ev[t]);
                let input_events = self.ev[t].as_input();
                let mut output_events = OutputEvents::void();
                let _ = started.process(
                    &InputAudioBuffers::empty(),
                    &mut audio_out,
                    &input_events,
                    &mut output_events,
                    Some(self.steady),
                    None,
                );
            }
            let buf = &mut self.bufs[t];
            for f in 0..frames {
                buf[0][f] += self.pbuf[0][f];
                buf[1][f] += self.pbuf[1][f];
            }
        }
        // ── FX de audio por pista (insert después del instrumento y de los clips de
        // audio): la mezcla de la pista entra al plugin y su salida la sustituye.
        // Sirve igual para pistas MIDI (salida del instrumento) y de audio.
        for t in 0..n {
            self.process_inserts(t, frames);
            shared.track_fx_sidechain_error[t]
                .store(self.sc_error[t], std::sync::atomic::Ordering::Relaxed);
        }
        // M7 routing: pistas con salida a `TrackKind::Group` suman en el bus de grupo; no duplican a master.
        self.route_tracks(&audio, n, frames);
        #[cfg(feature = "clap")]
        {
            self.steady = self.steady.wrapping_add(frames as u64);
        }

        // ── Motor de drums de Caja: render por segmentos entre golpes ──
        {
            // Llamar al scheduler para obtener triggers automáticos del patrón
            // Posición musical del launcher (fuente de verdad para toda la sesión).
            // Convierte ticks a beats: 1920 ticks = 4 beats = 1 compás 4/4.
            // OJO: el motor de clips ya avanzó `frames` ticks dentro de este bloque
            // (bucle por frame de arriba). Groove espera la posición del INICIO del
            // bloque; antes recibía la del final y sonaba adelantado un buffer
            // respecto a los clips.
            let spt = self.engine.samples_per_tick().max(1.0);
            let inicio_ticks = self.engine.position_ticks() - frames as f64 / spt;
            let song_beats = inicio_ticks * 4.0 / TICKS_PER_BAR as f64;
            // Publicar el ciclo de Groove al motor de clips: así el
            // scene barrier y effective_quantize_ticks alinean los
            // lanzamientos al downbeat real de la batería.
            let gt_now = self.engine.global_ticks();
            if gt_now < self.last_global_ticks {
                self.caja_scheduler.reset();
            }
            self.last_global_ticks = gt_now;
            let glt = self.caja_scheduler.groove_loop_ticks();
            self.engine.set_groove_loop_ticks(glt);

            // GM4: ranura Groove activa selecciona su `Schedule` sin Mutex/Arc::new.
            let groove_slot = self.engine.active_groove_slot(audio);
            // Groove clip: el calendario por ranura se reproduce contra la
            // fase local del propio clip, no contra el reloj global. Así los
            // bloques de patrón (`PatternBlock`) caen donde se grabaron y el
            // cambio Pattern 1 -> Pattern 2 suena dentro del loop del clip,
            // se lance a principio o a mitad de canción.
            let sched_beats = match groove_slot.and_then(|(t, _)| self.engine.active_playhead(t)) {
                Some((pos_ticks, loop_ticks)) => {
                    let start = pos_ticks - frames as f64 / spt;
                    let start = if loop_ticks > 0 {
                        start.rem_euclid(loop_ticks as f64)
                    } else {
                        start.max(0.0)
                    };
                    start * 4.0 / TICKS_PER_BAR as f64
                }
                None => song_beats,
            };
            let sched_trigs = self.caja_scheduler.process_with_slot(
                frames,
                audio.playing,
                audio.tempo as f64,
                sched_beats,
                groove_slot,
            );

            // Loop-steps gate para Groove: si la pasada está en silencio, no disparar golpes nuevos.
            let groove_gate_open = groove_slot
                .map(|(t, s)| {
                    let meta = audio.clip_meta(t, s);
                    let pass = self.engine.pass(t).unwrap_or(0);
                    meta.loop_step_plays(pass)
                })
                .unwrap_or(true);

            // Fusionar triggers manuales (pads físicos) + automáticos (scheduler)
            for i in 0..64 {
                let (at, pad, vel) = sched_trigs[i];
                if groove_gate_open && vel > 0.0 && self.caja_trig_count < 64 {
                    self.caja_trigs[self.caja_trig_count] = (at, pad, vel);
                    self.caja_trig_count += 1;
                }
            }

            // Posición musical en beats: la necesita el re-dado automático
            // (rate = cada N compases) dentro de CajaEngine::trigger.
            let song_beats = self.engine.global_ticks() as f64 * 4.0 / TICKS_PER_BAR as f64;

            // Desestructurar el buffer para tener dos préstamos mutables
            // independientes (L y R) sin conflicto con el borrow checker.
            let [cb_l, cb_r] = &mut *self.caja_buf;
            cb_l[..frames].fill(0.0);
            cb_r[..frames].fill(0.0);
            let trigs = &mut self.caja_trigs[..self.caja_trig_count];
            trigs.sort_unstable_by_key(|t| t.0);
            let mut pos = 0usize;
            for &(at, pad, vel) in trigs.iter() {
                let at = (at as usize).min(frames);
                if at > pos {
                    self.caja_engine
                        .render(&mut cb_l[pos..at], &mut cb_r[pos..at]);
                    pos = at;
                }
                let kit = &self.caja_kit;
                let store = &self.caja_store;
                // CajaEngine aplica la mezcla publicada mediante set_mixer().
                self.caja_engine
                    .trigger(pad as usize, vel, kit, store, song_beats);
            }
            if pos < frames {
                self.caja_engine
                    .render(&mut cb_l[pos..frames], &mut cb_r[pos..frames]);
            }
            self.caja_trig_count = 0;

            // ── FX globales del bus Groove (PITCH / MOD / PERFORM) ──
            let fx_pitch = mod_mix.groove_fx_pitch.clamp(0.0, 1.0);
            let fx_filter = mod_mix.groove_fx_filter.clamp(0.0, 1.0);
            let fx_perform = mod_mix.groove_fx_perform.clamp(0.0, 1.0);
            let sr = self.sample_rate.max(1) as f32;

            // PITCH: 0.5 = neutro. <0.5 = tape stop hacia 0; >0.5 = varispeed up.
            let pitch_target = if (fx_pitch - 0.5).abs() < 0.01 {
                1.0
            } else if fx_pitch < 0.5 {
                (fx_pitch / 0.5).clamp(0.0, 1.0)
            } else {
                1.0 + (fx_pitch - 0.5) * 2.0 // hasta 2x
            };
            // Tape stop feel: slew env toward target; when going down hard, ramp to stop.
            let tape_slew = if pitch_target < self.groove_fx_tape_env {
                0.0025
            } else {
                0.02
            };
            // Apply varispeed/tape by resampling in-place via scratch copy.
            if (pitch_target - 1.0).abs() > 0.001 || (self.groove_fx_tape_env - 1.0).abs() > 0.001 {
                // copy to temp fixed stack arrays? MAX_BLOCK is 4096; two [f32;4096] on stack is ok.
                let mut tmp_l = [0.0f32; MAX_BLOCK];
                let mut tmp_r = [0.0f32; MAX_BLOCK];
                tmp_l[..frames].copy_from_slice(&cb_l[..frames]);
                tmp_r[..frames].copy_from_slice(&cb_r[..frames]);
                let mut posf = 0.0f32;
                for i in 0..frames {
                    self.groove_fx_tape_env += (pitch_target - self.groove_fx_tape_env) * tape_slew;
                    let rate = self.groove_fx_tape_env.clamp(0.0, 2.0);
                    let idx = posf as usize;
                    let frac = posf - idx as f32;
                    let s0 = idx.min(frames.saturating_sub(1));
                    let s1 = (idx + 1).min(frames.saturating_sub(1));
                    cb_l[i] = tmp_l[s0] + (tmp_l[s1] - tmp_l[s0]) * frac;
                    cb_r[i] = tmp_r[s0] + (tmp_r[s1] - tmp_r[s0]) * frac;
                    posf += rate;
                    if posf >= frames as f32 {
                        // reached end: fill rest with tail/fade
                        for j in i + 1..frames {
                            cb_l[j] = 0.0;
                            cb_r[j] = 0.0;
                        }
                        break;
                    }
                }
            } else {
                self.groove_fx_tape_env = 1.0;
            }

            // MOD: resonant filter sweep LPF<->HPF. 0.5 neutral bypass.
            if (fx_filter - 0.5).abs() > 0.01 {
                let q = 1.2;
                if fx_filter < 0.5 {
                    // LPF: 0.0 very closed, 0.5 open
                    let t = fx_filter / 0.5;
                    let hz = 80.0 * (18000.0f32 / 80.0f32).powf(t.clamp(0.0, 1.0));
                    self.groove_fx_filter_l.set_lpf(sr, hz, q);
                    self.groove_fx_filter_r.set_lpf(sr, hz, q);
                } else {
                    // HPF: 0.5 off-ish, 1.0 aggressive
                    let t = (fx_filter - 0.5) / 0.5;
                    let hz = 20.0 * (8000.0f32 / 20.0f32).powf(t.clamp(0.0, 1.0));
                    self.groove_fx_filter_l.set_hpf(sr, hz, q);
                    self.groove_fx_filter_r.set_hpf(sr, hz, q);
                }
                for i in 0..frames {
                    cb_l[i] = self.groove_fx_filter_l.process(cb_l[i]);
                    cb_r[i] = self.groove_fx_filter_r.process(cb_r[i]);
                }
            } else {
                self.groove_fx_filter_l.reset();
                self.groove_fx_filter_r.reset();
            }

            // PERFORM: delay/stutter send synced to tempo. 0=no send.
            if fx_perform > 0.001 {
                let bpm = audio.tempo.max(1.0) as f32;
                // choose division by amount: low=1/8, mid=1/16, high=1/32
                let div = if fx_perform < 0.34 {
                    0.5
                } else if fx_perform < 0.67 {
                    0.25
                } else {
                    0.125
                }; // beats
                let delay_samples = ((60.0 / bpm) * div * sr) as usize;
                let delay_samples = delay_samples.clamp(1, 131071);
                let send = fx_perform.clamp(0.0, 1.0) * 0.65;
                let fb = (0.2 + fx_perform * 0.45).clamp(0.0, 0.72);
                let mask = 131071usize;
                for i in 0..frames {
                    let rpos = (self.groove_fx_delay_w + 131072 - delay_samples) & mask;
                    let dl = self.groove_fx_delay_l[rpos];
                    let dr = self.groove_fx_delay_r[rpos];
                    let inl = (cb_l[i] + dl * fb).clamp(-2.0, 2.0);
                    let inr = (cb_r[i] + dr * fb).clamp(-2.0, 2.0);
                    self.groove_fx_delay_l[self.groove_fx_delay_w] = inl;
                    self.groove_fx_delay_r[self.groove_fx_delay_w] = inr;
                    self.groove_fx_delay_w = (self.groove_fx_delay_w + 1) & mask;
                    cb_l[i] += dl * send;
                    cb_r[i] += dr * send;
                }
            } else {
                // decay feedback tails
                let mut any = false;
                for s in self.groove_fx_delay_l.iter_mut() {
                    *s *= 0.95;
                    if s.abs() > 1e-5 {
                        any = true;
                    }
                }
                for s in self.groove_fx_delay_r.iter_mut() {
                    *s *= 0.95;
                    if s.abs() > 1e-5 {
                        any = true;
                    }
                }
                if !any {
                    self.groove_fx_delay_w = 0;
                }
            }

            // Soft clip suave post-FX para evitar clipping al mover PITCH/MOD/PERFORM.
            for i in 0..frames {
                let l = cb_l[i];
                let r = cb_r[i];
                cb_l[i] = l / (1.0 + l.abs() * 0.35);
                cb_r[i] = r / (1.0 + r.abs() * 0.35);
            }
        }

        // Inserts del bus Groove: la batería ya mezclada pasa por su cadena
        // antes de sumarse al master.
        {
            let gb = crate::clap_gui::GROOVE_BUS;
            if !self.fx_chains[gb].is_empty() {
                for f in 0..frames {
                    self.bufs[gb][0][f] = self.caja_buf[0][f];
                    self.bufs[gb][1][f] = self.caja_buf[1][f];
                }
                self.process_inserts(gb, frames);
                for f in 0..frames {
                    self.caja_buf[0][f] = self.bufs[gb][0][f];
                    self.caja_buf[1][f] = self.bufs[gb][1][f];
                }
            }
        }

        // EQ, mute y solo del bus Groove (después de sus inserts).
        let ge = audio.groove_eq;
        self.groove_eq.update(EqParams {
            sr: self.sample_rate as f32,
            low: ge.low,
            mid: ge.mid,
            high: ge.high,
            mid_f: ge.mid_f,
            mid_q: ge.mid_q,
            hpf_on: ge.hpf_on,
            lpf_on: ge.lpf_on,
            hpf_hz: ge.hpf_hz,
            lpf_hz: ge.lpf_hz,
        });
        let groove_audible = !audio.groove_mute && (!audio.any_solo || audio.groove_solo);
        let groove_gain = if groove_audible { 1.0 } else { 0.0 };
        let eq_tap = shared.rt.eq_tap();

        // ── EQ + mezcla final + metrónomo ──
        // ticks por sample: (BPM/60) * (PPQ) / sr  con PPQ = TICKS_PER_BAR/4
        let ticks_per_sample = if audio.playing && self.sample_rate > 0 {
            (audio.tempo / 60.0) * (TICKS_PER_BAR as f64 / 4.0) / self.sample_rate as f64
        } else {
            0.0
        };
        let beat_ticks = TICKS_PER_BAR as f64 / 4.0;
        let mut tick_f = self.engine.global_ticks() as f64;
        // Fase residual del click (decay en samples)
        // Se genera un impulso corto en cada frontera de beat.
        for f in 0..frames {
            let mut ml = 0.0f32;
            let mut mr = 0.0f32;
            let mut send_l = 0.0f32;
            let mut send_r = 0.0f32;
            let pdc_pos = self.pdc_pos;
            for t in 0..n {
                let (gl, gr, audible) = self.gains[t];
                if !audible {
                    if t == eq_tap {
                        shared.rt.push_eq_sample(0.0);
                    }
                    // aún avanzamos delay con silencio para mantener estado estable
                    let idx = t * self.pdc_len + pdc_pos;
                    if idx < self.pdc_l.len() {
                        self.pdc_l[idx] = 0.0;
                        self.pdc_r[idx] = 0.0;
                    }
                    continue;
                }
                // Mono: suma L+R (potencia constante) en ambos lados, para una entrada mono
                // que llegó a un solo canal.
                let (in_l, in_r) = if audio.tracks[t].mono {
                    let m =
                        (self.bufs[t][0][f] + self.bufs[t][1][f]) * std::f32::consts::FRAC_1_SQRT_2;
                    (m, m)
                } else {
                    (self.bufs[t][0][f], self.bufs[t][1][f])
                };
                let mut l = self.eq.bands[t].process(0, in_l);
                let mut r = self.eq.bands[t].process(1, in_r);
                if t == eq_tap {
                    shared.rt.push_eq_sample((l + r) * 0.5);
                }
                // PDC por pista (delay line preasignada)
                let d = self.pdc_delay[t].min(self.pdc_len.saturating_sub(1));
                let widx = t * self.pdc_len + pdc_pos;
                if widx < self.pdc_l.len() {
                    self.pdc_l[widx] = l;
                    self.pdc_r[widx] = r;
                    let ridx = t * self.pdc_len + ((pdc_pos + self.pdc_len - d) % self.pdc_len);
                    l = self.pdc_l[ridx];
                    r = self.pdc_r[ridx];
                }
                ml += l * gl;
                mr += r * gr;
                // Sends post-fader (pre-master) hacia el retorno compartido.
                // Ya vienen modulados y clampados en ModRuntime; 0.5 evita
                // que los cuatro sends a tope saturen el bus.
                let s = mod_mix.sends[t];
                let sa = (s[0] + s[1] + s[2] + s[3]) * 0.5;
                if sa > 0.0 {
                    send_l += l * gl * sa;
                    send_r += r * gr * sa;
                }
                let pk = l.abs().max(r.abs()) * gl.max(gr);
                if pk > self.peaks[t] {
                    self.peaks[t] = pk;
                }
            }
            // El Groove tiene su propio master; el master general se aplica después a todo.
            let eq_l = self.groove_eq.process(0, self.caja_buf[0][f]);
            let eq_r = self.groove_eq.process(1, self.caja_buf[1][f]);
            if eq_tap == crate::clap_gui::GROOVE_BUS {
                shared.rt.push_eq_sample((eq_l + eq_r) * 0.5 * groove_gain);
            }
            let gl = eq_l * mod_mix.groove_master * groove_gain;
            let gr = eq_r * mod_mix.groove_master * groove_gain;
            ml += gl;
            mr += gr;
            let gp = gl.abs().max(gr.abs());
            if gp > self.groove_peak {
                self.groove_peak = gp;
            }

            // Metrónomo: configurable (siempre / solo count-in de rec / off) y subdivisión.
            let rec_count_in = audio.recording
                && (0..audio.track_count as usize).any(|ti| {
                    self.engine
                        .active(ti)
                        .map(|a| a.scene == audio.rec_scene && a.state == ClipState::RecQueued)
                        .unwrap_or(false)
                });
            let metro_active = match audio.metronome_mode {
                1 => rec_count_in,                     // Solo count-in de grabación
                2 => false,                            // Off
                _ => audio.metronome && audio.playing, // Siempre (cuando está on y sonando)
            };
            if metro_active && ticks_per_sample > 0.0 {
                let prev = tick_f;
                tick_f += ticks_per_sample;
                let subdiv_ticks = match audio.metronome_subdiv {
                    2 => beat_ticks / 4.0, // 1/16
                    3 => beat_ticks / 8.0, // 1/32
                    1 => beat_ticks / 2.0, // 1/8
                    _ => beat_ticks,       // 1/4
                }
                .max(1.0);
                let prev_step = (prev / subdiv_ticks).floor();
                let cur_step = (tick_f / subdiv_ticks).floor();
                if cur_step > prev_step {
                    let is_bar =
                        ((cur_step as f64 * subdiv_ticks) % (beat_ticks * 4.0)).abs() < 1.0;
                    let is_beat = ((cur_step as f64 * subdiv_ticks) % beat_ticks).abs() < 1.0;
                    self.metro_env = if is_bar {
                        0.32
                    } else if is_beat {
                        0.20
                    } else {
                        0.11
                    };
                    self.metro_freq = if is_bar {
                        2200.0
                    } else if is_beat {
                        1400.0
                    } else {
                        900.0
                    };
                    self.metro_phase = 0.0;
                }
            } else if ticks_per_sample > 0.0 {
                tick_f += ticks_per_sample;
            }
            if self.metro_env > 0.001 {
                let s = self.metro_phase.sin() * self.metro_env;
                ml += s;
                mr += s;
                self.metro_phase +=
                    self.metro_freq * std::f32::consts::TAU / self.sample_rate as f32;
                if self.metro_phase > std::f32::consts::TAU {
                    self.metro_phase -= std::f32::consts::TAU;
                }
                // ~8 ms de decay
                self.metro_env *= 0.92;
            } else {
                self.metro_env = 0.0;
            }

            self.fx_send_l[f] = send_l;
            self.fx_send_r[f] = send_r;
            self.pdc_pos = (self.pdc_pos + 1) % self.pdc_len.max(1);
            // Se escribe premaster: el retorno se suma en el segundo pasaje.
            let base = f * channels;
            if channels == 1 {
                out[base] = (ml + mr) * 0.5;
            } else {
                out[base] = ml;
                out[base + 1] = mr;
                for c in 2..channels {
                    out[base + c] = 0.0;
                }
            }
        }

        // Retorno compartido: todos los sends del bloque alimentan un solo FX.
        self.fx_return.process(
            &self.fx_send_l[..frames],
            &self.fx_send_r[..frames],
            &mut self.fx_wet_l[..frames],
            &mut self.fx_wet_r[..frames],
            audio.fx_return_mode,
            audio.fx_return_level,
            audio.fx_return_time,
            audio.fx_return_tone,
        );
        // Suma del retorno al premaster: así los inserts del bus Master
        // también procesan la señal húmeda.
        for f in 0..frames {
            let base = f * channels;
            if channels == 1 {
                out[base] += (self.fx_wet_l[f] + self.fx_wet_r[f]) * 0.5;
            } else {
                out[base] += self.fx_wet_l[f];
                out[base + 1] += self.fx_wet_r[f];
            }
        }
        // Inserts del bus Master sobre la mezcla completa (antes del volumen).
        {
            let mb = crate::clap_gui::MASTER_BUS;
            if !self.fx_chains[mb].is_empty() {
                for f in 0..frames {
                    let base = f * channels;
                    if channels == 1 {
                        let m = out[base];
                        self.bufs[mb][0][f] = m;
                        self.bufs[mb][1][f] = m;
                    } else {
                        self.bufs[mb][0][f] = out[base];
                        self.bufs[mb][1][f] = out[base + 1];
                    }
                }
                self.process_inserts(mb, frames);
                for f in 0..frames {
                    let base = f * channels;
                    if channels == 1 {
                        out[base] = self.bufs[mb][0][f];
                    } else {
                        out[base] = self.bufs[mb][0][f];
                        out[base + 1] = self.bufs[mb][1][f];
                    }
                }
            }
        }
        for f in 0..frames {
            let base = f * channels;
            let (l, r) = if channels == 1 {
                let m = out[base];
                (m, m)
            } else {
                (out[base], out[base + 1])
            };
            let l = l * audio.master_volume;
            let r = r * audio.master_volume;
            let mp = l.abs().max(r.abs());
            if mp > self.peaks[MAX_TRACKS] {
                self.peaks[MAX_TRACKS] = mp;
            }
            if channels == 1 {
                out[base] = (l + r) * 0.5;
            } else {
                out[base] = l;
                out[base + 1] = r;
            }
            shared.rt.push_spectrum_sample((l + r) * 0.5);
        }

        for t in 0..n {
            shared.rt.set_peak(t, self.peaks[t]);
            self.peaks[t] = 0.0;
            if let Some(a) = self.engine.active(t) {
                shared.rt.set_playhead(t, a.playhead);
                shared.rt.set_loop_pass(t, a.pass);
                shared.rt.set_active_scene(t, a.scene);
            } else {
                shared.rt.set_loop_pass(t, 0);
                shared.rt.set_active_scene(t, 0xFF);
            }
        }
        shared.rt.set_peak(MAX_TRACKS, self.peaks[MAX_TRACKS]);
        self.peaks[MAX_TRACKS] = 0.0;
        shared.rt.set_groove_peak(self.groove_peak);
        self.groove_peak = 0.0;

        let any_playing = (0..audio.track_count as usize).any(|t| self.engine.active(t).is_some());
        // ── Input monitoring (Fase F2) ──
        // Drena el ring buffer de entrada y mezcla al output.
        // Si el input tiene más o menos canales que el output, se mapea el
        // primer canal de input a todos los canales de output (mono).
        if let (Some(cons), in_ch) = (&mut self.audio_in_cons, self.audio_in_ch as usize) {
            if in_ch > 0 && frames > 0 {
                let needed = frames * in_ch;
                if self.audio_in_scratch.len() != needed {
                    self.audio_in_scratch.resize(needed, 0.0);
                }
                // Leer exactamente `needed` muestras del ring buffer.
                // pop_slice devuelve un slice contiguo; si el ring es circular,
                // puede devolver menos de lo pedido, así que iteramos.
                let mut read = 0;
                while read < needed {
                    let slice = &mut self.audio_in_scratch[read..needed];
                    let got = cons.pop_slice(slice);
                    if got == 0 {
                        break;
                    }
                    read += got;
                }
                // Rellenar con ceros si faltan muestras (input más lento que output).
                for i in read..needed {
                    self.audio_in_scratch[i] = 0.0;
                }
                // Monitoreo por pista ARMADA y por su canal de entrada.
                let _ = any_playing;
                let out_ch = self.channels as usize;
                let mon_gain = 0.8f32;
                for t in 0..n {
                    let ta = &audio.tracks[t];
                    if !ta.arm {
                        continue;
                    }
                    let (gl, gr, audible) = self.gains[t];
                    if !audible {
                        continue;
                    }
                    // Si su clip ya suena, se oye el clip (no el instrumento en vivo).
                    if self.engine.active(t).is_some() {
                        continue;
                    }
                    let ch_t = (ta.input_ch as usize).min(in_ch - 1);
                    let mut pk = 0.0f32;
                    for f in 0..frames {
                        let s = self.audio_in_scratch[f * in_ch + ch_t] * mon_gain;
                        let l = s * gl * audio.master_volume;
                        let r = s * gr * audio.master_volume;
                        let base = f * out_ch;
                        if out_ch == 1 {
                            if base < out.len() {
                                out[base] += (l + r) * 0.5;
                            }
                        } else if base + 1 < out.len() {
                            out[base] += l;
                            out[base + 1] += r;
                        }
                        let a = s.abs() * gl.max(gr);
                        if a > pk {
                            pk = a;
                        }
                    }
                    if pk > self.peaks[t] {
                        self.peaks[t] = pk;
                    }
                }
                // El pico del input ya se contabiliza por pista en el monitoreo.
            }
        }

        // ── RecordEngine (Fase F3) ──
        // Detectar cambios en audio.recording y arrancar/parar slots.
        if self.rec_on && !self.was_recording {
            let rt = audio.rec_track as usize;
            let rs = audio.rec_scene as usize;
            self.rec_audio_slot = Some((rt, rs));
            // Posición del clip cuando empieza la toma: el overdub de audio se suma justo ahí.
            let phase_frames = self
                .engine
                .active(rt)
                .filter(|a| a.scene as usize == rs)
                .map(|a| (a.playhead as f64 * self.engine.samples_per_tick()).max(0.0) as usize)
                .unwrap_or(0);
            self.record_engine.start_recording(
                rt,
                rs,
                1,
                self.sample_rate,
                phase_frames,
                audio.rec_into_existing,
            );
            println!("[record] inicio: pista {} escena {}", rt + 1, rs + 1);
        } else if !self.rec_on && self.was_recording {
            // La toma se cierra en el clip donde EMPEZÓ, aunque el cursor se haya movido.
            let (rt, rs) = self
                .rec_audio_slot
                .take()
                .unwrap_or((audio.rec_track as usize, audio.rec_scene as usize));
            if let Some(clip) = self.record_engine.stop_recording(rt, rs) {
                let denom = (clip.sample_rate as usize * clip.channels as usize).max(1);
                let secs = clip.samples.len() / denom;
                println!(
                    "[record] fin: pista {} escena {} - {} muestras ({} s)",
                    rt + 1,
                    rs + 1,
                    clip.samples.len(),
                    secs
                );
                // RT: SOLO deposita el clip ya asignado en el slot global.
                // NO hay I/O ni alloc aquí: el loader escribe el WAV fuera.
                // Handoff inspirado en Maolan (BSD-2) y MAGDA (GPL-3):
                // el disco nunca se toca en el callback de audio.
                let mut slot = REC_SLOT.lock().unwrap_or_else(|e| e.into_inner());
                *slot = Some((rt, rs, clip));
            }
        }
        self.was_recording = self.rec_on;

        // Escribir muestras en todos los slots activos.
        if self.record_engine.is_any_recording() {
            // Se graba SOLO el canal de entrada de la pista que graba (clip mono).
            let in_ch = self.audio_in_ch as usize;
            if in_ch > 0 && self.audio_in_scratch.len() >= frames * in_ch {
                let rt = self
                    .rec_clip
                    .map(|(t, _)| t)
                    .unwrap_or(audio.rec_track as usize);
                let ch_t =
                    (audio.tracks[rt.min(n.saturating_sub(1))].input_ch as usize).min(in_ch - 1);
                if self.rec_mono.len() != frames {
                    self.rec_mono.resize(frames, 0.0);
                }
                for f in 0..frames {
                    self.rec_mono[f] = self.audio_in_scratch[f * in_ch + ch_t];
                }
                self.record_engine.write(&self.rec_mono[..frames]);
            }
        }

        // ── REC global: copia de la mezcla estéreo final (incluye FX master) ──
        self.service_master_rec(shared, out, frames, channels);
    }

    /// Captura la salida final a un WAV estéreo 16-bit mientras el usuario
    /// mantiene pulsado REC global. Abre/cierra el archivo al vuelo; el
    /// BufWriter evita golpear el disco en cada muestra.
    /// RT: solo empuja muestras al ring buffer SPSC. Sin I/O, sin locks.
    fn service_master_rec(
        &mut self,
        shared: &SessionShared,
        out: &[f32],
        frames: usize,
        channels: usize,
    ) {
        use std::sync::atomic::Ordering as O;
        if !shared.master_rec_active.load(O::Relaxed) {
            return;
        }
        for f in 0..frames {
            let base = f * channels;
            let (l, r) = if channels >= 2 {
                (out[base], out[base + 1])
            } else {
                (out[base], out[base])
            };
            let li = (l.clamp(-1.0, 1.0) * 32767.0) as i16;
            let ri = (r.clamp(-1.0, 1.0) * 32767.0) as i16;
            if !shared.master_rec_rb.push(li) {
                break;
            }
            if !shared.master_rec_rb.push(ri) {
                break;
            }
        }
        shared
            .master_rec_frames
            .fetch_add(frames as u64, O::Relaxed);
    }
}

pub fn start(shared: Arc<SessionShared>) -> Result<AudioHandle, String> {
    crate::clap_gui::install_alarm_handler();
    // Si se reinicia el audio durante una captura REC, el escritor anterior se
    // cierra al destruir el renderer y aquí se evita que la UI quede bloqueada.
    if shared
        .master_rec_active
        .load(std::sync::atomic::Ordering::Relaxed)
    {
        shared
            .master_rec_active
            .store(false, std::sync::atomic::Ordering::Relaxed);
        if let Ok(mut i) = shared.master_rec_info.lock() {
            *i = "REC interrumpido por reinicio de audio".into();
        }
    }
    // yabridge deduce el prefijo wine de la ruta de cada plugin. Un WINEPREFIX
    // heredado del shell lo fuerza a uno equivocado (plugin en .wine-arturia pero
    // wine en .wine) -> IComponent::initialize falla o crashea. Lo quitamos para
    // que funcione igual desde terminal que desde el menú.
    // Escape: LANZADERA_KEEP_WINEPREFIX=1 conserva la variable.
    if std::env::var_os("LANZADERA_KEEP_WINEPREFIX").is_none() {
        if let Some(v) = std::env::var_os("WINEPREFIX") {
            println!(
                "[lanzadera] quitando WINEPREFIX={:?} (yabridge auto-detecta por plugin)",
                v
            );
            std::env::remove_var("WINEPREFIX");
        }
    }
    #[cfg(feature = "jack")]
    {
        if let Ok(h) = cpal::host_from_id(cpal::HostId::Jack) {
            if let Ok(a) = build_for_host(h, shared.clone()) {
                println!("[lanzadera] audio: JACK (PipeWire si se lanzó con pw-jack)");
                return Ok(a);
            }
        }
    }
    let a = build_for_host(cpal::default_host(), shared)?;
    println!("[lanzadera] audio: ALSA/default @ {} Hz", a.sample_rate);
    Ok(a)
}

/// Lista dispositivos de salida disponibles (nombre).
pub fn list_output_devices() -> Vec<String> {
    let host = cpal::default_host();
    let mut out = Vec::new();
    if let Ok(devs) = host.output_devices() {
        for d in devs {
            if let Ok(name) = d.name() {
                out.push(name);
            }
        }
    }
    out
}

fn build_for_host(host: cpal::Host, shared: Arc<SessionShared>) -> Result<AudioHandle, String> {
    let cfg_audio = lanzadera_core::config::get();
    let device_name_want = cfg_audio.audio_device.trim().to_string();
    let device = {
        let mut chosen = None;
        if !device_name_want.is_empty() {
            if let Ok(devs) = host.output_devices() {
                for d in devs {
                    if let Ok(name) = d.name() {
                        if name == device_name_want {
                            chosen = Some(d);
                            break;
                        }
                    }
                }
            }
        }
        match chosen {
            Some(d) => d,
            None => host
                .default_output_device()
                .ok_or("sin dispositivo de salida")?,
        }
    };
    let supported = device.default_output_config().map_err(|e| e.to_string())?;
    let channels = supported.channels() as usize;
    let device_name = device.name().unwrap_or_else(|_| "(desconocido)".to_string());
    // Alinear la app a la tasa del grafo PipeWire (48000) para evitar remuestreo
    // por bloque, que bajo pipewire-alsa es una fuente tipica de xruns.
    // Override manual: LANZADERA_RATE=48000 (o la tasa que quieras forzar).
    let sample_rate = {
        let default_rate = supported.sample_rate().0;
        let cfg_rate = cfg_audio.audio_sample_rate;
        let env_rate = std::env::var("LANZADERA_RATE").ok().and_then(|v| v.parse::<u32>().ok());
        let want_rate = env_rate.or(if cfg_rate > 0 { Some(cfg_rate) } else { None });
        match want_rate {
            Some(r) if (8000..=384000).contains(&r) => r,
            _ => {
                let has48 = device
                    .supported_output_configs()
                    .ok()
                    .map(|mut it| {
                        it.any(|c| c.min_sample_rate().0 <= 48000 && 48000 <= c.max_sample_rate().0)
                    })
                    .unwrap_or(false);
                if has48 && default_rate != 48000 {
                    println!(
                        "[lanzadera] usando 48000 Hz (tasa del grafo) en vez de {} Hz",
                        default_rate
                    );
                    48000
                } else {
                    default_rate
                }
            }
        }
    };
    // El Default de ALSA suele ser grande y añade decenas de ms entre pulsar
    // una tecla y oírla. LANZADERA_BUFFER env tiene prioridad; si no, config.
    let cfg_buf = cfg_audio.audio_buffer_frames;
    let want = std::env::var("LANZADERA_BUFFER")
        .ok()
        .and_then(|v| v.parse::<u32>().ok())
        .unwrap_or(if cfg_buf == 0 { 256 } else { cfg_buf });
    // En JACK/PipeWire el buffer lo fija el servidor (PIPEWIRE_LATENCY).
    // HostId::Jack solo existe con la feature "jack" de cpal.
    #[cfg(feature = "jack")]
    let is_jack = host.id() == cpal::HostId::Jack;
    #[cfg(not(feature = "jack"))]
    let is_jack = false;
    let buffer_size = if want == 0 || is_jack {
        cpal::BufferSize::Default
    } else {
        match supported.buffer_size() {
            cpal::SupportedBufferSize::Range { min, max } => {
                cpal::BufferSize::Fixed(want.clamp(*min, *max))
            }
            cpal::SupportedBufferSize::Unknown => cpal::BufferSize::Fixed(want),
        }
    };
    if let cpal::BufferSize::Fixed(n) = buffer_size {
        println!(
            "[lanzadera] buffer: {} frames (~{:.1} ms)",
            n,
            n as f64 * 1000.0 / sample_rate as f64
        );
    }
    if is_jack {
        println!("[lanzadera] JACK/PipeWire: quantum del servidor (PIPEWIRE_LATENCY)");
    }
    let cfg = cpal::StreamConfig {
        channels: channels as u16,
        sample_rate: cpal::SampleRate(sample_rate),
        buffer_size,
    };

    // Diagnóstico Fase 0: registrar host/dispositivo/tasa/entrada (hilo de arranque, no RT).
    let host_label = if is_jack { "JACK/PipeWire".to_string() } else { format!("{:?}", host.id()) };
    *shared.diag_host.lock().unwrap() = host_label.clone();
    *shared.diag_device.lock().unwrap() = device_name.clone();
    shared
        .diag_sample_rate
        .store(sample_rate, std::sync::atomic::Ordering::Relaxed);
    // Sampler nativo: fijar la tasa real del stream y pedir los mapas de pistas activas.
    {
        let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
        shared.sampler.set_sample_rate(sample_rate, &st);
    }

    #[allow(unused_mut)] // sin las features clap/vst3 no se añade nada
    let mut loaded: Vec<(usize, u8, usize, String)> = Vec::new();

    // Estado de GUI limpio en cada (re)arranque: si se quito un plugin, su
    // boton "Interfaz" no debe quedar activo.
    #[cfg(feature = "clap")]
    for t in 0..crate::clap_gui::MAX_PLUGIN_SLOTS {
        crate::clap_gui::clear_slot(t);
    }

    #[cfg(feature = "clap")]
    let (mut plugins, instances, retire_tx, retire_rx) = {
        let mut plugins: [Option<Processor>; MAX_TRACKS] = std::array::from_fn(|_| None);
        let mut instances = Vec::new();
        let (tx, rx) = std::sync::mpsc::channel();
        let plugs: Vec<(usize, String, Option<String>, Option<String>)> = {
            let st = shared.state.lock().unwrap();
            st.tracks
                .iter()
                .enumerate()
                .filter_map(|(i, tr)| {
                    tr.plugin_path
                        .clone()
                        .map(|p| (i, p, tr.plugin_id.clone(), tr.plugin_state.clone()))
                })
                .collect()
        };
        for (t, path, id, state) in plugs {
            if lanzadera_core::is_native_sampler_path(Some(&path)) {
                continue;
            } // sampler nativo: no es un plugin externo
            if path.ends_with(".vst3") || path.starts_with("lv2:") {
                continue;
            } // los cargan los bloques VST3 / LV2
            match clap_host::load(&path, id.as_deref(), sample_rate, MAX_BLOCK as u32, t) {
                Ok((mut inst, proc, name, params, latency, supports_sc)) => {
                    shared.track_latency_samples[t]
                        .store(latency, std::sync::atomic::Ordering::Relaxed);
                    shared.track_fx_sidechain_supported[t]
                        .store(supports_sc, std::sync::atomic::Ordering::Relaxed);
                    println!(
                        "[lanzadera] CLAP pista {}: {} · {} parámetros",
                        t + 1,
                        name,
                        params.len()
                    );

                    // Tabla RT: param_idx -> clap_param_id.
                    crate::clap_params::set_track_params(t, &params);

                    // Estado UI: (id_string, nombre, valor normalizado).
                    let ui_params: Vec<(String, String, f32)> = params
                        .iter()
                        .map(|p| (p.id.to_string(), p.name.clone(), p.value))
                        .collect();
                    shared.set_plugin_params(t, ui_params);

                    plugins[t] = Some(proc);
                    crate::clap_gui::probe(&mut inst, t);
                    // Estado guardado en el proyecto (parámetros, preset interno…).
                    if let Some(bytes) = state.as_deref().and_then(lanzadera_core::b64::decode) {
                        if clap_host::load_state(&mut inst, &bytes) {
                            println!("[lanzadera] estado restaurado en pista {}", t + 1);
                        }
                    }
                    loaded.push((t, 0, 0, path.clone()));
                    instances.push((t, inst));
                }
                Err(e) => {
                    crate::clap_params::clear_track_params(t);
                    crate::clap_gui::notify(format!("⚠ CLAP pista {}: {}", t + 1, e));
                }
            }
        }
        (plugins, instances, Some(tx), Some(rx))
    };
    #[cfg(feature = "clap")]
    let _ = &mut plugins;

    #[cfg(feature = "vst3")]
    let mut vst3_plugins: [Option<vst3_slot::Vst3Slot>; MAX_TRACKS] = std::array::from_fn(|_| None);
    #[cfg(feature = "vst3")]
    let mut vst3_handles = Vec::new();
    #[cfg(feature = "vst3")]
    {
        let plugs: Vec<(usize, String, Option<String>)> = {
            let st = shared.state.lock().unwrap();
            st.tracks
                .iter()
                .enumerate()
                .filter_map(|(i, tr)| {
                    tr.plugin_path
                        .as_ref()
                        .filter(|p| p.trim_end_matches('/').ends_with(".vst3"))
                        .map(|p| (i, p.clone(), tr.plugin_state.clone()))
                })
                .collect()
        };
        for (t, path, state) in plugs {
            match vst3_slot::load(&path, sample_rate, MAX_BLOCK as u32) {
                Ok(slot) => {
                    println!(
                        "[lanzadera] VST3 pista {}: {} · {} parámetros ({}) · editor={}",
                        t + 1,
                        slot.name,
                        slot.params.len(),
                        if slot.is_instrument {
                            "instrumento"
                        } else {
                            "efecto"
                        },
                        slot.has_editor
                    );
                    // Tabla RT param_idx -> id (misma que CLAP). VST3 trabaja en
                    // 0..1 normalizado, asi que min=0 y max=1: plain == normalizado.
                    let infos: Vec<clap_host::PluginParamInfo> = slot
                        .params
                        .iter()
                        .map(|p| clap_host::PluginParamInfo {
                            id: p.id,
                            name: p.name.clone(),
                            value: p.value,
                            min: 0.0,
                            max: 1.0,
                        })
                        .collect();
                    crate::clap_params::set_track_params(t, &infos);
                    let ui_params: Vec<(String, String, f32)> = slot
                        .params
                        .iter()
                        .map(|p| (p.id.to_string(), p.name.clone(), p.value))
                        .collect();
                    shared.set_plugin_params(t, ui_params);
                    crate::clap_gui::set_avail(t, slot.has_editor);
                    crate::clap_gui::set_open(t, false);
                    vst3_handles.push((t, slot.plugin.clone()));
                    if let Some(bytes) = state.as_deref().and_then(lanzadera_core::b64::decode) {
                        if let Ok(mut pl) = slot.plugin.lock() {
                            let _ = pl.load_state(&bytes);
                        }
                    }
                    loaded.push((t, 0, 0, path.clone()));
                    vst3_plugins[t] = Some(slot);
                }
                Err(e) => {
                    crate::clap_params::clear_track_params(t);
                    crate::clap_gui::notify(format!("⚠ VST3 pista {}: {}", t + 1, e));
                }
            }
        }
    }
    #[cfg(feature = "vst3")]
    let _ = &mut vst3_plugins;

    #[cfg(feature = "lv2")]
    let mut lv2_plugins: [Option<lv2_host::Lv2Slot>; MAX_TRACKS] = std::array::from_fn(|_| None);
    #[cfg(feature = "lv2")]
    let mut lv2_note_fx: [Vec<(u64, lv2_host::Lv2Slot)>; MAX_TRACKS] =
        std::array::from_fn(|_| Vec::new());
    #[cfg(feature = "lv2")]
    let mut lv2_controls: Vec<(usize, u8, usize, Arc<lv2_host::Controls>)> = Vec::new();
    #[cfg(feature = "lv2")]
    {
        let plugs: Vec<(usize, String, Option<String>)> = {
            let st = shared.state.lock().unwrap();
            st.tracks
                .iter()
                .enumerate()
                .take(MAX_TRACKS)
                .filter_map(|(i, tr)| {
                    tr.plugin_path
                        .as_ref()
                        .filter(|p| lv2_host::is_lv2(p))
                        .map(|p| (i, p.clone(), tr.plugin_state.clone()))
                })
                .collect()
        };
        for (t, path, state) in plugs {
            match lv2_host::load(&path, sample_rate, MAX_BLOCK as u32) {
                Ok(slot) => {
                    println!("[lanzadera] LV2 pista {}: {}", t + 1, slot.name);
                    restore_lv2_state(&slot, state.as_deref());
                    // Tabla RT y lista de la UI, igual que VST3 (valores 0..1).
                    let ui_params = slot.controls.ui_params();
                    let infos: Vec<clap_host::PluginParamInfo> = slot
                        .controls
                        .params
                        .iter()
                        .zip(&ui_params)
                        .map(|(p, ui)| clap_host::PluginParamInfo {
                            id: p.id,
                            name: p.name.clone(),
                            value: ui.2,
                            min: 0.0,
                            max: 1.0,
                        })
                        .collect();
                    crate::clap_params::set_track_params(t, &infos);
                    shared.set_plugin_params(t, ui_params);
                    shared.track_latency_samples[t]
                        .store(slot.latency, std::sync::atomic::Ordering::Relaxed);
                    loaded.push((t, 0, 0, path.clone()));
                    lv2_controls.push((t, 0, 0, slot.controls.clone()));
                    crate::lv2_gui::register(t, &path, slot.controls.clone());
                    lv2_plugins[t] = Some(slot);
                }
                Err(e) => {
                    crate::clap_params::clear_track_params(t);
                    crate::clap_gui::notify(format!("⚠ LV2 pista {}: {}", t + 1, e));
                }
            }
        }
    }

    // ── Note FX / FX por pista (paso 2) ──
    // Note FX: solo CLAP y solo en pistas con instrumento plugin (las notas llegan al
    // instrumento por la cola neutral pev). FX: CLAP o VST3, en pistas MIDI y de audio.
    #[cfg(feature = "clap")]
    let mut note_fx: [Vec<Processor>; MAX_TRACKS] = std::array::from_fn(|_| Vec::new());
    #[allow(unused_mut)]
    let mut fx_chains: [Vec<FxInst>; crate::clap_gui::CHAIN_TRACKS] =
        std::array::from_fn(|_| Vec::new());
    #[cfg(feature = "clap")]
    let mut fx_instances: Vec<(usize, clap_host::Instance)> = Vec::new();
    #[cfg(feature = "vst3")]
    let mut fx_vst3_handles: Vec<(usize, std::sync::Arc<Mutex<vst3_host::plugin::Plugin>>)> =
        Vec::new();
    {
        type Chain = Vec<lanzadera_core::track::PluginSlot>;
        let slots: Vec<(usize, Chain, Chain, bool)> = {
            let st = shared.state.lock().unwrap();
            let mut slots: Vec<(usize, Chain, Chain, bool)> = st
                .tracks
                .iter()
                .enumerate()
                .take(MAX_TRACKS)
                .map(|(i, tr)| {
                    (
                        i,
                        tr.note_fx_chain.clone(),
                        tr.fx_chain.clone(),
                        tr.plugin_path.is_some(),
                    )
                })
                .collect();
            slots.push((
                crate::clap_gui::MASTER_BUS,
                Vec::new(),
                st.master_fx_chain.clone(),
                false,
            ));
            slots.push((
                crate::clap_gui::GROOVE_BUS,
                Vec::new(),
                st.groove_fx_chain.clone(),
                false,
            ));
            slots
        };
        for (t, nchain, fchain, has_instr) in slots {
            if nchain.len() > crate::clap_gui::CHAIN_MAX
                || fchain.len() > crate::clap_gui::CHAIN_MAX
            {
                crate::clap_gui::notify(format!(
                    "⚠ {}: máximo {} plugins por cadena; el resto se ignora",
                    bus_label(t),
                    crate::clap_gui::CHAIN_MAX
                ));
            }
            if !has_instr && nchain.iter().any(|sl| !sl.bypass) {
                crate::clap_gui::notify(format!(
                    "⚠ Note FX pista {}: la pista no tiene instrumento plugin; no se aplica",
                    t + 1
                ));
            }
            for (_i, slot) in nchain.iter().enumerate().take(crate::clap_gui::CHAIN_MAX) {
                if slot.bypass || !has_instr {
                    continue;
                }
                if slot.path.starts_with("lv2:") {
                    #[cfg(feature = "lv2")]
                    match lv2_host::load(&slot.path, sample_rate, MAX_BLOCK as u32) {
                        Ok(s) if s.kind == lanzadera_core::PluginKind::NoteFx => {
                            println!("[lanzadera] Note FX LV2 pista {}: {}", t + 1, s.name);
                            restore_lv2_state(&s, slot.state.as_deref());
                            shared.set_chain_plugin_params(
                                t,
                                lanzadera_core::remote::DeviceRef::NoteFx {
                                    slot_uid: slot.slot_uid,
                                },
                                s.controls.ui_params(),
                            );
                            let gui_id = crate::clap_gui::nfx_gui_id(t, _i);
                            loaded.push((t, 1, _i, slot.path.clone()));
                            lv2_controls.push((t, 1, _i, s.controls.clone()));
                            crate::lv2_gui::register(gui_id, &slot.path, s.controls.clone());
                            lv2_note_fx[t].push((slot.slot_uid, s));
                        }
                        Ok(s) => crate::clap_gui::notify(format!(
                            "⚠ Note FX pista {}: «{}» no es un efecto MIDI",
                            t + 1,
                            s.name
                        )),
                        Err(e) => crate::clap_gui::notify(format!(
                            "⚠ Note FX LV2 pista {}: {}",
                            t + 1,
                            e
                        )),
                    }
                    #[cfg(not(feature = "lv2"))]
                    crate::clap_gui::notify(format!(
                        "⚠ Note FX pista {}: compila con --features lv2",
                        t + 1
                    ));
                    continue;
                }
                if slot.path.trim_end_matches('/').ends_with(".vst3") {
                    crate::clap_gui::notify(format!("⚠ Note FX pista {}: los Note FX VST3 aún no se procesan; usa la versión CLAP", t + 1));
                    continue;
                }
                #[cfg(feature = "clap")]
                {
                    let i = _i;
                    let gui_id = crate::clap_gui::nfx_gui_id(t, i);
                    match clap_host::load(
                        &slot.path,
                        slot.id.as_deref(),
                        sample_rate,
                        MAX_BLOCK as u32,
                        gui_id,
                    ) {
                        Ok((mut inst, proc, name, _params, latency, supports_sc)) => {
                            shared.track_latency_samples[t].store(
                                shared.track_latency_samples[t]
                                    .load(std::sync::atomic::Ordering::Relaxed)
                                    .max(latency),
                                std::sync::atomic::Ordering::Relaxed,
                            );
                            if supports_sc {
                                shared.track_fx_sidechain_supported[t]
                                    .store(true, std::sync::atomic::Ordering::Relaxed);
                            }
                            // recompute PDC max (hot-ish)
                            let mut pdc_max = 0u32;
                            for i in 0..MAX_TRACKS {
                                let v = shared.track_latency_samples[i]
                                    .load(std::sync::atomic::Ordering::Relaxed);
                                if v > pdc_max {
                                    pdc_max = v;
                                }
                            }
                            shared
                                .pdc_samples
                                .store(pdc_max, std::sync::atomic::Ordering::Relaxed);
                            println!("[lanzadera] Note FX {} pista {}: {}", i + 1, t + 1, name);
                            crate::clap_gui::probe(&mut inst, gui_id);
                            if let Some(bytes) =
                                slot.state.as_deref().and_then(lanzadera_core::b64::decode)
                            {
                                let _ = clap_host::load_state(&mut inst, &bytes);
                            }
                            loaded.push((t, 1, i, slot.path.clone()));
                            note_fx[t].push(proc);
                            fx_instances.push((gui_id, inst));
                        }
                        Err(e) => crate::clap_gui::notify(format!(
                            "⚠ Note FX {} pista {}: {}",
                            i + 1,
                            t + 1,
                            e
                        )),
                    }
                }
                #[cfg(not(feature = "clap"))]
                let _ = _i;
            }
            for (i, slot) in fchain.iter().enumerate().take(crate::clap_gui::CHAIN_MAX) {
                if slot.bypass {
                    continue;
                }
                #[cfg(feature = "clap")]
                let gui_id = crate::clap_gui::fx_gui_id(t, i);
                #[cfg(not(feature = "clap"))]
                let _gui_id = crate::clap_gui::fx_gui_id(t, i);
                if slot.path.starts_with("lv2:") {
                    #[cfg(feature = "lv2")]
                    match lv2_host::load(&slot.path, sample_rate, MAX_BLOCK as u32) {
                        Ok(s) if s.kind == lanzadera_core::PluginKind::Fx => {
                            println!(
                                "[lanzadera] FX LV2 {} en {}: {}",
                                i + 1,
                                bus_label(t),
                                s.name
                            );
                            restore_lv2_state(&s, slot.state.as_deref());
                            shared.set_chain_plugin_params(
                                t,
                                lanzadera_core::remote::DeviceRef::Fx {
                                    slot_uid: slot.slot_uid,
                                },
                                s.controls.ui_params(),
                            );
                            if t < MAX_TRACKS {
                                shared.track_latency_samples[t].fetch_max(
                                    s.latency,
                                    std::sync::atomic::Ordering::Relaxed,
                                );
                            }
                            loaded.push((t, 2, i, slot.path.clone()));
                            lv2_controls.push((t, 2, i, s.controls.clone()));
                            crate::lv2_gui::register(gui_id, &slot.path, s.controls.clone());
                            fx_chains[t].push(FxInst::Lv2 {
                                slot: s,
                                uid: slot.slot_uid,
                            });
                        }
                        Ok(s) => crate::clap_gui::notify(format!(
                            "⚠ FX {}: «{}» no es un efecto de audio",
                            bus_label(t),
                            s.name
                        )),
                        Err(e) => crate::clap_gui::notify(format!(
                            "⚠ FX LV2 {} en {}: {}",
                            i + 1,
                            bus_label(t),
                            e
                        )),
                    }
                    #[cfg(not(feature = "lv2"))]
                    crate::clap_gui::notify(format!(
                        "⚠ FX {}: compila con --features lv2",
                        bus_label(t)
                    ));
                } else if slot.path.trim_end_matches('/').ends_with(".vst3") {
                    #[cfg(feature = "vst3")]
                    match vst3_slot::load(&slot.path, sample_rate, MAX_BLOCK as u32) {
                        Ok(vslot) => {
                            if vslot.is_instrument {
                                crate::clap_gui::notify(format!(
                                    "⚠ FX {}: «{}» es un instrumento, no un efecto",
                                    bus_label(t),
                                    vslot.name
                                ));
                            } else {
                                println!(
                                    "[lanzadera] FX VST3 {} en {}: {}",
                                    i + 1,
                                    bus_label(t),
                                    vslot.name
                                );
                                #[cfg(feature = "clap")]
                                {
                                    crate::clap_gui::set_avail(gui_id, vslot.has_editor);
                                    crate::clap_gui::set_open(gui_id, false);
                                }
                                if let Some(bytes) =
                                    slot.state.as_deref().and_then(lanzadera_core::b64::decode)
                                {
                                    if let Ok(mut pl) = vslot.plugin.lock() {
                                        let _ = pl.load_state(&bytes);
                                    }
                                }
                                loaded.push((t, 2, i, slot.path.clone()));
                                #[cfg(feature = "clap")]
                                fx_vst3_handles.push((gui_id, vslot.plugin.clone()));
                                #[cfg(not(feature = "clap"))]
                                let _ = gui_id;
                                fx_chains[t].push(FxInst::Vst3 {
                                    slot: vslot,
                                    uid: slot.slot_uid,
                                });
                            }
                        }
                        Err(e) => crate::clap_gui::notify(format!(
                            "⚠ FX VST3 {} en {}: {}",
                            i + 1,
                            bus_label(t),
                            e
                        )),
                    }
                } else {
                    #[cfg(feature = "clap")]
                    match clap_host::load(
                        &slot.path,
                        slot.id.as_deref(),
                        sample_rate,
                        MAX_BLOCK as u32,
                        gui_id,
                    ) {
                        Ok((mut inst, proc, name, _params, latency, supports_sc)) => {
                            shared.track_latency_samples[t].store(
                                shared.track_latency_samples[t]
                                    .load(std::sync::atomic::Ordering::Relaxed)
                                    .max(latency),
                                std::sync::atomic::Ordering::Relaxed,
                            );
                            if supports_sc {
                                shared.track_fx_sidechain_supported[t]
                                    .store(true, std::sync::atomic::Ordering::Relaxed);
                            }
                            // recompute PDC max (hot-ish)
                            let mut pdc_max = 0u32;
                            for i in 0..MAX_TRACKS {
                                let v = shared.track_latency_samples[i]
                                    .load(std::sync::atomic::Ordering::Relaxed);
                                if v > pdc_max {
                                    pdc_max = v;
                                }
                            }
                            shared
                                .pdc_samples
                                .store(pdc_max, std::sync::atomic::Ordering::Relaxed);
                            println!(
                                "[lanzadera] FX CLAP {} en {}: {}",
                                i + 1,
                                bus_label(t),
                                name
                            );
                            crate::clap_gui::probe(&mut inst, gui_id);
                            if let Some(bytes) =
                                slot.state.as_deref().and_then(lanzadera_core::b64::decode)
                            {
                                let _ = clap_host::load_state(&mut inst, &bytes);
                            }
                            loaded.push((t, 2, i, slot.path.clone()));
                            fx_chains[t].push(FxInst::Clap {
                                proc,
                                uid: slot.slot_uid,
                            });
                            fx_instances.push((gui_id, inst));
                        }
                        Err(e) => crate::clap_gui::notify(format!(
                            "⚠ FX CLAP {} en {}: {}",
                            i + 1,
                            bus_label(t),
                            e
                        )),
                    }
                }
            }
        }
    }

    // ── Motor de drums de Caja (Fase 4A) ──
    // El store vive en SessionShared: la UI lo necesita para saber qué
    // muestra sonó (cur_idx) y cuál está fijada (pin_idx).
    let caja_store = shared.caja_store.clone();
    let caja_loader = CajaLoader::spawn(caja_store.clone(), sample_rate);
    let caja_kit = default_kit_state().pads;
    let caja_host: [(u32, u8, u8); NUM_PADS] =
        std::array::from_fn(|i| (PadLive::default_for(i).seed, 0, ALL_LOCK));
    let caja_scheduler = CajaScheduler::new(shared.caja_sched.clone(), sample_rate as f64);

    // ── Input stream (Fase F2 / Fase 1) ──
    // La env LANZADERA_NO_AUDIO_IN=1 manda (desactiva). Si no está, usa la preferencia.
    let input_enabled_cfg = cfg_audio.audio_input_enabled;
    let input_disabled_by_env = std::env::var_os("LANZADERA_NO_AUDIO_IN").is_some();
    let audio_in = if input_disabled_by_env {
        println!("[lanzadera] audio input: desactivado (LANZADERA_NO_AUDIO_IN=1)");
        (None, None, 0u16)
    } else if !input_enabled_cfg {
        println!("[lanzadera] audio input: desactivado (preferencia)");
        (None, None, 0u16)
    } else {
        match crate::audio_input::open(&host, sample_rate as usize * 8) {
            Ok((stream, cons)) => {
                println!(
                    "[lanzadera] audio input: {} Hz · {} canales",
                    stream.sample_rate, stream.channels
                );
                let ch = stream.channels;
                (Some(stream), Some(cons), ch)
            }
            Err(e) => {
                eprintln!("[lanzadera] audio input: {}", e);
                (None, None, 0u16)
            }
        }
    };
    let (audio_in_stream, audio_in_cons, audio_in_ch) = audio_in;
    shared.input_channels.store(
        audio_in_ch.min(255) as u8,
        std::sync::atomic::Ordering::Relaxed,
    );
    shared
        .diag_input_active
        .store(audio_in_ch > 0, std::sync::atomic::Ordering::Relaxed);
    println!(
        "[lanzadera][diag] host={} dev=\"{}\" sr={}Hz entrada_activa={}",
        host_label, device_name, sample_rate, audio_in_ch > 0
    );

    let mut pdc_max = 0u32;
    for i in 0..MAX_TRACKS {
        let v = shared.track_latency_samples[i].load(std::sync::atomic::Ordering::Relaxed);
        if v > pdc_max {
            pdc_max = v;
        }
    }
    shared
        .pdc_samples
        .store(pdc_max, std::sync::atomic::Ordering::Relaxed);
    let pdc_cap = (pdc_max as usize).max(sample_rate as usize); // >=1s margen para hot-PDC
    let pdc_len = pdc_cap.max(1);
    shared
        .pdc_applied_samples
        .store(pdc_max, std::sync::atomic::Ordering::Relaxed);
    let mut pdc_delay = [0usize; MAX_TRACKS];
    let mut sc_source = [255u8; MAX_TRACKS];
    let mut sc_supported = [false; MAX_TRACKS];
    {
        let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
        for i in 0..MAX_TRACKS {
            let v =
                shared.track_latency_samples[i].load(std::sync::atomic::Ordering::Relaxed) as usize;
            pdc_delay[i] = (pdc_max as usize).saturating_sub(v);
            sc_source[i] = st
                .tracks
                .get(i)
                .and_then(|tr| tr.fx_chain.first())
                .and_then(|sl| sl.sidechain_source)
                .unwrap_or(255);
            shared.track_fx_sidechain_source[i]
                .store(sc_source[i], std::sync::atomic::Ordering::Relaxed);
            sc_supported[i] =
                shared.track_fx_sidechain_supported[i].load(std::sync::atomic::Ordering::Relaxed);
        }
    }
    let mut renderer = Renderer::new_for_stream(
        sample_rate, channels, pdc_cap, pdc_len, pdc_delay, sc_source, sc_supported,
        audio_in_cons, audio_in_ch, caja_store, caja_kit, caja_host, caja_scheduler,
        #[cfg(feature = "clap")] plugins,
        #[cfg(feature = "vst3")] vst3_plugins,
        #[cfg(feature = "clap")] note_fx,
        fx_chains,
        #[cfg(feature = "clap")] retire_tx,
    );
    #[cfg(feature = "lv2")]
    {
        renderer.lv2_plugins = lv2_plugins;
        renderer.lv2_note_fx = lv2_note_fx;
    }
    let _ = &mut renderer;
    // Reanudar la reproducción si este arranque viene de un reinicio por plugins/pistas
    // (no al abrir proyectos: ahí `restore_playback` está apagado).
    renderer.snap_sink = Some(shared.clone());
    if shared
        .restore_playback
        .swap(false, std::sync::atomic::Ordering::Relaxed)
    {
        let removed = shared
            .restore_removed_track
            .swap(usize::MAX, std::sync::atomic::Ordering::Relaxed);
        let snap = shared
            .playback_snap
            .lock()
            .ok()
            .and_then(|mut g| g.take());
        if let Some(snap) = snap {
            let rm = if removed == usize::MAX { None } else { Some(removed) };
            let mut ev = Vec::with_capacity(MAX_TRACKS);
            renderer.engine.restore(&snap, rm, &mut ev);
            renderer.restore_events = ev;
        }
    }

    let cb_shared = shared.clone();
    let cb_shared2 = shared.clone();
    let stream = device
        .build_output_stream(
            &cfg,
            move |out: &mut [f32], _info| {
                // Paso 1 CLAP: marca este hilo como el de audio para
                // clap_host_thread_check. Idempotente y RT-safe: es un único
                // store en un thread-local (sin locks, sin alloc, ~1 ns).
                // Además hace que clap_services::wake() NO toque egui desde
                // aquí: un request_callback en RT solo setea el flag y lo
                // atiende el hilo principal en el siguiente poll().
                #[cfg(feature = "clap")]
                crate::clap_services::mark_audio_thread();

                let t0 = std::time::Instant::now();
                let chunk = MAX_BLOCK * channels.max(1);
                for piece in out.chunks_mut(chunk) {
                    renderer.render(piece, &cb_shared);
                }
                let frames = (out.len() / channels.max(1)) as u32;
                let sr = sample_rate.max(1);
                let budget_ns = (frames as u64 * 1_000_000_000) / sr as u64;
                let used_ns = t0.elapsed().as_nanos() as u64;
                let used_us = used_ns / 1000;
                let permille = ((used_us.saturating_mul(1000)) / (budget_ns / 1000).max(1)).min(9999) as u32;
                let o = std::sync::atomic::Ordering::Relaxed;
                cb_shared.dsp_load_permille.store(permille, o);
                // Diagnóstico (Fase 0): contadores atómicos, sin locks/alloc.
                cb_shared.diag_cb_count.fetch_add(1, o);
                cb_shared.diag_cb_time_sum_ns.fetch_add(used_ns, o);
                // min/max frames
                let mut cur_min = cb_shared.diag_cb_frames_min.load(o);
                while frames < cur_min
                    && cb_shared
                        .diag_cb_frames_min
                        .compare_exchange_weak(cur_min, frames, o, o)
                        .is_err()
                {
                    cur_min = cb_shared.diag_cb_frames_min.load(o);
                }
                let mut cur_max = cb_shared.diag_cb_frames_max.load(o);
                while frames > cur_max
                    && cb_shared
                        .diag_cb_frames_max
                        .compare_exchange_weak(cur_max, frames, o, o)
                        .is_err()
                {
                    cur_max = cb_shared.diag_cb_frames_max.load(o);
                }
                // max tiempo
                let mut cur_t = cb_shared.diag_cb_time_max_ns.load(o);
                while used_ns > cur_t
                    && cb_shared
                        .diag_cb_time_max_ns
                        .compare_exchange_weak(cur_t, used_ns, o, o)
                        .is_err()
                {
                    cur_t = cb_shared.diag_cb_time_max_ns.load(o);
                }
                // jitter entre callbacks: max delta entre inicios consecutivos.
                // thread-local: sin alloc/lock; el callback corre en un solo hilo.
                thread_local! { static LAST_START: std::cell::Cell<Option<std::time::Instant>> = const { std::cell::Cell::new(None) }; }
                LAST_START.with(|c| {
                    if let Some(prev) = c.get() {
                        let jitter = t0.duration_since(prev).as_nanos() as u64;
                        let mut cur_j = cb_shared.diag_cb_jitter_max_ns.load(o);
                        while jitter > cur_j
                            && cb_shared
                                .diag_cb_jitter_max_ns
                                .compare_exchange_weak(cur_j, jitter, o, o)
                                .is_err()
                        {
                            cur_j = cb_shared.diag_cb_jitter_max_ns.load(o);
                        }
                    }
                    c.set(Some(t0));
                });
                if cb_shared.diag_first_cb_frames.load(o) == 0 {
                    let _ = cb_shared
                        .diag_first_cb_frames
                        .compare_exchange(0, frames, o, o);
                }
                if used_ns > budget_ns / 2 {
                    cb_shared.diag_over_50.fetch_add(1, o);
                }
                if used_ns > (budget_ns * 8) / 10 {
                    cb_shared.diag_over_80.fetch_add(1, o);
                }
                if used_ns > budget_ns {
                    cb_shared.diag_over_100.fetch_add(1, o);
                    cb_shared.xruns_overrun.fetch_add(1, o);
                    cb_shared.xruns.fetch_add(1, o);
                }
            },
            move |_e| {
                let o = std::sync::atomic::Ordering::Relaxed;
                cb_shared2.xruns_backend.fetch_add(1, o);
                cb_shared2.xruns.fetch_add(1, o);
            },
            None,
        )
        .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;

    // Hilo auxiliar de diagnóstico (Fase 0): nunca el callback. Imprime cada 2 s.
    if std::env::var_os("LANZADERA_AUDIO_DIAG").is_some() {
        let d = shared.clone();
        std::thread::Builder::new()
            .name("audio-diag".into())
            .spawn(move || {
                use std::sync::atomic::Ordering::Relaxed;
                let mut last_count = 0u64;
                let mut last_sum = 0u64;
                let mut last_over = 0u64;
                let mut last_over50 = 0u64;
                let mut last_over80 = 0u64;
                let mut last_backend = 0u64;
                loop {
                    std::thread::sleep(std::time::Duration::from_secs(2));
                    let count = d.diag_cb_count.load(Relaxed);
                    let sum = d.diag_cb_time_sum_ns.load(Relaxed);
                    let over = d.xruns_overrun.load(Relaxed);
                    let backend = d.xruns_backend.load(Relaxed);
                    let over50 = d.diag_over_50.load(Relaxed);
                    let over80 = d.diag_over_80.load(Relaxed);
                    let dcount = count.saturating_sub(last_count);
                    let dsum = sum.saturating_sub(last_sum);
                    let avg_us = if dcount > 0 { (dsum / dcount) / 1000 } else { 0 };
                    let max_us = d.diag_cb_time_max_ns.load(Relaxed) / 1000;
                    let jitter_us = d.diag_cb_jitter_max_ns.load(Relaxed) / 1000;
                    let fmin = d.diag_cb_frames_min.load(Relaxed);
                    let fmax = d.diag_cb_frames_max.load(Relaxed);
                    let f1 = d.diag_first_cb_frames.load(Relaxed);
                    let sr = d.diag_sample_rate.load(Relaxed).max(1);
                    let budget_us = if fmax > 0 { (fmax as u64 * 1_000_000) / sr as u64 } else { 0 };
                    let over_d = over.saturating_sub(last_over);
                    let over50_d = over50.saturating_sub(last_over50);
                    let over80_d = over80.saturating_sub(last_over80);
                    let backend_d = backend.saturating_sub(last_backend);
                    println!(
                        "[diag] cb={dcount} frames={fmin}..{fmax} (1º={f1}) avg={avg_us}us max={max_us}us budget~{budget_us}us jitter_max={jitter_us}us >50%={over50_d} >80%={over80_d} >100%={over_d} xrun_backend={backend_d}",
                    );
                    last_count = count;
                    last_sum = sum;
                    last_over = over;
                    last_over50 = over50;
                    last_over80 = over80;
                    last_backend = backend;
                }
            })
            .ok();
    }

    #[cfg(feature = "lv2")]
    let lv2_gui_host = crate::lv2_gui::Lv2GuiHost::default();

    Ok(AudioHandle {
        stream: Some(stream),
        sample_rate,
        caja_loader: Some(caja_loader),
        #[cfg(feature = "clap")]
        instances,
        #[cfg(feature = "clap")]
        fx_instances,
        loaded,
        #[cfg(feature = "clap")]
        retire_rx,
        #[cfg(feature = "clap")]
        clap_embed: crate::clap_gui::EmbedHost::default(),
        #[cfg(feature = "lv2")]
        lv2_controls,
        #[cfg(feature = "lv2")]
        lv2_gui_host,
        #[cfg(feature = "vst3")]
        vst3_handles,
        #[cfg(feature = "vst3")]
        fx_vst3_handles,
        #[cfg(feature = "vst3")]
        vst3_gui: crate::vst3_slot::Vst3Gui::default(),
        in_stream: audio_in_stream,
        master_rec_writer: None,
        master_rec_path: String::new(),
    })
}

// ── Grabación cuantizada (RecQueued → Recording) ──────────────────────
// Latch de la puerta de captura. Hay una sola stream de audio por
// proceso, así que un estado global atómico basta y evita tocar el
// Renderer. Solo atomics: sin locks, sin reservas, sin I/O en el callback.
static REC_ARMED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static REC_REQ_PREV: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static REC_Q_BASE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static REC_PRE_ARMED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// ¿Toca capturar ya? Con `q_ticks == 0` (Immediate) captura al instante.
/// Si no, espera a entrar en un quantum nuevo del reloj global.
///
/// Se compara `now/q > base/q` en vez de `now % q == 0`: a 120 BPM el
/// reloj avanza ~3 ticks por bloque, así que un módulo exacto podría
/// saltarse la frontera y no abrir nunca la puerta.
#[inline]
fn rec_gate(recording: bool, playing: bool, q_ticks: u32, now_tick: u64) -> bool {
    use std::sync::atomic::Ordering::Relaxed;
    if !recording || !playing {
        REC_ARMED.store(false, Relaxed);
        REC_REQ_PREV.store(false, Relaxed);
        REC_PRE_ARMED.store(false, Relaxed);
        return false;
    }
    if !REC_REQ_PREV.swap(true, Relaxed) {
        REC_Q_BASE.store(now_tick, Relaxed);
        if q_ticks == 0 || REC_PRE_ARMED.swap(false, Relaxed) {
            REC_ARMED.store(true, Relaxed);
        }
    }
    if !REC_ARMED.load(Relaxed) {
        let q = q_ticks as u64;
        let base = REC_Q_BASE.load(Relaxed);
        // Que el reloj vuelva atrás (una escena reinició el transporte en 1.1) también es una
        // frontera: sin esto la puerta no se abriría hasta recuperar el tick anterior.
        if q > 0 && (now_tick / q > base / q || now_tick < base) {
            REC_ARMED.store(true, Relaxed);
        }
    }
    REC_ARMED.load(Relaxed)
}

/// Igual que `rec_gate` pero sin mutar: ¿abriría la puerta si el reloj estuviera en `now_tick`?
/// Se llama DESPUÉS de `rec_gate` en el mismo bloque (que ya fijó la base). Sirve para la
/// ventana de pre-roll de captura: las notas tocadas justo antes de la frontera se graban.
#[inline]
fn rec_gate_peek(q_ticks: u32, now_tick: u64) -> bool {
    use std::sync::atomic::Ordering::Relaxed;
    if REC_ARMED.load(Relaxed) {
        return true;
    }
    if !REC_REQ_PREV.load(Relaxed) {
        return false;
    }
    let q = q_ticks as u64;
    q > 0 && now_tick / q > REC_Q_BASE.load(Relaxed) / q
}

#[cfg(test)]
mod rec_duration_tests {
    use super::recorded_duration;

    #[test]
    fn sustain_puede_cruzar_el_borde_del_loop() {
        // Note-on en el tick 460, pedal suelto en el 20 de la vuelta siguiente.
        assert_eq!(recorded_duration(true, 480, 460, 20), 40);
        assert_eq!(recorded_duration(true, 480, 100, 300), 200);
    }

    #[test]
    fn grabacion_libre_no_envuelve() {
        assert_eq!(recorded_duration(false, 480, 100, 900), 800);
    }
}
