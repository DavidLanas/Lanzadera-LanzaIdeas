// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! SessionShared — equivalente a KitShared de Caja.
//! Fase 3: además de muestras, almacén de notas MIDI por slot (mismo patrón
//! ArcSwapOption: el audio lee con load_full, lock-free y sin alloc).
use std::collections::VecDeque;
use std::sync::atomic::{
    AtomicBool, AtomicI16, AtomicI8, AtomicU32, AtomicU64, AtomicU8, AtomicUsize, Ordering,
};
use std::sync::{Arc, Mutex};

use crate::caja_drums::{CajaSchedulerShared, CajaStore};
use crate::groove::GrooveModel;
use crate::groove_kit::GrooveKit;
use crate::midi::MidiNoteData;
use crate::modulation_rt::MidiCcBank;
use crate::param_queue::{ParamDevKind, ParamMsg, ParamQueue};
use crate::rec::RecRing;
use crate::rt::RtStore;
use arc_swap::ArcSwapOption;
use caja_core::kit::{ALL_LOCK, ALL_ROLL, NUM_PADS, P_SAMPLE};
use lanzadera_core::audio_state::SessionAudio;
use lanzadera_core::control::ControlCmd;
use lanzadera_core::modulation::ModCmd;
use lanzadera_core::remote::{DeviceRef, RemoteCmd, RemoteParamUpdate};
use lanzadera_core::{Clip, ClipState, SessionState, Spsc, TripleBuffer, MAX_SCENES, MAX_TRACKS};

/// Muestras decodificadas por el loader (interleaved, al rate del stream).
pub struct SampleData {
    pub sample_rate: u32,
    pub channels: u8,
    pub data: Vec<f32>,
    pub peaks: Vec<f32>,
}

/// Almacén por slot (track × escena) con publicación atómica.
pub struct SlotStore<T> {
    slots: [ArcSwapOption<T>; MAX_TRACKS * MAX_SCENES],
}

pub const MAX_ARRANGE_SAMPLES: usize = lanzadera_core::ARRANGER_MAX_CLIPS;

/// Muestras de arranger por `source_id`, publicadas atómicamente. Audio lee lock-free.
pub struct ArrangeSampleStore {
    slots: Vec<ArcSwapOption<SampleData>>,
}

impl ArrangeSampleStore {
    pub fn new() -> Self {
        ArrangeSampleStore {
            slots: (0..MAX_ARRANGE_SAMPLES)
                .map(|_| ArcSwapOption::from(None))
                .collect(),
        }
    }
    pub fn load(&self, source_id: u64) -> Option<Arc<SampleData>> {
        self.slots
            .get(source_id as usize)
            .and_then(|s| s.load_full())
    }
    pub fn store(&self, source_id: u64, v: Arc<SampleData>) {
        if let Some(slot) = self.slots.get(source_id as usize) {
            slot.store(Some(v));
        }
    }
    pub fn clear(&self, source_id: u64) {
        if let Some(slot) = self.slots.get(source_id as usize) {
            slot.store(None);
        }
    }
}

impl<T> SlotStore<T> {
    pub fn new() -> Self {
        SlotStore {
            slots: std::array::from_fn(|_| ArcSwapOption::from(None)),
        }
    }
    pub fn load(&self, t: usize, s: usize) -> Option<Arc<T>> {
        self.slots[t * MAX_SCENES + s].load_full()
    }
    pub fn store(&self, t: usize, s: usize, v: Arc<T>) {
        self.slots[t * MAX_SCENES + s].store(Some(v));
    }
    pub fn clear(&self, t: usize, s: usize) {
        self.slots[t * MAX_SCENES + s].store(None);
    }
}

pub type SampleStore = SlotStore<SampleData>;
pub type NoteStore = SlotStore<MidiNoteData>;

pub enum LoadStatus {
    Idle,
    Loading { track: u8, scene: u8 },
    Ready,
    Error(String),
}

/// Petición de carga: lleva String → Mutex<VecDeque> (solo UI y loader).
pub struct LoadRequest {
    pub track: usize,
    pub scene: usize,
    pub path: String,
}

pub struct SessionShared {
    pub state: Mutex<SessionState>,
    pub audio: TripleBuffer<SessionAudio>,
    /// Arranger snapshot RT, publicado con `ArcSwapOption` (sin locks en audio).
    pub arrangement_rt: crate::arrange_engine::ArrangementRtShared,
    pub samples: SampleStore,
    /// Muestras de arranger por `ClipSource.id`.
    pub arrange_samples: ArrangeSampleStore,
    pub notes: NoteStore,
    pub status: Mutex<LoadStatus>,
    /// Monotonic revision of state edits (UI-side dirty check without JSON).
    pub edit_rev: std::sync::atomic::AtomicU64,
    pub resync: AtomicBool,
    pub rescan: AtomicBool,
    pub ctrl_rx: Arc<Spsc>,
    pub trig_rx: Spsc,
    /// Notas en vivo (teclado) UI → audio: cola propia, independiente
    /// del transporte y de los triggers de clip.
    pub live_rx: Spsc,
    /// Pista armada publicada para los callbacks MIDI: permite enrutar notas
    /// en vivo directo al motor sin pasar por la UI. 0xFF = sin pista armada.
    pub live_track: AtomicU8,
    /// Serializa los productores de `live_rx` (UI + callbacks MIDI). El hilo
    /// de audio sigue consumiendo con `pop()`, sin locks ni esperas.
    live_push_lock: Mutex<()>,
    /// Notas grabadas: audio → UI (anillo POD lock-free).
    pub rec_rx: RecRing,
    /// Launcher → arranger capture ring.
    pub capture_rx: crate::capture::CaptureRing,
    /// `true` mientras "Capturar launcher" está activo.
    pub arranger_capture: AtomicBool,
    /// clip id activo por pista/escena para cerrar CaptureStop.
    pub active_capture: [AtomicU64; lanzadera_core::MAX_TRACKS * lanzadera_core::MAX_SCENES],
    /// Línea de tiempo continua del arrange (publicada por el hilo de audio cada bloque).
    pub capture_tick: AtomicU64,
    /// Si true, la grabación de automatización durante captura escribe en ClipSource (clip) en vez de pista.
    pub write_clip_automation: AtomicBool,
    /// CC MIDI entrante: escrito por los callbacks midir, leído por el hilo de
    /// audio sin locks. Alimenta las fuentes de modulación `Midi`.
    pub midi_cc_bank: MidiCcBank,
    pub rt: Arc<RtStore>,
    /// Transporte global actual en ticks enteros (PPQ=480), publicado por el hilo de audio para UI/arranger.
    pub transport_ticks: AtomicU64,
    /// Localización pendiente del transporte: 0 = ninguna, si no `tick + 1`.
    /// Se escribe desde la UI (clic/arrastre en el ruler) y la consume el hilo
    /// de audio sin locks; permite saltar a cualquier compás sin límite de 14 bits.
    pub seek_req: AtomicU64,
    /// Última revisión de Groove Machine volcada al banco global de `SessionState`.
    groove_bank_rev: AtomicU64,
    /// 0=Launcher 1=Arranger; UI sincroniza, controladores leen.
    pub view_mode: AtomicU8,
    /// Banco/modo de pads del controlador (para notificaciones UI).
    pub ctrl_pads_bank: AtomicU8,
    pub ctrl_scene_bank: AtomicU8,
    pub load_queue: Arc<Mutex<VecDeque<LoadRequest>>>,
    /// Comandos estructurales de remote controls/macros (no RT).
    pub remote_queue: Mutex<VecDeque<RemoteCmd>>,
    /// Comandos estructurales de modulación (no RT).
    pub mod_queue: Mutex<VecDeque<ModCmd>>,
    /// Cambios de parámetros por ID nativo hacia el callback de audio.
    pub param_rx: ParamQueue,
    /// MIDI learn armado: (track, device, page, slot). El siguiente DeviceParam lo captura.
    pub remote_learn: Mutex<Option<(usize, DeviceRef, usize, usize)>>,
    pub loader_stop: AtomicBool,
    /// La UI pide reiniciar el stream (cambio de plugins CLAP).
    pub audio_restart: AtomicBool,
    /// Estado de reproducción que el motor de audio saliente deja al destruirse.
    pub playback_snap: Mutex<Option<crate::clip_engine::PlaybackSnapshot>>,
    /// El próximo arranque de audio debe reanudar la reproducción (reinicio por plugins/pistas).
    pub restore_playback: AtomicBool,
    /// Pista eliminada justo antes del reinicio (`usize::MAX` = ninguna): reajusta el snapshot.
    pub restore_removed_track: std::sync::atomic::AtomicUsize,
    /// Motor de patrones de Caja: calendario + step publicado.
    pub caja_sched: Arc<CajaSchedulerShared>,
    /// Almacén de muestras de Groove Machine. Compartido con el loader y la
    /// UI: `cur_idx` dice qué muestra sonó y `pin_idx` cuál está fijada.
    pub caja_store: Arc<CajaStore>,
    /// Sampler nativo Rhodes: mapas por pista, progreso y última carpeta.
    pub sampler: Arc<crate::native_sampler::SamplerHub>,
    /// Groove Machine visible → MK3 cambia de comportamiento
    pub groove_machine_visible: AtomicBool,
    /// Canales del dispositivo de entrada abierto (0 = sin entrada). Lo publica el audio.
    pub input_channels: AtomicU8,
    /// 0=Pad 1=Step 2=Mixer 3=Browser (sincronizado desde UI)
    pub groove_sub_mode: AtomicU8,
    /// Vista del groove persistida en la sesión: 0=Piano Roll, 1=Rack.
    pub groove_view: AtomicU8,
    /// Compás visible persistido en la sesión.
    pub groove_bar: AtomicUsize,
    /// Página visible persistida en la sesión (Piano Roll).
    pub groove_page: AtomicUsize,
    /// Estado de seguimiento del playhead para el Groove Machine.
    pub groove_follow_playhead: AtomicBool,
    /// Bitmask de botones del MK3 físicamente pulsados (bit = cc - 20).
    /// Lo escribe el controller thread; lo lee el LED thread para el flash.
    pub mk3_buttons: AtomicU64,
    /// Flags varios del MK3: bit0=fixed_vel bit1=vol_encoder bit2=swing bit3=tempo_enc
    pub mk3_flags: AtomicU8,
    /// Petición de cambio de pestaña desde el hardware: 255=ninguna, 0=Pad 1=Step 2=Mixer 3=Samples
    pub mk3_mode_req: AtomicU8,
    /// Mensaje de notificación popup solicitado por controlador/engine (UI lo consume).
    pub ui_popup: Mutex<Option<String>>,
    /// Visibilidad de ventanas: bit0=clip bit1=groove bit2=inspector bit3=browser bit4=mixer
    pub window_flags: AtomicU8,
    /// Petición de toggle de ventana desde el hardware: 255=ninguna,
    /// 0=ClipLaunch 1=GrooveMachine 2=Inspector 3=Browser 4=Mixer
    pub mk3_win_req: AtomicU8,
    /// Toggle pestaña Mixer/DEVICE desde hardware (KeyLab Shift+◄).
    pub mixer_device_tab_toggle: AtomicBool,
    /// Toggle GUI nativa del plugin activo desde hardware (KeyLab Shift+►).
    pub plugin_gui_toggle: AtomicBool,
    /// Celda/pad de Groove Machine seleccionado (0..24), compartido UI ↔ MK3.
    pub groove_sel_pad: AtomicU8,
    /// Modo del encoder tras SWING: 0=NAV 1=Shuffle 2=Accent 3=Human 4=Density
    pub mk3_swing_mode: AtomicU8,
    /// Petición de compás: 255=ninguna 0=anterior 1=siguiente
    pub mk3_bar_req: AtomicU8,
    /// Frase para generar patrón (ERASE). La escribe la UI, la lee el MK3.
    pub groove_phrase: Arc<Mutex<String>>,
    /// Modo EVENT: los 16 pads son los pasos de la celda seleccionada.
    pub mk3_event_mode: AtomicBool,
    /// Modo Seguir/Editar de la vista Groove, reflejado en el LED EVENTS.
    pub mk3_follow_playhead: AtomicBool,
    /// Modo PATTERN: los 16 pads son slots del rack.
    pub mk3_pattern_mode: AtomicBool,
    /// CHORDS activo. Capa estable e independiente del sub-modo de pestaña:
    /// la escribe solo la UI, una vez por frame, para que los LEDs no pestañeen.
    pub mk3_chords_mode: AtomicBool,
    /// Destino del ENCODER en CHORDS: 255 = navegar celdas,
    /// 1 = Pitch, 2 = Decay, 3 = Filtro. Se asigna aunque el parámetro esté
    /// bloqueado: el lock detiene el dado, no la edición manual.
    pub mk3_chords_param: AtomicU8,
    /// FX PAD seleccionado en MK3: 0=PITCH, 1=MOD, 2=PERFORM.
    pub mk3_pad_fx: AtomicU8,
    /// Modo temporal de presets rápidos del MK3; no cambia el modo PATTERN.
    pub mk3_preset_mode: AtomicBool,
    /// Bits 0..7: cargas de slots rápidos pendientes desde el MK3.
    pub mk3_preset_load_req: AtomicU8,
    /// Bits 0..7: guardados de slots rápidos pendientes desde el MK3.
    pub mk3_preset_save_req: AtomicU8,
    /// Paso pedido en modo EVENT: 255=ninguno, 0..15=pad.
    pub mk3_step_req: AtomicU8,
    /// Pieza (no pad) seleccionada, publicada por la UI para los LEDs.
    pub groove_sel_piece: AtomicU8,
    /// Bitmask de slots del rack con contenido (32 bits).
    pub groove_rack_bits: AtomicU32,
    /// Slot activo del rack (0..31).
    pub groove_active_pat: AtomicU8,
    /// Pad mantenido en modo EVENT (255 = ninguno).
    pub mk3_held_pad: AtomicU8,
    /// Delta de velocidad pedido por pad+ENCODER (0 = nada).
    pub mk3_vel_req: AtomicI8,
    /// Pasos de la celda elegida en el compás visible: bits 0-15 on, 16-31 ghost.
    pub gm_step_bits: AtomicU32,
    /// Pasos EVENT con velocidad reducida y no ghost (bits 0..15).
    pub gm_step_soft_bits: AtomicU32,
    /// Piezas que suenan en el paso actual (bits 0-24) → ritmo en modo PAD.
    pub gm_hit_bits: AtomicU32,
    /// Paso del playhead dentro del compás (0-15, 255 = parado).
    pub gm_playhead: AtomicU8,
    // ── REC global: captura de la mezcla estéreo en vivo a un .wav ──
    /// La UI pide empezar; el callback de audio abre el archivo.
    pub master_rec_start: AtomicBool,
    /// La UI pide cerrar y finalizar el WAV.
    pub master_rec_stop: AtomicBool,
    /// El callback confirma que está escribiendo.
    pub master_rec_active: AtomicBool,
    /// Muestras estéreo escritas (para el tiempo transcurrido en la UI).
    pub master_rec_frames: AtomicU64,
    /// Carga DSP RT (0..1000 = 0.0..100.0%).
    pub dsp_load_permille: AtomicU32,
    /// Contador de xruns/underruns detectados (suma: overrun + backend).
    pub xruns: AtomicU64,
    /// Callbacks cuyo tiempo superó su propio presupuesto (callback tardío).
    pub xruns_overrun: AtomicU64,
    /// Errores/xruns reportados por el backend (p. ej. JACK xrun callback).
    pub xruns_backend: AtomicU64,
    // --- Diagnóstico de audio (Fase 0, solo lectura; escritos con Relaxed) ---
    pub diag_cb_count: AtomicU64,
    pub diag_cb_frames_min: AtomicU32,
    pub diag_cb_frames_max: AtomicU32,
    pub diag_cb_time_sum_ns: AtomicU64,
    pub diag_cb_time_max_ns: AtomicU64,
    pub diag_cb_jitter_max_ns: AtomicU64,
    /// Inicio del último callback (ns desde DIAG_BASE). Solo diagnóstico.
    pub diag_last_cb_start_ns: AtomicU64,
    pub diag_over_50: AtomicU64,
    pub diag_over_80: AtomicU64,
    pub diag_over_100: AtomicU64,
    /// Frames del primer callback (= quantum real observado).
    pub diag_first_cb_frames: AtomicU32,
    /// Tasa real del stream activo.
    pub diag_sample_rate: AtomicU32,
    /// 1 si la entrada de audio está activa.
    pub diag_input_active: AtomicBool,
    /// Host real (p. ej. "JACK", "ALSA/default"). Solo lo escribe el hilo de arranque.
    pub diag_host: Mutex<String>,
    /// Nombre del dispositivo real. Solo lo escribe el hilo de arranque.
    pub diag_device: Mutex<String>,
    /// Latencia reportada por pista (samples), para PDC/diagnóstico.
    pub track_latency_samples: [AtomicU32; MAX_TRACKS],
    /// Compensación global aplicada (samples, max de latencias reportadas).
    pub pdc_samples: AtomicU32,
    /// PDC realmente aplicado por el engine actual (delay lines).
    pub pdc_applied_samples: AtomicU32,
    /// Fuente sidechain por pista (para primer FX de cadena). 255 = none.
    pub track_fx_sidechain_source: [AtomicU8; MAX_TRACKS],
    /// Último intento de SC falló (plugin no aceptó puerto SC / proceso falló).
    pub track_fx_sidechain_error: [AtomicBool; MAX_TRACKS],
    /// El primer FX CLAP anuncia audio_ports (detección conservadora de soporte SC).
    pub track_fx_sidechain_supported: [AtomicBool; MAX_TRACKS],
    /// UI pide snapshot inmediato de undo antes de una edición batch.
    pub history_push_req: AtomicBool,
    /// Última versión de arrange vista por `edit`: al cambiar, los source_id de
    /// audio (por versión, pueden repetirse) se recargan en `arrange_samples`.
    arrange_active_seen: AtomicUsize,
    /// Ring buffer SPSC para master rec (i16 interleaved stereo).
    pub master_rec_rb: MasterRecRing,
    /// Undo/redo global (snapshots de SessionState).
    pub undo_stack: Mutex<Vec<SessionState>>,
    pub redo_stack: Mutex<Vec<SessionState>>,
    /// Ruta de destino que escribe la UI antes de pedir start.
    pub master_rec_path: Mutex<String>,
    /// Último mensaje del grabador (errores / confirmación) para la UI.
    pub master_rec_info: Mutex<String>,
    /// Motor completo de Groove Machine (Session de caja-core).
    pub groove: Arc<GrooveModel>,
    pub kit: Arc<GrooveKit>,
}

/// Ring buffer SPSC para master rec (i16 interleaved stereo).
pub struct MasterRecRing {
    buf: Box<[std::sync::atomic::AtomicI16]>,
    cap: usize,
    head: AtomicUsize,
    tail: AtomicUsize,
}
impl MasterRecRing {
    pub fn new(cap: usize) -> Self {
        let cap = cap.max(2);
        let mut v = Vec::with_capacity(cap);
        for _ in 0..cap {
            v.push(std::sync::atomic::AtomicI16::new(0));
        }
        Self {
            buf: v.into_boxed_slice(),
            cap,
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
        }
    }
    pub fn clear(&self) {
        self.tail
            .store(self.head.load(Ordering::Relaxed), Ordering::Relaxed);
    }
    pub fn push(&self, v: i16) -> bool {
        let h = self.head.load(Ordering::Relaxed);
        let n = h.wrapping_add(1) % self.cap;
        if n == self.tail.load(Ordering::Acquire) {
            return false;
        }
        self.buf[h].store(v, Ordering::Relaxed);
        self.head.store(n, Ordering::Release);
        true
    }
    pub fn pop(&self) -> Option<i16> {
        let t = self.tail.load(Ordering::Relaxed);
        if t == self.head.load(Ordering::Acquire) {
            return None;
        }
        let v = self.buf[t].load(Ordering::Relaxed);
        self.tail.store((t + 1) % self.cap, Ordering::Release);
        Some(v)
    }
}

/// JSON del patrón de Groove tal como queda al arrancar (para «Nuevo proyecto»).
static GROOVE_DEFAULT_JSON: std::sync::OnceLock<String> = std::sync::OnceLock::new();

impl SessionShared {
    pub fn new() -> Arc<Self> {
        let state = SessionState::default();
        let initial_live_track = state.armed_track().map(|x| x as u8).unwrap_or(u8::MAX);
        let audio = TripleBuffer::new(|| SessionAudio::from_state(&state));
        let groove_kit = GrooveKit::new();
        let groove_sched = Arc::new(CajaSchedulerShared::default());
        let groove_model = Arc::new(GrooveModel::new(groove_sched.clone()));
        // Patrón inicial del Groove: lo usa «Archivo → Nuevo» para volver a empezar limpio.
        let _ = GROOVE_DEFAULT_JSON.set(groove_model.to_json());
        let sampler = crate::native_sampler::SamplerHub::new();
        Arc::new(SessionShared {
            state: Mutex::new(state),
            audio,
            arrangement_rt: ArcSwapOption::from(None),
            samples: SampleStore::new(),
            arrange_samples: ArrangeSampleStore::new(),
            notes: NoteStore::new(),
            status: Mutex::new(LoadStatus::Idle),
            edit_rev: std::sync::atomic::AtomicU64::new(0),
            resync: AtomicBool::new(false),
            rescan: AtomicBool::new(false),
            ctrl_rx: Arc::new(Spsc::default()),
            trig_rx: Spsc::default(),
            live_rx: Spsc::default(),
            live_track: AtomicU8::new(initial_live_track),
            live_push_lock: Mutex::new(()),
            rec_rx: RecRing::new(),
            capture_rx: crate::capture::CaptureRing::new(),
            arranger_capture: AtomicBool::new(false),
            active_capture: std::array::from_fn(|_| AtomicU64::new(0)),
            capture_tick: AtomicU64::new(0),
            write_clip_automation: AtomicBool::new(false),
            midi_cc_bank: MidiCcBank::default(),
            rt: Arc::new(RtStore::new()),
            transport_ticks: AtomicU64::new(0),
            seek_req: AtomicU64::new(0),
            groove_bank_rev: AtomicU64::new(0),
            view_mode: AtomicU8::new(0),
            ctrl_pads_bank: AtomicU8::new(0),
            ctrl_scene_bank: AtomicU8::new(0),
            load_queue: Arc::new(Mutex::new(VecDeque::new())),
            remote_queue: Mutex::new(VecDeque::new()),
            mod_queue: Mutex::new(VecDeque::new()),
            param_rx: ParamQueue::default(),
            remote_learn: Mutex::new(None),
            loader_stop: AtomicBool::new(false),
            audio_restart: AtomicBool::new(false),
            playback_snap: Mutex::new(None),
            restore_playback: AtomicBool::new(false),
            restore_removed_track: std::sync::atomic::AtomicUsize::new(usize::MAX),
            caja_sched: groove_sched.clone(),
            caja_store: Arc::new(CajaStore::new()),
            sampler,
            groove: groove_model,
            kit: groove_kit,
            groove_machine_visible: AtomicBool::new(false),
            input_channels: AtomicU8::new(0),
            groove_sub_mode: AtomicU8::new(0),
            groove_view: AtomicU8::new(0),
            groove_bar: AtomicUsize::new(0),
            groove_page: AtomicUsize::new(0),
            groove_follow_playhead: AtomicBool::new(true),
            mk3_buttons: AtomicU64::new(0),
            mk3_flags: AtomicU8::new(0),
            mk3_mode_req: AtomicU8::new(255),
            ui_popup: Mutex::new(None),
            window_flags: AtomicU8::new(0b00101),
            mk3_win_req: AtomicU8::new(255),
            mixer_device_tab_toggle: AtomicBool::new(false),
            plugin_gui_toggle: AtomicBool::new(false),
            groove_sel_pad: AtomicU8::new(0),
            mk3_swing_mode: AtomicU8::new(0),
            mk3_bar_req: AtomicU8::new(255),
            groove_phrase: Arc::new(Mutex::new(String::new())),
            mk3_event_mode: AtomicBool::new(false),
            mk3_follow_playhead: AtomicBool::new(true),
            mk3_pattern_mode: AtomicBool::new(false),
            mk3_chords_mode: AtomicBool::new(false),
            mk3_chords_param: AtomicU8::new(255),
            mk3_pad_fx: AtomicU8::new(0),
            mk3_preset_mode: AtomicBool::new(false),
            mk3_preset_load_req: AtomicU8::new(0),
            mk3_preset_save_req: AtomicU8::new(0),
            mk3_step_req: AtomicU8::new(255),
            groove_sel_piece: AtomicU8::new(0),
            groove_rack_bits: AtomicU32::new(0),
            groove_active_pat: AtomicU8::new(0),
            mk3_held_pad: AtomicU8::new(255),
            mk3_vel_req: AtomicI8::new(0),
            gm_step_bits: AtomicU32::new(0),
            gm_step_soft_bits: AtomicU32::new(0),
            gm_hit_bits: AtomicU32::new(0),
            gm_playhead: AtomicU8::new(255),
            master_rec_start: AtomicBool::new(false),
            master_rec_stop: AtomicBool::new(false),
            master_rec_active: AtomicBool::new(false),
            master_rec_frames: AtomicU64::new(0),
            dsp_load_permille: AtomicU32::new(0),
            xruns: AtomicU64::new(0),
            xruns_overrun: AtomicU64::new(0),
            xruns_backend: AtomicU64::new(0),
            diag_cb_count: AtomicU64::new(0),
            diag_cb_frames_min: AtomicU32::new(u32::MAX),
            diag_cb_frames_max: AtomicU32::new(0),
            diag_cb_time_sum_ns: AtomicU64::new(0),
            diag_cb_time_max_ns: AtomicU64::new(0),
            diag_cb_jitter_max_ns: AtomicU64::new(0),
            diag_last_cb_start_ns: AtomicU64::new(0),
            diag_over_50: AtomicU64::new(0),
            diag_over_80: AtomicU64::new(0),
            diag_over_100: AtomicU64::new(0),
            diag_first_cb_frames: AtomicU32::new(0),
            diag_sample_rate: AtomicU32::new(0),
            diag_input_active: AtomicBool::new(false),
            diag_host: Mutex::new(String::new()),
            diag_device: Mutex::new(String::new()),
            track_latency_samples: std::array::from_fn(|_| AtomicU32::new(0)),
            pdc_samples: AtomicU32::new(0),
            pdc_applied_samples: AtomicU32::new(0),
            track_fx_sidechain_source: std::array::from_fn(|_| AtomicU8::new(255)),
            track_fx_sidechain_error: std::array::from_fn(|_| AtomicBool::new(false)),
            track_fx_sidechain_supported: std::array::from_fn(|_| AtomicBool::new(false)),
            history_push_req: AtomicBool::new(false),
            arrange_active_seen: AtomicUsize::new(0),
            master_rec_rb: MasterRecRing::new(48000 * 2 * 60),
            undo_stack: Mutex::new(Vec::new()),
            redo_stack: Mutex::new(Vec::new()),
            master_rec_path: Mutex::new(String::new()),
            master_rec_info: Mutex::new(String::new()),
        })
    }

    /// Toggle ARM on the special `Groove` row; creates a normal `Instrument`, never `TrackKind::Groove`.
    pub fn toggle_groove_arm(&self) {
        self.edit(|st| {
            if let Some(track) = st
                .tracks
                .iter_mut()
                .find(|t| t.name.eq_ignore_ascii_case("Groove"))
            {
                track.arm = !track.arm;
            } else {
                let mut track = lanzadera_core::Track::default();
                track.name = "Groove".into();
                track.kind = lanzadera_core::TrackKind::Instrument;
                track.color = [240, 170, 60];
                track.arm = true;
                let _ = st.push_track(track);
            }
        });
    }

    pub fn edit<R>(&self, f: impl FnOnce(&mut SessionState) -> R) -> R {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let r = f(&mut s);
        // Versiones de arrange: si cambió la activa, sus muestras de audio deben
        // recargarse (los source_id son por versión y pueden colisionar). Se vacía
        // ANTES de publicar el nuevo `ArrangementRt`: para el hilo de audio es
        // preferible silencio momentáneo que oír el sample de otra versión.
        let arrange_reload: Option<Vec<(u64, String)>> = {
            let active = s.active_arrangement;
            let prev = self.arrange_active_seen.swap(active, Ordering::Relaxed);
            if prev != active {
                for sid in 0..MAX_ARRANGE_SAMPLES {
                    self.arrange_samples.clear(sid as u64);
                }
                Some(
                    s.arrangement
                        .sources
                        .iter()
                        .filter_map(|src| match &src.kind {
                            lanzadera_core::ClipSourceKind::Audio { path, .. } => {
                                Some((src.id, path.clone()))
                            }
                            _ => None,
                        })
                        .collect(),
                )
            } else {
                None
            }
        };
        // Pista armada para los callbacks MIDI (notas en vivo sin pasar por la UI).
        self.live_track.store(
            s.armed_track().map(|x| x as u8).unwrap_or(u8::MAX),
            Ordering::Relaxed,
        );
        // GM4: publicar calendario Caja por ranura (UI-side; ArcSwap no lock).
        self.caja_sched.publish_slot_schedules(&s);
        let mut snapshot = SessionAudio::from_state(&s);
        // Alinear quantize del launcher al ciclo de Groove Machine cuando está activo.
        if self.caja_sched.enabled.load(Ordering::Relaxed) {
            let sch = self.caja_sched.schedule.load_full();
            snapshot.groove_loop_ticks = sch.loop_ticks;
        } else {
            snapshot.groove_loop_ticks = 0;
        }
        self.audio.publish(|a| *a = snapshot);
        // Sincroniza mapas del sampler nativo (solo pide carga si cambió carpeta/pista).
        self.sampler.sync_tracks(&s);
        let rev = self.transport_ticks.load(Ordering::Relaxed).wrapping_add(1);
        self.arrangement_rt.store(Some(Arc::new(
            crate::arrange_engine::ArrangementRt::from_state(&s, rev),
        )));
        // El JSON de proyecto se construye solo al guardar (`save_project`), no
        // aquí. Antes se serializaba el estado completo en cada edición y, con el
        // banco global de Groove (32 patrones × 3200 celdas), eso eran ~7 MB y
        // ~240 ms por pulsación/ventana/escena, bloqueando la UI y generando
        // basura.
        self.resync.store(true, Ordering::Relaxed);
        self.edit_rev
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if let Some(loads) = arrange_reload {
            for (sid, p) in loads {
                self.request_arrange_load(sid, p);
            }
        }
        r
    }

    /// Edita estado y guarda snapshot para undo.
    pub fn edit_undoable<R>(&self, f: impl FnOnce(&mut SessionState) -> R) -> R {
        let before = { self.state.lock().unwrap_or_else(|e| e.into_inner()).clone() };
        let r = self.edit(f);
        {
            let mut undo = self.undo_stack.lock().unwrap_or_else(|e| e.into_inner());
            undo.push(before);
            if undo.len() > 50 {
                let drop = undo.len() - 50;
                undo.drain(0..drop);
            }
        }
        if let Ok(mut redo) = self.redo_stack.lock() {
            redo.clear();
        }
        r
    }

    pub fn undo(&self) -> bool {
        let prev = {
            let mut undo = self.undo_stack.lock().unwrap_or_else(|e| e.into_inner());
            undo.pop()
        };
        let Some(prev) = prev else {
            return false;
        };
        let current = { self.state.lock().unwrap_or_else(|e| e.into_inner()).clone() };
        if let Ok(mut redo) = self.redo_stack.lock() {
            redo.push(current);
            if redo.len() > 50 {
                let drop = redo.len() - 50;
                redo.drain(0..drop);
            }
        }
        self.edit(|st| *st = prev);
        // La llamada a edit() apiló? no, usamos edit() normal; quitamos el push extra.
        // (edit no apila por sí mismo)
        true
    }

    pub fn redo(&self) -> bool {
        let next = {
            let mut redo = self.redo_stack.lock().unwrap_or_else(|e| e.into_inner());
            redo.pop()
        };
        let Some(next) = next else {
            return false;
        };
        let current = { self.state.lock().unwrap_or_else(|e| e.into_inner()).clone() };
        if let Ok(mut undo) = self.undo_stack.lock() {
            undo.push(current);
            if undo.len() > 50 {
                let drop = undo.len() - 50;
                undo.drain(0..drop);
            }
        }
        self.edit(|st| *st = next);
        true
    }

    /// Revisión barata de cambios de estado. La usa el historial de deshacer y
    /// el indicador de «cambios sin guardar» para no serializar el proyecto
    /// entero en cada fotograma.
    pub fn edit_rev(&self) -> u64 {
        self.edit_rev.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Encola una petición de carga de slot desde el controlador.
    pub fn request_mk3_preset_load(&self, slot: usize) {
        if slot < 8 {
            self.mk3_preset_load_req
                .fetch_or(1u8 << slot, Ordering::Relaxed);
        }
    }

    /// Encola una petición de guardado de slot desde el controlador.
    pub fn request_mk3_preset_save(&self, slot: usize) {
        if slot < 8 {
            self.mk3_preset_save_req
                .fetch_or(1u8 << slot, Ordering::Relaxed);
        }
    }

    /// Consume las peticiones pendientes. Devuelve (cargas, guardados).
    pub fn take_mk3_preset_requests(&self) -> (u8, u8) {
        let loads = self.mk3_preset_load_req.swap(0, Ordering::Relaxed);
        let saves = self.mk3_preset_save_req.swap(0, Ordering::Relaxed);
        (loads, saves)
    }

    /// Publica las notas MIDI de un slot al hilo de audio (ordenadas por tick).
    /// La llama la UI tras editar el PianoRoll, crear un clip o cargar proyecto.
    pub fn sync_midi(&self, t: usize, s: usize) {
        let notes = {
            let st = self.state.lock().unwrap();
            st.tracks
                .get(t)
                .and_then(|tr| tr.clips.get(s))
                .and_then(|c| c.as_ref())
                .map(|c| c.midi_notes.clone())
                .unwrap_or_default()
        };
        if notes.is_empty() {
            self.notes.clear(t, s);
            return;
        }
        let mut sorted = notes;
        sorted.sort_by_key(|n| n.tick_start);
        self.notes
            .store(t, s, Arc::new(MidiNoteData { notes: sorted }));
    }

    pub fn arm_remote_midi_learn(&self, track: usize, device: DeviceRef, page: usize, slot: usize) {
        if let Ok(mut l) = self.remote_learn.lock() {
            *l = Some((track, device, page, slot));
        }
    }

    pub fn cancel_remote_midi_learn(&self) {
        if let Ok(mut l) = self.remote_learn.lock() {
            *l = None;
        }
    }

    pub fn remote_midi_learn_armed(&self) -> Option<(usize, DeviceRef, usize, usize)> {
        self.remote_learn.lock().ok().and_then(|l| *l)
    }

    /// Devuelve y consume el último CC físico recibido, para las fuentes `Midi`.
    pub fn take_last_midi_cc(&self) -> Option<(u8, u8)> {
        self.midi_cc_bank.take_last()
    }

    /// Selecciona un patrón de Groove Machine desde UI/controlador. Sincroniza
    /// antes el reloj de grabación para que el cambio de patrón caiga en el
    /// tick real y no en el último `apply_control`.
    pub fn select_groove_pattern(&self, idx: usize) {
        self.groove
            .set_recording_tick(self.transport_ticks.load(Ordering::Relaxed));
        self.groove.select_pattern(idx);
    }

    /// Vuelca los cambios de Groove Machine al banco global de `SessionState`
    /// y republica los calendarios por ranura. Sin esto, editar un patrón no
    /// actualizaría los clips que lo comparten. Llamar una vez por frame
    /// (solo hace trabajo cuando `GrooveModel::rev` cambió).
    pub fn sync_groove_bank(&self) {
        let rev = self.groove.rev();
        if rev == self.groove_bank_rev.load(Ordering::Relaxed) {
            return;
        }
        let mut bank = self
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .groove_pattern_bank
            .clone();
        self.groove.sync_bank(&mut bank);
        self.edit(|st| st.groove_pattern_bank = bank);
        self.groove_bank_rev.store(rev, Ordering::Relaxed);
    }

    /// Pista armada actual (0xFF = ninguna). Pensado para callbacks MIDI:
    /// se publica en cada `edit()` y se lee sin locks.
    pub fn live_armed_track(&self) -> u8 {
        self.live_track.load(Ordering::Relaxed)
    }

    /// Encola un comando de interpretación en vivo (notas, pads, pitch bend,
    /// sustain) hacia el hilo de audio, sin pasar por la UI. Seguro desde
    /// varios hilos: los productores se serializan con un mutex corto y el
    /// hilo de audio sigue consumiendo con `pop()` (sin locks).
    pub fn push_live(&self, cmd: ControlCmd) {
        let _g = self.live_push_lock.lock().unwrap_or_else(|e| e.into_inner());
        let _ = self.live_rx.push(cmd.encode());
    }

    pub fn apply_control(&self, cmd: ControlCmd) {
        // GM4/GM6 Groove-arm recording: same `ControlCmd::Record`, no new
        // `ClipState` or editor. The start/stop is derived AFTER the core
        // reducer, because `LaunchScene`/`CreateClip` can begin recording
        // internally through `record_on_armed_empty_slot`.
        let groove_fx_target = match cmd {
            ControlCmd::SetGrooveMasterVol { value } => {
                Some((lanzadera_core::AutomationTarget::GrooveMaster, value))
            }
            ControlCmd::SetGrooveFxPitch { value } => {
                Some((lanzadera_core::AutomationTarget::GrooveFxPitch, value))
            }
            ControlCmd::SetGrooveFxFilter { value } => {
                Some((lanzadera_core::AutomationTarget::GrooveFxFilter, value))
            }
            ControlCmd::SetGrooveFxPerform { value } => {
                Some((lanzadera_core::AutomationTarget::GrooveFxPerform, value))
            }
            _ => None,
        };
        let groove_tick = self.transport_ticks.load(Ordering::Relaxed);
        self.groove.set_recording_tick(groove_tick);
        if let Some((target, value)) = groove_fx_target {
            self.groove.record_fx(target, value, groove_tick);
        }
        let (resolved, remote_updates) = self.edit(|s| {
            let r = s.resolve_cmd(cmd);
            let mut updates = Vec::new();
            if let ControlCmd::RemotePageDelta { delta } = r {
                let track = s.selected_track.min(s.tracks.len().saturating_sub(1));
                if let Some(tr) = s.tracks.get_mut(track) {
                    tr.sync_remote_controls();
                    let device = tr
                        .remote_controls
                        .active_device
                        .or_else(|| tr.remote_controls.containers.first().map(|c| c.device));
                    if let Some(device) = device {
                        let page_count = tr
                            .remote_controls
                            .container_ref(device)
                            .map(|c| c.pages.len())
                            .unwrap_or(0);
                        let cur = tr
                            .remote_controls
                            .container_ref(device)
                            .map(|c| c.active_page)
                            .unwrap_or(0);
                        if page_count > 0 {
                            let next = ((cur as i32 + delta as i32).rem_euclid(page_count as i32))
                                as usize;
                            updates.extend(s.apply_remote_cmd(
                                lanzadera_core::remote::RemoteCmd::SetActivePage {
                                    track,
                                    device,
                                    page: next,
                                },
                            ));
                        }
                    }
                }
                return (r, updates);
            }
            // MIDI learn: el siguiente DeviceParam captura el binding.
            if let ControlCmd::DeviceParam { param, .. } = r {
                let armed = self.remote_learn.lock().ok().and_then(|mut l| l.take());
                if let Some((track, device, page, slot)) = armed {
                    let binding = lanzadera_core::remote::MidiLearnBinding {
                        channel: None,
                        cc: param,
                    };
                    updates.extend(s.apply_remote_cmd(RemoteCmd::SetMidiBinding {
                        track,
                        device,
                        page,
                        slot,
                        binding: Some(binding),
                    }));
                    s.apply_control(r); // mantiene sombra device_params por compat
                    return (r, updates);
                }
                // Auto-map knobs físicos 0..7 a macros de la página activa del device activo.
                if (param as usize) < lanzadera_core::remote::REMOTE_SLOTS_PER_PAGE {
                    let track = s.selected_track.min(s.tracks.len().saturating_sub(1));
                    if let Some(tr) = s.tracks.get_mut(track) {
                        tr.sync_remote_controls();
                        let device = tr
                            .remote_controls
                            .active_device
                            .or_else(|| tr.remote_controls.containers.first().map(|c| c.device));
                        if let Some(device) = device {
                            let page = tr
                                .remote_controls
                                .container_ref(device)
                                .map(|c| c.active_page)
                                .unwrap_or(0);
                            updates.extend(s.apply_remote_cmd(RemoteCmd::SetMacroValue {
                                track,
                                device,
                                page,
                                slot: param as usize,
                                value: match r {
                                    ControlCmd::DeviceParam { value, .. } => value,
                                    _ => 0.0,
                                },
                            }));
                        }
                    }
                }
            }
            if matches!(r, ControlCmd::ToggleArranger) {
                let cur = self.view_mode.load(Ordering::Relaxed);
                self.view_mode
                    .store(if cur == 0 { 1 } else { 0 }, Ordering::Relaxed);
            }
            s.apply_control(r);
            let tick = self.transport_ticks.load(Ordering::Relaxed);
            record_automation(self, s, r, tick);
            (r, updates)
        });
        // Derive Groove-arm recording from the real clip state the core just
        // produced. `LaunchScene`/`CreateClip` start recording inside the
        // reducer via `record_on_armed_empty_slot`, so the command alone is not
        // enough. Checking after `edit` also fixes the reverse: `StopAll`,
        // `StopClip` or launching another clip end recording even when the
        // command was not `Record`.
        self.sync_groove_recording(groove_tick);
        for u in remote_updates {
            self.queue_plugin_param_by_id(u);
        }
        // M8 PassScene no se resuelve dentro del reductor core; crea clips arranger aquí.
        if let ControlCmd::PassScene { scene, repeats } = resolved {
            let at_tick = self
                .state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .arrangement
                .view
                .cursor_tick;
            let _ = self.pass_scene(scene as usize, at_tick, repeats as u32, None);
        }
        // Bitwig: al desactivar el transporte la grabación del arranger termina en el playhead.
        // La captura sigue armada: empieza de nuevo con el siguiente Play o lanzamiento.
        // Se cierra con el último tick publicado, antes de que el motor procese el comando.
        if matches!(resolved, ControlCmd::StopAll | ControlCmd::Stop) {
            self.finish_arranger_capture();
        }
        if matches!(
            resolved,
            ControlCmd::LaunchClip { .. }
                | ControlCmd::StopClip { .. }
                | ControlCmd::LaunchScene { .. }
                | ControlCmd::StopAll
        ) {
            let _ = self.trig_rx.push(resolved.encode());
        }
        // Overdub sobre un clip parado: el reductor del núcleo lo deja anotado y aquí se le
        // pide al motor que lo lance (con su quantize), igual que un LaunchClip normal.
        let overdub_launch = self
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pending_engine_launch
            .take();
        if let Some((t, s)) = overdub_launch {
            let _ = self.trig_rx.push(
                ControlCmd::LaunchClip {
                    track: t as u8,
                    scene: s as u8,
                }
                .encode(),
            );
        }
        if matches!(
            resolved,
            ControlCmd::LiveNoteOn { .. }
                | ControlCmd::LiveNoteOff { .. }
                | ControlCmd::LivePitchBend { .. }
                | ControlCmd::LiveModWheel { .. }
                | ControlCmd::LiveSustain { .. }
                | ControlCmd::LivePadOn { .. }
                | ControlCmd::LivePadOff { .. }
        ) {
            self.push_live(resolved);
        }
    }

    /// Find the `Groove` clip in `Recording`/`RecQueued`/`Overdubbing`, if any.
    /// Reads the already-published `SessionState` (never the RT side).
    fn groove_record_clip(&self) -> Option<(usize, usize, u64, lanzadera_core::ClipState)> {
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        for (t, tr) in st.tracks.iter().enumerate() {
            if !lanzadera_core::track::is_groove_track(tr) {
                continue;
            }
            for (s, slot) in tr.clips.iter().enumerate() {
                let Some(c) = slot.as_ref() else { continue };
                if !matches!(
                    c.state,
                    lanzadera_core::ClipState::Recording
                        | lanzadera_core::ClipState::RecQueued
                        | lanzadera_core::ClipState::Overdubbing
                ) {
                    continue;
                }
                let len = c
                    .groove_sequence
                    .as_ref()
                    .map(|g| g.length_ticks)
                    .unwrap_or_else(|| c.effective_loop_ticks())
                    .max(1);
                return Some((t, s, len, c.state));
            }
        }
        None
    }

    /// Tick donde el motor de audio abre de verdad la grabación. Con quantize,
    /// la captura empieza en una frontera: si el clip sigue `RecQueued` es la
    /// **siguiente** a la pulsación; si ya está `Recording`/`Overdubbing`, la
    /// puerta ya se abrió y el origen es la frontera actual (no la siguiente).
    /// Devuelve el pulso tal cual con quantize `Immediate`.
    fn recording_origin_tick(
        &self,
        press_tick: u64,
        loop_ticks: u64,
        state: lanzadera_core::ClipState,
    ) -> u64 {
        let q = self
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .quantize
            .ticks();
        if q == 0 {
            return press_tick;
        }
        let mut rec_q = q;
        let groove_loop = if self.caja_sched.enabled.load(Ordering::Relaxed) {
            self.caja_sched.schedule.load_full().loop_ticks as u64
        } else {
            0
        };
        if groove_loop > 0 {
            let period = gcd_u64(loop_ticks.max(1), groove_loop);
            rec_q = q / gcd_u64(q, period) * period;
        }
        let opened = matches!(
            state,
            lanzadera_core::ClipState::Recording | lanzadera_core::ClipState::Overdubbing
        );
        if opened {
            (press_tick / rec_q) * rec_q
        } else {
            (press_tick / rec_q + 1) * rec_q
        }
    }

    /// Keep `GrooveModel` recording aligned with the real `ClipState`. Starts
    /// when a `Groove` slot begins recording, and on stop writes the
    /// `PatternSequenceClip` into that same slot. UI/control thread only.
    fn sync_groove_recording(&self, tick: u64) {
        match self.groove_record_clip() {
            Some((t, s, length, state)) => {
                let same_target = self.groove.recording_target() == Some((t, s));
                if same_target {
                    self.groove.set_recording_tick(tick);
                } else {
                    // New recording target: the core discarded/stopped the old
                    // one (a track has a single voice), so drop that take.
                    if self.groove.is_recording() {
                        let _ = self.groove.stop_recording();
                    }
                    let bank = self
                        .state
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .groove_pattern_bank
                        .clone();
                    // Los cambios de patrón se guardan relativos al inicio real
                    // de la captura (primera frontera de quantize), no al tick en
                    // que se pulsó Record: con quantize ≠ Immediate el motor de
                    // audio abre la puerta uno o varios compases después y el
                    // clip quedaba desplazado al reproducirlo.
                    let origin = self.recording_origin_tick(tick, length, state);
                    self.groove.start_recording(t, s, length, origin, bank);
                }
            }
            None => {
                if !self.groove.is_recording() {
                    return;
                }
                let target = self.groove.recording_target();
                let Some(recorded) = self.groove.stop_recording() else {
                    return;
                };
                let mut launch = None;
                self.edit(|st| {
                    st.groove_pattern_bank = recorded.bank;
                    let Some((t, scene)) = target else {
                        return;
                    };
                    let is_groove = st
                        .tracks
                        .get(t)
                        .map(lanzadera_core::track::is_groove_track)
                        .unwrap_or(false);
                    if !is_groove {
                        return;
                    }
                    if let Some(clip) = st
                        .tracks
                        .get_mut(t)
                        .and_then(|tr| tr.clips.get_mut(scene))
                        .and_then(|c| c.as_mut())
                    {
                        clip.groove_sequence = Some(recorded.clip);
                        // `PatternSequenceClip.length_ticks` drives the loop; keep
                        // `loop_bars` coherent for the existing clip widgets.
                        clip.loop_bars = clip
                            .groove_sequence
                            .as_ref()
                            .map(|g| {
                                g.length_ticks
                                    .div_ceil(lanzadera_core::TICKS_PER_BAR)
                                    .max(1)
                            })
                            .unwrap_or(1) as u8;
                        match clip.state {
                            // Toggle-stop already set `Playing`; start `ClipEngine`.
                            lanzadera_core::ClipState::Playing => launch = Some((t, scene)),
                            // Still marked as recording: close it as a normal clip.
                            lanzadera_core::ClipState::Recording
                            | lanzadera_core::ClipState::RecQueued
                            | lanzadera_core::ClipState::Overdubbing => {
                                clip.state = lanzadera_core::ClipState::Playing;
                                launch = Some((t, scene));
                            }
                            // StopAll / StopClip / another clip on this track wins:
                            // keep the sequence stored but do not relaunch it.
                            _ => {}
                        }
                    }
                });
                if let Some((t, scene)) = launch {
                    let _ = self.trig_rx.push(
                        ControlCmd::LaunchClip {
                            track: t as u8,
                            scene: scene as u8,
                        }
                        .encode(),
                    );
                }
            }
        }
    }

    pub fn request_load(&self, t: usize, s: usize, path: String) {
        let name = std::path::Path::new(&path)
            .file_stem()
            .map(|x| x.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.edit(|st| {
            if let Some(tr) = st.tracks.get_mut(t) {
                if let Some(slot) = tr.clips.get_mut(s) {
                    let c = slot.get_or_insert_with(Clip::default);
                    c.audio_path = Some(path.clone());
                    if c.name.is_empty() {
                        c.name = name.clone();
                    }
                }
            }
        });
        *self.status.lock().unwrap() = LoadStatus::Loading {
            track: t as u8,
            scene: s as u8,
        };
        self.load_queue.lock().unwrap().push_back(LoadRequest {
            track: t,
            scene: s,
            path,
        });
    }

    /// Puente launcher → arranger: `pass_scene`. Crea clips MIDI + ownership arranger.
    pub fn pass_scene(
        &self,
        scene: usize,
        at_tick: u64,
        repeats: u32,
        length_ticks: Option<u64>,
    ) -> Vec<u64> {
        let created = self.edit(|st| {
            crate::arrange_engine::pass_scene(st, scene, at_tick, repeats, length_ticks)
        });
        // Reusar muestras del launcher ya decodificadas; si no, decodificar por loader sin bloquear audio.
        let mut pending_loads = Vec::new();
        {
            let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            for clip_id in &created {
                let Some(clip) = st.arrangement.clip(*clip_id) else {
                    continue;
                };
                let Some(src) = st.arrangement.source(clip.source_id) else {
                    continue;
                };
                let lanzadera_core::ClipSourceKind::Audio { path, .. } = &src.kind else {
                    continue;
                };
                let track = st.tracks.iter().position(|tr| tr.id == clip.track_id);
                let reused = track.and_then(|t| self.samples.load(t, scene));
                if let Some(sample) = reused {
                    let ch = sample.channels.max(1) as usize;
                    let frames = (sample.data.len() / ch) as u64;
                    let sr = sample.sample_rate;
                    let source_id = src.id;
                    self.arrange_samples.store(source_id, sample);
                    pending_loads.push((source_id, sr, ch.min(255) as u8, frames, None));
                } else {
                    pending_loads.push((src.id, 48_000, 2, 0, Some(path.clone())));
                }
            }
        }
        for (source_id, sr, ch, frames, path) in pending_loads {
            if let Some(p) = path {
                self.request_arrange_load(source_id, p);
                continue;
            }
            self.edit(|st| {
                if let Some(src) = st
                    .arrangement
                    .sources
                    .iter_mut()
                    .find(|s| s.id == source_id)
                {
                    if let lanzadera_core::ClipSourceKind::Audio {
                        sample_rate,
                        channels,
                        frames: fr,
                        ..
                    } = &mut src.kind
                    {
                        *sample_rate = sr;
                        *channels = ch;
                        *fr = frames;
                    }
                }
            });
        }
        created
    }

    /// Aplica un `CaptureEvent` del launcher capturado en tiempo real.
    pub fn apply_arranger_capture(&self, ev: crate::capture::CaptureEvent) {
        if !self.arranger_capture.load(Ordering::Relaxed) {
            return;
        }
        let track = ev.track as usize;
        let scene = ev.scene as usize;
        if track >= lanzadera_core::MAX_TRACKS || scene >= lanzadera_core::MAX_SCENES {
            return;
        }
        let slot = track * lanzadera_core::MAX_SCENES + scene;
        match ev.kind {
            crate::capture::CAPTURE_START => {
                let mut pending_audio = None;
                let source_id = self.edit(|st| {
                    let Some(tr) = st.tracks.get(track) else {
                        return 0;
                    };
                    let Some(clip) = tr.clips.get(scene).and_then(|c| c.clone()) else {
                        return 0;
                    };
                    let track_id = tr.id;
                    let src_len = clip.effective_loop_ticks();
                    let scene_len = capture_scene_length(st, scene);
                    // El lanzamiento real cae en la rejilla de quantize del clip; el tick del evento
                    // llega con hasta un bloque de retraso, así que se redondea a esa rejilla.
                    let at = lanzadera_core::arrangement::round_to_grid(
                        ev.at_tick,
                        clip.quantize.ticks(),
                    );
                    // Una pista, una voz: lo que se estuviera capturando en esta pista termina aquí.
                    for sc in 0..lanzadera_core::MAX_SCENES {
                        let prev = self.active_capture[track * lanzadera_core::MAX_SCENES + sc]
                            .swap(0, Ordering::Relaxed);
                        if prev != 0 {
                            st.arrangement
                                .finish_captured_clip(prev, at, CAPTURE_OVERWRITES);
                        }
                    }
                    let loop_start_tick = ((clip.loop_start_sec.max(0.0) as f64 * st.tempo.max(1.0)
                        / 60.0
                        * lanzadera_core::PPQ as f64)
                        .round() as u64)
                        .max(0);
                    let src_id = st.arrangement.alloc_id();
                    let kind = if let Some(mut sequence) = clip
                        .groove_sequence
                        .clone()
                        .filter(|_| lanzadera_core::track::is_groove_track(tr))
                    {
                        // GM4 `apply_arranger_capture`: conservar `PatternSequenceClip`, no applanar a MIDI.
                        sequence.origin = lanzadera_core::groove::PatternOrigin::FromScene;
                        sequence.length_ticks = src_len.max(1);
                        lanzadera_core::ClipSourceKind::GroovePatternSequence {
                            sequence,
                            length_tick: src_len.max(1),
                        }
                    } else if let Some(path) = clip.audio_path.clone() {
                        lanzadera_core::ClipSourceKind::Audio {
                            path,
                            sample_rate: 48_000,
                            channels: 2,
                            frames: 0,
                        }
                    } else {
                        let mut notes = clip.midi_notes.clone();
                        notes.sort_by_key(|n| (n.tick_start, n.note));
                        lanzadera_core::ClipSourceKind::Midi {
                            notes,
                            length_tick: src_len,
                        }
                    };
                    st.arrangement.sources.push(lanzadera_core::ClipSource {
                        id: src_id,
                        kind,
                        automation: clip.automation.clone(),
                    });
                    let id = st.arrangement.alloc_id();
                    st.arrangement.add_clip(lanzadera_core::ArrangeClip {
                        id,
                        track_id,
                        source_id: src_id,
                        start_tick: at,
                        length_tick: scene_len,
                        content_offset_tick: loop_start_tick,
                        loop_start_tick,
                        loop_length_tick: src_len,
                        loop_count: (clip.loop_count as u32)
                            .max(capture_loop_covering(scene_len, src_len)),
                        name: clip.name.clone(),
                        color: clip.color,
                        muted: false,
                        gain_db: 0.0,
                        fade_in: lanzadera_core::Fade::default(),
                        fade_out: lanzadera_core::Fade::default(),
                        reverse: false,
                        take: None,
                        linked: false,
                        playback_rate: 1.0,
                        preserve_pitch: true,
                        warp_markers: Vec::new(),
                    });
                    // El launcher sigue mandando en esta pista mientras se captura (Bitwig).
                    pending_audio = clip.audio_path.clone().map(|p| (src_id, p));
                    self.active_capture[slot].store(id, Ordering::Relaxed);
                    src_id
                });
                if source_id == 0 {
                    return;
                }
                if let Some((src_id, path)) = pending_audio {
                    if let Some(sample) = self.samples.load(track, scene) {
                        let ch = sample.channels.max(1) as usize;
                        let frames = (sample.data.len() / ch) as u64;
                        let sr = sample.sample_rate;
                        let c = sample.channels;
                        self.arrange_samples.store(src_id, sample);
                        self.edit(|st| {
                            if let Some(src) =
                                st.arrangement.sources.iter_mut().find(|s| s.id == src_id)
                            {
                                if let lanzadera_core::ClipSourceKind::Audio {
                                    sample_rate,
                                    channels,
                                    frames: fr,
                                    ..
                                } = &mut src.kind
                                {
                                    *sample_rate = sr;
                                    *channels = c;
                                    *fr = frames;
                                }
                            }
                        });
                    } else {
                        self.request_arrange_load(src_id, path);
                    }
                }
            }
            crate::capture::CAPTURE_STOP => {
                let id = self.active_capture[slot].swap(0, Ordering::Relaxed);
                if id == 0 {
                    return;
                }
                self.edit(|st| {
                    let q = st
                        .tracks
                        .get(track)
                        .and_then(|t| t.clips.get(scene))
                        .and_then(|c| c.as_ref())
                        .map(|c| c.quantize.ticks())
                        .unwrap_or(0);
                    let at = lanzadera_core::arrangement::round_to_grid(ev.at_tick, q);
                    st.arrangement
                        .finish_captured_clip(id, at, CAPTURE_OVERWRITES);
                });
            }
            _ => {}
        }
    }

    /// Cierra los clips que siguen abiertos con el último tick publicado por el audio.
    /// Como en Bitwig, la captura NO devuelve el control de las pistas al Arranger: eso solo
    /// ocurre con «Switch playback to Arranger» (botón →A o L/A por pista).
    pub fn finish_arranger_capture(&self) {
        let end = self.capture_tick.load(Ordering::Relaxed);
        self.edit(|st| {
            for slot in 0..self.active_capture.len() {
                let id = self.active_capture[slot].swap(0, Ordering::Relaxed);
                if id != 0 {
                    st.arrangement
                        .finish_captured_clip(id, end, CAPTURE_OVERWRITES);
                }
            }
        });
    }

    /// Carga audio para `ClipSource::Audio` de arranger (`source_id`). `track == usize::MAX` marca arranger.
    pub fn request_arrange_load(&self, source_id: u64, path: String) {
        self.load_queue.lock().unwrap().push_back(LoadRequest {
            track: usize::MAX,
            scene: source_id as usize,
            path,
        });
    }

    /// Asigna (o quita con None) el plugin CLAP de una pista y pide reinicio.
    /// Setea el valor de un parámetro del instrumento (0-1) y sincroniza catálogo remoto.
    pub fn set_plugin_param(&self, t: usize, idx: usize, value: f32) {
        let v = value.clamp(0.0, 1.0);
        self.edit(|st| {
            if let Some(tr) = st.tracks.get_mut(t) {
                if let Some((id, _, pv)) = tr.plugin_params.get_mut(idx) {
                    *pv = v;
                    let id = id.clone();
                    if let Some(c) = tr
                        .remote_controls
                        .container_mut(lanzadera_core::remote::DeviceRef::Instrument)
                    {
                        if let Some((_, _, cv)) = c.params.iter_mut().find(|(pid, _, _)| pid == &id)
                        {
                            *cv = v;
                        }
                    }
                }
            }
        });
    }

    /// Setea un parámetro por DeviceRef+param_id (lista lateral / UI DEVICE).
    /// Actualiza catálogo de estado y encola aplicación al audio.
    pub fn set_remote_param_value(
        &self,
        track: usize,
        device: DeviceRef,
        param_id: String,
        value: f32,
    ) {
        let v = value.clamp(0.0, 1.0);
        let should_queue = self.edit(|st| {
            let Some(tr) = st.tracks.get_mut(track) else {
                return false;
            };
            tr.sync_remote_controls();
            let Some(c) = tr.remote_controls.container_mut(device) else {
                return false;
            };
            if let Some((_, _, pv)) = c.params.iter_mut().find(|(id, _, _)| id == &param_id) {
                *pv = v;
            }
            if device == DeviceRef::Instrument {
                if let Some((_, _, pv)) = tr
                    .plugin_params
                    .iter_mut()
                    .find(|(id, _, _)| id == &param_id)
                {
                    *pv = v;
                }
            }
            true
        });
        if should_queue {
            self.queue_plugin_param_by_id(RemoteParamUpdate {
                track,
                device,
                param_id,
                value: v,
            });
        }
    }

    /// Añade un plugin a la cadena Note FX (o la vacía con path=None). Reinicia el audio.
    pub fn set_note_fx(&self, t: usize, path: Option<String>, id: Option<String>) {
        self.edit(|st| {
            if let Some(tr) = st.tracks.get_mut(t) {
                match path {
                    Some(p) => {
                        tr.ensure_plugin_slot_uids();
                        let uid = tr.next_plugin_slot_uid();
                        tr.note_fx_chain.push(lanzadera_core::track::PluginSlot {
                            slot_uid: uid,
                            path: p,
                            id,
                            state: None,
                            bypass: false,
                            sidechain_source: None,
                        });
                    }
                    None => tr.note_fx_chain.clear(),
                }
            }
        });
        self.audio_restart.store(true, Ordering::Relaxed);
    }
    /// Quita el slot i de la cadena Note FX. Reinicia el audio.
    pub fn remove_note_fx(&self, t: usize, idx: usize) {
        self.edit(|st| {
            if let Some(tr) = st.tracks.get_mut(t) {
                if idx < tr.note_fx_chain.len() {
                    tr.note_fx_chain.remove(idx);
                }
            }
        });
        self.audio_restart.store(true, Ordering::Relaxed);
    }

    /// Añade un plugin a la cadena FX (o la vacía con path=None). Reinicia el audio.
    pub fn set_fx(&self, t: usize, path: Option<String>, id: Option<String>) {
        self.edit(|st| {
            if let Some(tr) = st.tracks.get_mut(t) {
                match path {
                    Some(p) => {
                        tr.ensure_plugin_slot_uids();
                        let uid = tr.next_plugin_slot_uid();
                        tr.fx_chain.push(lanzadera_core::track::PluginSlot {
                            slot_uid: uid,
                            path: p,
                            id,
                            state: None,
                            bypass: false,
                            sidechain_source: None,
                        });
                    }
                    None => tr.fx_chain.clear(),
                }
            }
        });
        self.audio_restart.store(true, Ordering::Relaxed);
    }
    /// Quita el slot i de la cadena FX. Reinicia el audio.
    pub fn remove_fx(&self, t: usize, idx: usize) {
        self.edit(|st| {
            if let Some(tr) = st.tracks.get_mut(t) {
                if idx < tr.fx_chain.len() {
                    tr.fx_chain.remove(idx);
                }
            }
        });
        self.audio_restart.store(true, Ordering::Relaxed);
    }

    /// Añade un FX al bus Master (`groove = false`) o al bus Groove.
    /// `path = None` vacía la cadena. Reinicia el audio.
    pub fn set_bus_fx(&self, groove: bool, path: Option<String>, id: Option<String>) {
        self.edit(|st| {
            let chain = if groove {
                &mut st.groove_fx_chain
            } else {
                &mut st.master_fx_chain
            };
            match path {
                Some(p) => chain.push(lanzadera_core::track::PluginSlot {
                    slot_uid: 0,
                    path: p,
                    id,
                    state: None,
                    bypass: false,
                    sidechain_source: None,
                }),
                None => chain.clear(),
            }
        });
        self.audio_restart.store(true, Ordering::Relaxed);
    }

    /// Quita el slot i de la cadena FX del bus Master o Groove.
    pub fn remove_bus_fx(&self, groove: bool, idx: usize) {
        self.edit(|st| {
            let chain = if groove {
                &mut st.groove_fx_chain
            } else {
                &mut st.master_fx_chain
            };
            if idx < chain.len() {
                chain.remove(idx);
            }
        });
        self.audio_restart.store(true, Ordering::Relaxed);
    }

    pub fn set_plugin(&self, t: usize, path: Option<String>, id: Option<String>) {
        let native_new = lanzadera_core::is_native_sampler_path(path.as_deref());
        let prev_path = self
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .tracks
            .get(t)
            .and_then(|tr| tr.plugin_path.clone());
        let native_prev = lanzadera_core::is_native_sampler_path(prev_path.as_deref());
        let had_path = path.is_some();
        let fallback_folder = if native_new {
            let empty = self
                .state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .tracks
                .get(t)
                .map(|tr| tr.sampler.folder.trim().is_empty())
                .unwrap_or(true);
            if empty {
                crate::native_sampler::read_last_folder()
            } else {
                None
            }
        } else {
            None
        };
        self.edit(|st| {
            if let Some(tr) = st.tracks.get_mut(t) {
                tr.plugin_path = path.clone();
                tr.plugin_id = id.clone();
                if !had_path {
                    tr.plugin_params.clear();
                }
                if let Some(folder) = &fallback_folder {
                    if tr.sampler.folder.trim().is_empty() {
                        tr.sampler.folder = folder.clone();
                    }
                }
            }
        });
        if !had_path && !native_prev {
            #[cfg(feature = "clap")]
            crate::clap_params::clear_track_params(t);
        }
        // El sampler nativo no requiere reiniciar el stream: el renderer lee su
        // snapshot y su mapa por bloque. Solo un plugin externo (antes o ahora)
        // obliga a recargar el host.
        let foreign_prev = prev_path
            .as_deref()
            .map(|p| !lanzadera_core::is_native_sampler_path(Some(p)))
            .unwrap_or(false);
        let foreign_new = path
            .as_deref()
            .map(|p| !lanzadera_core::is_native_sampler_path(Some(p)))
            .unwrap_or(false);
        if foreign_prev || foreign_new {
            self.audio_restart.store(true, Ordering::Relaxed);
        }
    }

    /// Cambia la carpeta de muestras del sampler nativo de una pista.
    pub fn set_sampler_folder(&self, t: usize, folder: String) {
        self.edit(|st| {
            if let Some(tr) = st.tracks.get_mut(t) {
                tr.sampler.folder = folder;
            }
        });
    }

    /// Recarga desde disco la carpeta actual del sampler de una pista.
    pub fn reload_sampler(&self, t: usize) {
        let folder = self
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .tracks
            .get(t)
            .map(|tr| tr.sampler.folder.clone())
            .unwrap_or_default();
        self.sampler.reload_track(t, &folder);
    }

    // ── Presets de Groove Machine ─────────────────────────────────────

    /// Lista los nombres de presets guardados en la sesión.
    pub fn list_groove_presets(&self) -> Vec<String> {
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.groove_presets.iter().map(|p| p.name.clone()).collect()
    }

    /// Guarda el Groove actual como preset. Mismo nombre (sin distinguir
    /// mayúsculas) = reemplazar, no duplicar.
    pub fn save_groove_preset(&self, name: &str) -> Result<(), String> {
        let cleaned = name.trim();
        if cleaned.is_empty() {
            return Err("El preset necesita un nombre.".to_string());
        }
        let preset = lanzadera_core::session::GroovePreset {
            name: cleaned.to_string(),
            json: self.groove.to_json(),
            pad_state: Some(self.capture_groove_pad_state()),
        };
        self.edit(|st| {
            if let Some(pos) = st
                .groove_presets
                .iter()
                .position(|p| p.name.eq_ignore_ascii_case(cleaned))
            {
                st.groove_presets[pos] = preset;
            } else {
                st.groove_presets.push(preset);
            }
        });
        Ok(())
    }

    /// Carga un preset por nombre en el GrooveModel (no toca la vista).
    pub fn load_groove_preset(&self, name: &str) -> Result<(), String> {
        let target = name.trim();
        let (json, pad_state) = {
            let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let p = st
                .groove_presets
                .iter()
                .find(|p| p.name.eq_ignore_ascii_case(target))
                .ok_or_else(|| format!("Preset no encontrado: {}", target))?;
            (p.json.clone(), p.pad_state.clone())
        };
        self.groove.load_json(&json)?;
        // Preset viejo sin pad_state: no tocar pins/semillas actuales.
        if let Some(ps) = pad_state {
            self.apply_groove_pad_state(&ps);
        }
        Ok(())
    }

    /// Borra un preset por nombre.
    pub fn delete_groove_preset(&self, name: &str) -> Result<(), String> {
        let target = name.trim();
        let mut found = false;
        self.edit(|st| {
            let before = st.groove_presets.len();
            st.groove_presets
                .retain(|p| !p.name.eq_ignore_ascii_case(target));
            found = st.groove_presets.len() != before;
        });
        if found {
            Ok(())
        } else {
            Err(format!("Preset no encontrado: {}", target))
        }
    }

    /// Guarda el Groove actual en uno de los ocho slots rápidos del MK3.
    /// El preset queda guardado en la lista de presets del proyecto.
    pub fn save_groove_preset_slot(&self, slot: usize) -> Result<(), String> {
        let slot = slot.min(7);
        let existing_name = {
            let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            state.groove_preset_slots[slot].clone()
        };
        let name = existing_name.unwrap_or_else(|| format!("MK3 Slot {}", slot + 1));

        self.save_groove_preset(&name)?;
        self.edit(|state| {
            state.groove_preset_slots[slot] = Some(name);
            state.groove_preset_active = slot;
        });
        Ok(())
    }

    /// Borra la referencia de un preset del slot, sin eliminarlo del banco global.
    pub fn clear_groove_preset_slot(&self, slot: usize) -> Result<(), String> {
        let slot = slot.min(7);
        {
            let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if state.groove_preset_slots[slot].is_none() {
                return Err(format!("El slot {} ya está vacío.", slot + 1));
            }
        }

        self.edit(|state| {
            state.groove_preset_slots[slot] = None;
            if state.groove_preset_active == slot {
                state.groove_preset_active = state
                    .groove_preset_slots
                    .iter()
                    .position(|slot_name| slot_name.is_some())
                    .unwrap_or(0);
            }
        });
        Ok(())
    }

    /// Carga el preset asignado a un slot rápido del MK3.
    pub fn load_groove_preset_slot(&self, slot: usize) -> Result<(), String> {
        let slot = slot.min(7);
        let name = {
            let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            state.groove_preset_slots[slot]
                .clone()
                .ok_or_else(|| format!("Slot de preset {} vacío.", slot + 1))?
        };

        self.load_groove_preset(&name)?;
        self.edit(|state| state.groove_preset_active = slot);
        Ok(())
    }

    /// Selecciona el slot rápido que se muestra como activo en la UI.
    pub fn select_groove_preset_slot(&self, slot: usize) {
        let slot = slot.min(7);
        self.edit(|state| state.groove_preset_active = slot);
    }

    /// Guarda el Groove actual con el nombre indicado y lo asigna al slot.
    pub fn save_groove_preset_slot_named(&self, slot: usize, name: &str) -> Result<(), String> {
        let slot = slot.min(7);
        let name = name.trim();
        if name.is_empty() {
            return Err("Escribe un nombre para el preset.".to_string());
        }

        self.save_groove_preset(name)?;
        let name = name.to_string();
        self.edit(|state| {
            state.groove_preset_slots[slot] = Some(name);
            state.groove_preset_active = slot;
        });
        Ok(())
    }

    /// Captura selección de muestra y semilla por pad (para slots/presets).
    fn capture_groove_pad_state(&self) -> Vec<lanzadera_core::session::GroovePadSlotState> {
        let live = self.kit.snapshot_live();
        let cfg = self.kit.snapshot_cfg();
        let lib = crate::caja_drums::library_state::shared();
        let g = lib.lock().unwrap_or_else(|e| e.into_inner());
        let n = caja_core::kit::NUM_PADS;
        let mut out = Vec::with_capacity(n);
        for pad in 0..n {
            let pin = g.pins[pad]
                .as_ref()
                .map(|(_, rel)| rel.clone())
                .or_else(|| cfg.get(pad).and_then(|c| c.pin.clone()));
            let l = live.get(pad).copied().unwrap_or_default();
            out.push(lanzadera_core::session::GroovePadSlotState {
                pin,
                seed: l.seed,
                slot: l.slot,
                mode: l.mode,
            });
        }
        out
    }

    /// Restaura selección de muestra y semilla por pad (misma carpeta, sin rescan).
    fn apply_groove_pad_state(&self, pad_state: &[lanzadera_core::session::GroovePadSlotState]) {
        let n = caja_core::kit::NUM_PADS;
        let cur_live = self.kit.snapshot_live();
        let cur_cfg = self.kit.snapshot_cfg();
        let mut states: Vec<(Option<String>, u32, u8, u8)> = Vec::with_capacity(n);
        for pad in 0..n {
            if let Some(ps) = pad_state.get(pad) {
                states.push((ps.pin.clone(), ps.seed, ps.slot, ps.mode));
            } else {
                let l = cur_live.get(pad).copied().unwrap_or_default();
                let pin = cur_cfg.get(pad).and_then(|c| c.pin.clone());
                states.push((pin, l.seed, l.slot, l.mode));
            }
        }
        self.kit.restore_pad_states(&states);

        let lib = crate::caja_drums::library_state::shared();
        let mut g = lib.lock().unwrap_or_else(|e| e.into_inner());
        for pad in 0..n {
            let Some(ps) = pad_state.get(pad) else {
                continue;
            };
            let pin = ps.pin.clone();
            let resolved = pin
                .as_ref()
                .and_then(|rel| g.lib.find_in_bank(pad, g.bank_cap, rel));
            self.caja_store.pin_idx[pad].store(
                resolved.map(|i| i as i32).unwrap_or(-1),
                std::sync::atomic::Ordering::Relaxed,
            );
            self.caja_store.pin_missing[pad].store(
                pin.is_some() && resolved.is_none(),
                std::sync::atomic::Ordering::Relaxed,
            );
            g.pins[pad] = match (pin, resolved) {
                (Some(rel), Some(idx)) => Some((idx, rel)),
                (Some(rel), None) => Some((0, rel)),
                (None, _) => None,
            };
        }
        g.pins_dirty = false;
        g.save();
    }

    /// Exporta el Groove actual a un archivo .groovepreset (JSON).
    pub fn export_groove_preset(&self, path: &str) -> Result<(), String> {
        std::fs::write(path, self.groove.to_json()).map_err(|e| e.to_string())
    }

    /// Exporta el banco completo de presets y slots del Groove a un archivo JSON.
    /// Usa el `groove_bank_name` actual o un nombre por defecto si está vacío.
    #[allow(dead_code)] // reservado para el export de bancos
    fn default_bank_name(&self) -> String {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let name = state.groove_bank_name.trim();
        if name.is_empty() {
            "groove-bank".to_string()
        } else {
            name.to_string()
        }
    }

    pub fn export_groove_bank(&self, path: &str) -> Result<(), String> {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let bank = serde_json::json!({
            "bank_name": state.groove_bank_name,
            "presets": state.groove_presets,
            "slots": state.groove_preset_slots,
            "active_slot": state.groove_preset_active
        });
        std::fs::write(path, bank.to_string()).map_err(|e| e.to_string())
    }

    /// Lee el banco y devuelve los nombres de presets, sin tocar el estado actual.
    /// Alterna una ruta en favoritos y devuelve el nuevo estado.
    pub fn toggle_groove_bank_favorite(&self, path: &str) -> bool {
        let path = path.trim().to_string();
        if path.is_empty() {
            return false;
        }

        let mut is_favorite = false;
        self.edit(|state| {
            if let Some(index) = state.groove_bank_favorites.iter().position(|p| p == &path) {
                state.groove_bank_favorites.remove(index);
            } else {
                state.groove_bank_favorites.push(path);
                is_favorite = true;
            }
        });
        is_favorite
    }

    /// Devuelve las rutas favoritas de bancos Groove.
    pub fn list_groove_bank_favorites(&self) -> Vec<String> {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.groove_bank_favorites.clone()
    }

    /// Devuelve los bancos importados recientemente, más reciente primero.
    pub fn list_recent_groove_banks(&self) -> Vec<String> {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.groove_bank_recent.clone()
    }

    /// Registra un banco importado, sin duplicados y con un máximo de ocho.
    pub fn push_recent_groove_bank(&self, path: &str) {
        let path = path.trim().to_string();
        if path.is_empty() {
            return;
        }

        self.edit(|state| {
            state.groove_bank_recent.retain(|entry| entry != &path);
            state.groove_bank_recent.insert(0, path);
            state.groove_bank_recent.truncate(8);
        });
    }

    pub fn preview_groove_bank(&self, path: &str) -> Result<Vec<String>, String> {
        let content = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        let bank: serde_json::Value = serde_json::from_str(&content).map_err(|e| e.to_string())?;

        let presets = serde_json::from_value::<Vec<lanzadera_core::session::GroovePreset>>(
            bank.get("presets")
                .cloned()
                .ok_or_else(|| "El banco no contiene la lista de presets.".to_string())?,
        )
        .map_err(|e| format!("Lista de presets inválida: {}", e))?;

        Ok(presets.into_iter().map(|p| p.name).collect())
    }

    /// Importa un banco completo de presets y slots del Groove.
    pub fn import_groove_bank(&self, path: &str) -> Result<(), String> {
        let content = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        let bank: serde_json::Value = serde_json::from_str(&content).map_err(|e| e.to_string())?;

        let presets = serde_json::from_value::<Vec<lanzadera_core::session::GroovePreset>>(
            bank.get("presets")
                .cloned()
                .ok_or_else(|| "El banco no contiene la lista de presets.".to_string())?,
        )
        .map_err(|e| format!("Lista de presets inválida: {}", e))?;

        let slots = serde_json::from_value::<[Option<String>; 8]>(
            bank.get("slots")
                .cloned()
                .ok_or_else(|| "El banco no contiene los ocho slots.".to_string())?,
        )
        .map_err(|e| format!("Slots de preset inválidos: {}", e))?;

        let active = bank
            .get("active_slot")
            .and_then(|v| v.as_u64())
            .filter(|&slot| slot < 8)
            .ok_or_else(|| "El slot activo debe estar entre 0 y 7.".to_string())?
            as usize;

        self.edit(|state| {
            state.groove_presets = presets;
            state.groove_preset_slots = slots;
            state.groove_preset_active = active.min(7);
            if let Some(name) = bank.get("bank_name").and_then(|v| v.as_str()) {
                state.groove_bank_name = name.to_string();
            } else {
                state.groove_bank_name = "groove-bank".to_string();
            }
        });

        self.push_recent_groove_bank(path);
        Ok(())
    }

    /// Importa un .groovepreset: valida el JSON antes de tocar el estado
    /// y lo guarda también como preset de la sesión.
    pub fn import_groove_preset(&self, path: &str, name: &str) -> Result<(), String> {
        let json = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        self.groove.load_json(&json)?;
        let cleaned = name.trim();
        let final_name = if cleaned.is_empty() {
            std::path::Path::new(path)
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Importado".to_string())
        } else {
            cleaned.to_string()
        };
        self.save_groove_preset(&final_name)
    }

    /// Guarda el proyecto: escritura atómica (tmp + rename), copia `.bak` del archivo
    /// anterior y el audio referenciado copiado a `<proyecto>_audio/` con rutas relativas
    /// (así el proyecto no depende de /tmp ni de dónde se grabó cada WAV).
    pub fn save_to_file(&self, path: &str) -> Result<(), String> {
        self.save_impl(path, true)
    }

    /// Autoguardado: mismo JSON, pero sin copiar audio, sin rotar `.bak` y sin tocar el
    /// estado del proyecto real.
    pub fn autosave_to_file(&self, path: &str) -> Result<(), String> {
        self.save_impl(path, false)
    }

    fn save_impl(&self, path: &str, final_save: bool) -> Result<(), String> {
        let proj = std::path::Path::new(path);
        let dir = proj
            .parent()
            .filter(|d| !d.as_os_str().is_empty())
            .map(|d| d.to_path_buf())
            .unwrap_or_else(|| std::path::PathBuf::from("."));
        let stem = proj
            .file_stem()
            .and_then(|x| x.to_str())
            .unwrap_or("proyecto")
            .to_string();
        let audio_dir_name = format!("{}_audio", stem);
        let audio_dir = dir.join(&audio_dir_name);

        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());

        // El patrón Groove se guarda dentro del mismo proyecto que la sesión.
        s.groove_json = self.groove.to_json();
        let (tone, punch) = self.kit.tone_punch_snapshot();
        s.groove_pad_tone = tone;
        s.groove_pad_punch = punch;
        s.groove_view = self.groove_view.load(Ordering::Relaxed).min(1);
        s.groove_bar = self.groove_bar.load(Ordering::Relaxed);
        s.groove_page = self.groove_page.load(Ordering::Relaxed);
        let follow = self.mk3_follow_playhead.load(Ordering::Relaxed);
        s.groove_follow_playhead = follow;
        s.groove_event_mode = self.mk3_event_mode.load(Ordering::Relaxed);
        s.groove_sel_pad = self.groove_sel_pad.load(Ordering::Relaxed).min(24);
        // window_layout ya vive en SessionState y se guarda tal cual.

        // Copia de trabajo: lo que se escribe lleva rutas de audio relativas; el estado
        // vivo conserva rutas absolutas.
        let mut out = s.clone();
        out.format_version = lanzadera_core::FORMAT_VERSION;
        if final_save {
            crate::pad_samples::collect(&mut out.groove_pad_samples, &dir, &audio_dir_name)?;
        }
        let mut moved: Vec<(usize, usize, String)> = Vec::new();
        let mut moved_arr: Vec<(usize, usize, String)> = Vec::new();
        if final_save {
            for (t, tr) in out.tracks.iter_mut().enumerate() {
                for (sc, slot) in tr.clips.iter_mut().enumerate() {
                    let Some(c) = slot else { continue };
                    let Some(p) = c.audio_path.clone() else {
                        continue;
                    };
                    let src = std::path::PathBuf::from(&p);
                    let src_abs = if src.is_absolute() {
                        src
                    } else {
                        dir.join(src)
                    };
                    if src_abs.starts_with(&audio_dir) {
                        // Ya vive en la carpeta del proyecto: solo se relativiza.
                        if let Ok(rel) = src_abs.strip_prefix(&dir) {
                            c.audio_path = Some(rel.to_string_lossy().into_owned());
                        }
                        continue;
                    }
                    if !src_abs.is_file() {
                        eprintln!(
                            "[proyecto] audio no encontrado, se guarda la ruta tal cual: {}",
                            p
                        );
                        continue;
                    }
                    std::fs::create_dir_all(&audio_dir)
                        .map_err(|e| format!("No se pudo crear {}: {}", audio_dir.display(), e))?;
                    let base = src_abs
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("audio.wav");
                    let dest_name = format!("p{}_e{}_{}", t + 1, sc + 1, base);
                    let dest = audio_dir.join(&dest_name);
                    std::fs::copy(&src_abs, &dest)
                        .map_err(|e| format!("No se pudo copiar {}: {}", src_abs.display(), e))?;
                    c.audio_path = Some(format!("{}/{}", audio_dir_name, dest_name));
                    moved.push((t, sc, dest.to_string_lossy().into_owned()));
                }
            }
            // Arranger ClipSource::Audio: copiar y relativizar como el launcher,
            // en TODAS las versiones de arrange (la activa se sincroniza en su slot).
            out.ensure_arrangement_slots();
            for (vi, version) in out.arrangements.iter_mut().enumerate() {
                for (idx, src_clip) in version.arrangement.sources.iter_mut().enumerate() {
                    let lanzadera_core::ClipSourceKind::Audio { path, .. } = &mut src_clip.kind else {
                        continue;
                    };
                    let p = path.clone();
                    let src_path = std::path::PathBuf::from(&p);
                    let src_abs = if src_path.is_absolute() {
                        src_path
                    } else {
                        dir.join(&src_path)
                    };
                    if src_abs.starts_with(&audio_dir) {
                        // Ya vive en la carpeta del proyecto: solo se relativiza.
                        if let Ok(rel) = src_abs.strip_prefix(&dir) {
                            *path = rel.to_string_lossy().into_owned();
                        }
                        continue;
                    }
                    if !src_abs.is_file() {
                        eprintln!(
                            "[proyecto] audio arranger no encontrado, se guarda la ruta tal cual: {}",
                            p
                        );
                        continue;
                    }
                    std::fs::create_dir_all(&audio_dir).map_err(|e| {
                        format!("No se pudo crear {}: {}", audio_dir.display(), e)
                    })?;
                    let base = src_abs
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("audio.wav");
                    let dest_name = format!("arr{}_{}_{}", vi + 1, src_clip.id, base);
                    let dest = audio_dir.join(&dest_name);
                    std::fs::copy(&src_abs, &dest)
                        .map_err(|e| format!("No se pudo copiar {}: {}", src_abs.display(), e))?;
                    *path = format!("{}/{}", audio_dir_name, dest_name);
                    moved_arr.push((vi, idx, dest.to_string_lossy().into_owned()));
                }
            }
            // El campo vivo `arrangement` lleva la versión activa ya procesada.
            if let Some(v) = out.arrangements.get(out.active_arrangement) {
                out.arrangement = v.arrangement.clone();
            }
        }

        let json = out.to_json();
        if final_save {
            let tmp = format!("{}.tmp", path);
            std::fs::write(&tmp, &json).map_err(|e| e.to_string())?;
            if proj.exists() {
                let _ = std::fs::rename(path, format!("{}.bak", path));
            }
            std::fs::rename(&tmp, path).map_err(|e| e.to_string())?;
            // El estado vivo pasa a usar las copias del proyecto.
            s.groove_pad_samples = out.groove_pad_samples.clone();
            crate::pad_samples::absolutize(&mut s.groove_pad_samples, &dir);
            crate::pad_samples::adopt(&s.groove_pad_samples);
            // El estado vivo apunta ya a la copia dentro del proyecto (no a /tmp).
            for (t, sc, p) in moved {
                if let Some(Some(c)) = s.tracks.get_mut(t).and_then(|tr| tr.clips.get_mut(sc)) {
                    c.audio_path = Some(p);
                }
            }
            for (vi, idx, p) in moved_arr {
                if let Some(src) = s
                    .arrangements
                    .get_mut(vi)
                    .and_then(|v| v.arrangement.sources.get_mut(idx))
                {
                    if let lanzadera_core::ClipSourceKind::Audio { path, .. } = &mut src.kind {
                        *path = p.clone();
                    }
                }
                if vi == s.active_arrangement {
                    if let Some(src) = s.arrangement.sources.get_mut(idx) {
                        if let lanzadera_core::ClipSourceKind::Audio { path, .. } = &mut src.kind {
                            *path = p;
                        }
                    }
                }
            }
            // Deja el slot activo igual que el `arrangement` vivo ya con rutas
            // definitivas (antes podía quedar con la copia previa a esta edición).
            s.sync_active_arrangement();
            Ok(())
        } else {
            std::fs::write(path, &json).map_err(|e| e.to_string())
        }
    }

    /// Huella del contenido guardable del proyecto: ignora lo transitorio (transporte,
    /// estado de los clips, selección, navegación del Groove). Sirve para saber si hay
    /// cambios sin guardar comparando dos huellas.
    pub fn project_fingerprint(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut s = { self.state.lock().unwrap_or_else(|e| e.into_inner()).clone() };
        s.playing = false;
        s.recording = false;
        s.selected_track = 0;
        s.selected_scene = 0;
        s.selected_clip = None;
        s.groove_json = self.groove.to_json();
        let (tone, punch) = self.kit.tone_punch_snapshot();
        s.groove_pad_tone = tone;
        s.groove_pad_punch = punch;
        s.groove_view = 0;
        s.groove_bar = 0;
        s.groove_page = 0;
        s.groove_sel_pad = 0;
        s.groove_event_mode = false;
        s.window_layout = Default::default();
        // Vista/zoom del arranger se guarda pero no marca dirty (en todas las versiones).
        s.arrangement.view = Default::default();
        s.sync_active_arrangement();
        for v in s.arrangements.iter_mut() {
            v.arrangement.view = Default::default();
        }
        for tr in s.tracks.iter_mut() {
            for slot in tr.clips.iter_mut() {
                if let Some(c) = slot {
                    c.state = ClipState::Empty;
                }
            }
            // El estado de los plugins se captura a destiempo: no cuenta como edición.
            tr.plugin_state = None;
            tr.note_fx_state = None;
            tr.fx_state = None;
            for slot in tr.note_fx_chain.iter_mut() {
                slot.state = None;
            }
            for slot in tr.fx_chain.iter_mut() {
                slot.state = None;
            }
        }
        let mut h = std::collections::hash_map::DefaultHasher::new();
        s.to_json().hash(&mut h);
        h.finish()
    }

    /// Vacía los almacenes de audio y notas de todos los slots (proyecto nuevo/cargado).
    fn clear_all_slot_stores(&self) {
        for t in 0..MAX_TRACKS {
            for sc in 0..MAX_SCENES {
                self.samples.clear(t, sc);
                self.notes.clear(t, sc);
            }
        }
        for sid in 0..MAX_ARRANGE_SAMPLES {
            self.arrange_samples.clear(sid as u64);
        }
    }

    /// Proyecto nuevo: sesión por defecto y patrón de Groove inicial. No reinicia el
    /// audio: quien llama activa `audio_restart` para que se descarguen los plugins.
    pub fn new_project(&self) {
        let s = SessionState::default();
        if let Some(j) = GROOVE_DEFAULT_JSON.get() {
            let _ = self.groove.load_json(j);
        }
        self.kit.apply_tone_punch(&s.groove_pad_tone, &s.groove_pad_punch);
        self.groove_view
            .store(s.groove_view.min(1), Ordering::Relaxed);
        self.groove_bar.store(s.groove_bar, Ordering::Relaxed);
        self.groove_page.store(s.groove_page, Ordering::Relaxed);
        self.groove_sel_pad
            .store(s.groove_sel_pad.min(24), Ordering::Relaxed);
        self.mk3_event_mode
            .store(s.groove_event_mode, Ordering::Relaxed);
        self.mk3_follow_playhead
            .store(s.groove_follow_playhead, Ordering::Relaxed);
        self.groove_follow_playhead
            .store(s.groove_follow_playhead, Ordering::Relaxed);
        crate::pad_samples::apply(&self.caja_store, &s.groove_pad_samples);
        self.clear_all_slot_stores();
        self.edit(|st| *st = s);
    }

    pub fn snapshot_json(&self) -> Result<String, String> {
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner()).clone();
        Ok(st.to_json())
    }

    pub fn load_state_json(&self, json: &str) -> Result<(), String> {
        let s = SessionState::from_json(json)?;
        // Snapshot en memoria: las rutas ya están tal cual; base = cwd por si acaso.
        let base_dir = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
        self.install_loaded_state(s, base_dir)
    }

    fn install_loaded_state(
        &self,
        mut s: SessionState,
        base_dir: std::path::PathBuf,
    ) -> Result<(), String> {
        // Cargar el patrón antes de cambiar el resto de la sesión: si el JSON
        // del Groove está corrupto, devolver el error sin sustituir el proyecto.
        if !s.groove_json.is_empty() {
            self.groove.load_json(&s.groove_json)?;
            self.kit.apply_tone_punch(&s.groove_pad_tone, &s.groove_pad_punch);
        }

        self.groove_view
            .store(s.groove_view.min(1), Ordering::Relaxed);
        self.groove_bar.store(s.groove_bar, Ordering::Relaxed);
        self.groove_page.store(s.groove_page, Ordering::Relaxed);
        self.groove_sel_pad
            .store(s.groove_sel_pad.min(24), Ordering::Relaxed);
        self.mk3_event_mode
            .store(s.groove_event_mode, Ordering::Relaxed);
        self.mk3_follow_playhead
            .store(s.groove_follow_playhead, Ordering::Relaxed);
        self.groove_follow_playhead
            .store(s.groove_follow_playhead, Ordering::Relaxed);

        crate::pad_samples::absolutize(&mut s.groove_pad_samples, &base_dir);
        crate::pad_samples::apply(&self.caja_store, &s.groove_pad_samples);

        let mut loads = Vec::new();
        let mut midi = Vec::new();
        for (t, tr) in s.tracks.iter_mut().enumerate() {
            for (sc, slot) in tr.clips.iter_mut().enumerate() {
                if let Some(c) = slot {
                    c.state = ClipState::Empty;
                    if let Some(p) = c.audio_path.clone() {
                        let abs = if std::path::Path::new(&p).is_absolute() {
                            p
                        } else {
                            base_dir.join(&p).to_string_lossy().into_owned()
                        };
                        c.audio_path = Some(abs.clone());
                        loads.push((t, sc, abs));
                    }
                    if !c.midi_notes.is_empty() {
                        midi.push((t, sc));
                    }
                }
            }
        }
        s.playing = false;
        // Migración (Paso 2): proyectos con Note FX / FX de slot único → cadenas de 1 slot.
        for tr in s.tracks.iter_mut() {
            if tr.note_fx_chain.is_empty() {
                if let Some(p) = tr.note_fx_path.take() {
                    tr.ensure_plugin_slot_uids();
                    let uid = tr.next_plugin_slot_uid();
                    tr.note_fx_chain.push(lanzadera_core::track::PluginSlot {
                        slot_uid: uid,
                        path: p,
                        id: tr.note_fx_id.take(),
                        state: tr.note_fx_state.take(),
                        bypass: false,
                        sidechain_source: None,
                    });
                }
            }
            if tr.fx_chain.is_empty() {
                if let Some(p) = tr.fx_path.take() {
                    tr.ensure_plugin_slot_uids();
                    let uid = tr.next_plugin_slot_uid();
                    tr.fx_chain.push(lanzadera_core::track::PluginSlot {
                        slot_uid: uid,
                        path: p,
                        id: tr.fx_id.take(),
                        state: tr.fx_state.take(),
                        bypass: false,
                        sidechain_source: None,
                    });
                }
            }
        }
        // Resolver rutas de audio del arranger en TODAS las versiones; solo la
        // activa se decodifica ahora (las demás se cargan al cambiar de versión).
        let mut arrange_loads: Vec<(u64, String)> = Vec::new();
        for (vi, version) in s.arrangements.iter_mut().enumerate() {
            for src in version.arrangement.sources.iter_mut() {
                if let lanzadera_core::ClipSourceKind::Audio { path, .. } = &mut src.kind {
                    let abs = if std::path::Path::new(path).is_absolute() {
                        path.clone()
                    } else {
                        base_dir.join(&*path).to_string_lossy().into_owned()
                    };
                    *path = abs.clone();
                    if vi == s.active_arrangement {
                        arrange_loads.push((src.id, abs));
                    }
                }
            }
        }
        if let Some(v) = s.arrangements.get(s.active_arrangement) {
            s.arrangement = v.arrangement.clone();
        }
        self.arrange_active_seen
            .store(s.active_arrangement, Ordering::Relaxed);
        self.clear_all_slot_stores();
        self.edit(|st| *st = s);
        for (t, sc) in midi {
            self.sync_midi(t, sc);
        }
        for (t, sc, p) in loads {
            self.request_load(t, sc, p);
        }
        for (source_id, p) in arrange_loads {
            self.request_arrange_load(source_id, p);
        }
        Ok(())
    }

    pub fn load_from_file(&self, path: &str) -> Result<(), String> {
        let json = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        let s = SessionState::from_json(&json)?;
        // Las rutas de audio relativas se resuelven contra la carpeta del proyecto.
        let base_dir = std::path::Path::new(path)
            .parent()
            .filter(|d| !d.as_os_str().is_empty())
            .map(|d| d.to_path_buf())
            .unwrap_or_else(|| std::path::PathBuf::from("."));
        self.install_loaded_state(s, base_dir)
    }
}

// ════════════════════════════════════════════════════════════════════════
//  Modo CHORDS (Library) — dado, locks, pin de muestra y favoritos.
//  Toda la lógica vive aquí para que el controlador y la UI usen exactamente
//  el mismo camino sin depender de caja-core directamente.
// ════════════════════════════════════════════════════════════════════════
impl SessionShared {
    /// Banco de muestras de una celda (rutas relativas, orden estable).
    pub fn chords_bank(&self, pad: usize) -> Vec<String> {
        let pad = pad.min(NUM_PADS - 1);
        let lib = crate::caja_drums::library_state::shared();
        let g = lib.lock().unwrap_or_else(|e| e.into_inner());
        g.lib.bank(pad, g.bank_cap).to_vec()
    }

    /// Índice de la muestra que suena ahora: el del último golpe si ya sonó,
    /// si no el que daría la semilla actual.
    fn chords_index(&self, pad: usize, bank_len: usize) -> Option<usize> {
        if bank_len == 0 {
            return None;
        }
        let idx = self.caja_store.cur_idx[pad].load(Ordering::Relaxed);
        if idx >= 0 && (idx as usize) < bank_len {
            return Some(idx as usize);
        }
        self.kit.seed_sample_index(pad, bank_len)
    }

    /// Muestra que está sonando en la celda (ruta relativa).
    pub fn chords_current_sample(&self, pad: usize) -> Option<String> {
        let pad = pad.min(NUM_PADS - 1);
        let bank = self.chords_bank(pad);
        let i = self.chords_index(pad, bank.len())?;
        bank.get(i).cloned()
    }

    /// Fija una muestra concreta del banco: pin + lock de muestra.
    pub fn chords_pin(&self, pad: usize, rel: &str) -> bool {
        let pad = pad.min(NUM_PADS - 1);
        let bank = self.chords_bank(pad);
        let Some(idx) = bank.iter().position(|r| r == rel) else {
            return false;
        };
        self.kit.set_pin(pad, Some(rel.to_string()));
        self.kit.set_lock(pad, P_SAMPLE, true);
        self.caja_store.pin_idx[pad].store(idx as i32, Ordering::Relaxed);
        self.caja_store.pin_missing[pad].store(false, Ordering::Relaxed);
        let lib = crate::caja_drums::library_state::shared();
        let mut g = lib.lock().unwrap_or_else(|e| e.into_inner());
        g.set_pin(pad, Some((idx, rel.to_string())));
        g.save();
        true
    }

    /// Fija la muestra que está sonando ahora.
    pub fn chords_pin_current(&self, pad: usize) -> Option<String> {
        let rel = self.chords_current_sample(pad)?;
        self.chords_pin(pad, &rel).then_some(rel)
    }

    /// Quita el pin y el lock de muestra.
    pub fn chords_unpin(&self, pad: usize) {
        let pad = pad.min(NUM_PADS - 1);
        self.kit.set_pin(pad, None);
        self.kit.set_lock(pad, P_SAMPLE, false);
        self.caja_store.pin_idx[pad].store(-1, Ordering::Relaxed);
        self.caja_store.pin_missing[pad].store(false, Ordering::Relaxed);
        let lib = crate::caja_drums::library_state::shared();
        let mut g = lib.lock().unwrap_or_else(|e| e.into_inner());
        g.set_pin(pad, None);
        g.save();
    }

    /// Dado: semilla nueva y pin liberado, para que el golpe estrene muestra.
    pub fn chords_roll(&self, pad: usize) {
        self.chords_unpin(pad);
        self.kit.roll_seed(pad.min(NUM_PADS - 1));
    }

    /// Alterna un lock. Al bloquear Muestra se fija el pin; al liberarlo se
    /// quita (0 = Muestra, 1 = Pitch, 2 = Decay, 3 = Filtro).
    pub fn chords_toggle_lock(&self, pad: usize, param: usize) -> bool {
        let on = self.kit.toggle_lock(pad.min(NUM_PADS - 1), param);
        if param == P_SAMPLE {
            if on {
                self.chords_pin_current(pad);
            } else {
                self.chords_unpin(pad);
            }
        }
        on
    }

    /// ALL ROLL: las 25 celdas vuelven a tirar el dado en cada golpe.
    pub fn chords_all_roll(&self) {
        self.kit.set_all_modes(ALL_ROLL);
    }

    /// ALL LOCK: bloquea los 4 parámetros de las 25 celdas y fija la muestra
    /// que está sonando en cada una.
    pub fn chords_all_lock(&self) {
        let mut pins: Vec<Option<(usize, String)>> = Vec::new();
        {
            let lib = crate::caja_drums::library_state::shared();
            let g = lib.lock().unwrap_or_else(|e| e.into_inner());
            for pad in 0..NUM_PADS {
                let bank = g.lib.bank(pad, g.bank_cap);
                pins.push(
                    self.chords_index(pad, bank.len())
                        .and_then(|i| bank.get(i).cloned().map(|rel| (i, rel))),
                );
            }
        }
        self.kit.set_all_modes(ALL_LOCK);
        let lib = crate::caja_drums::library_state::shared();
        let mut g = lib.lock().unwrap_or_else(|e| e.into_inner());
        for (pad, pin) in pins.into_iter().enumerate() {
            let idx = pin.as_ref().map(|(i, _)| *i).unwrap_or(usize::MAX);
            self.caja_store.pin_idx[pad].store(
                if pin.is_some() { idx as i32 } else { -1 },
                Ordering::Relaxed,
            );
            self.caja_store.pin_missing[pad].store(false, Ordering::Relaxed);
            self.kit
                .set_pin(pad, pin.as_ref().map(|(_, rel)| rel.clone()));
            g.set_pin(pad, pin);
        }
        g.save();
    }

    /// "Todos 4c": alterna el re-dado cada `bars` compases en todas las
    /// celdas. Devuelve el rate resultante (0 = OFF).
    pub fn chords_toggle_rate(&self, bars: u8) -> u8 {
        let cfg = self.kit.snapshot_cfg();
        let all = cfg.iter().all(|c| c.rate == bars);
        let next = if all { 0 } else { bars };
        self.kit.set_all_rates(next);
        next
    }

    // ── Favoritos de muestras ─────────────────────────────────────────

    pub fn chords_toggle_favorite(&self, rel: &str) -> bool {
        let lib = crate::caja_drums::library_state::shared();
        let on = lib
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .toggle_fav(rel);
        on
    }

    pub fn chords_is_favorite(&self, rel: &str) -> bool {
        let lib = crate::caja_drums::library_state::shared();
        let fav = lib.lock().unwrap_or_else(|e| e.into_inner()).is_fav(rel);
        fav
    }

    pub fn chords_favorites(&self) -> Vec<String> {
        let lib = crate::caja_drums::library_state::shared();
        let list = lib.lock().unwrap_or_else(|e| e.into_inner()).favs.clone();
        list
    }
}

#[cfg(test)]
mod chords_shared_tests {
    use super::*;

    #[test]
    fn sin_banco_no_hay_muestra_que_fijar() {
        let shared = SessionShared::new();
        assert!(shared.chords_current_sample(0).is_none());
        assert!(shared.chords_pin_current(0).is_none());
        // No debe entrar en pánico ni dejar el pin marcado.
        assert_eq!(shared.caja_store.pin_idx[0].load(Ordering::Relaxed), -1);
    }

    #[test]
    fn fijar_una_muestra_activa_el_lock_de_muestra() {
        let shared = SessionShared::new();
        // El banco real lo llena el loader; aquí solo se verifica el camino
        // de lock/unlock sobre el kit.
        // El kit arranca en ALL LOCK: fijamos un punto de partida conocido.
        shared.chords_all_roll();
        assert!(shared.chords_toggle_lock(1, P_SAMPLE));
        assert!(caja_core::kit::is_lock(
            shared.kit.snapshot_live()[1].mode,
            P_SAMPLE
        ));
        assert!(!shared.chords_toggle_lock(1, P_SAMPLE));
        assert!(!caja_core::kit::is_lock(
            shared.kit.snapshot_live()[1].mode,
            P_SAMPLE
        ));
    }

    #[test]
    fn all_lock_y_all_roll_cambian_el_modo_global() {
        let shared = SessionShared::new();
        shared.chords_all_lock();
        assert!(shared
            .kit
            .snapshot_live()
            .iter()
            .all(|l| l.mode == ALL_LOCK));
        shared.chords_all_roll();
        assert!(shared
            .kit
            .snapshot_live()
            .iter()
            .all(|l| l.mode == ALL_ROLL));
    }

    #[test]
    fn el_rate_se_alterna_entre_cero_y_cuatro_compases() {
        let shared = SessionShared::new();
        shared.kit.set_all_rates(0); // parte de OFF, sin depender del default
        assert_eq!(shared.chords_toggle_rate(4), 4);
        assert!(shared.kit.snapshot_cfg().iter().all(|c| c.rate == 4));
        assert_eq!(shared.chords_toggle_rate(4), 0);
        assert!(shared.kit.snapshot_cfg().iter().all(|c| c.rate == 0));
    }
}

/// MCD sin allocaciones; mismo cálculo que usa el motor de audio para alinear
/// el quantize de grabación con el ciclo de Groove Machine.
fn gcd_u64(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        let t = b;
        b = a % b;
        a = t;
    }
    a.max(1)
}

#[cfg(test)]
mod groove_preset_tests {
    use super::*;

    #[test]
    fn guardar_listar_cargar_y_borrar_preset() {
        let shared = SessionShared::new();
        shared.save_groove_preset("  Funk A  ").unwrap();
        assert_eq!(shared.list_groove_presets(), vec!["Funk A".to_string()]);
        // Mismo nombre sin distinguir mayúsculas: reemplaza, no duplica.
        shared.save_groove_preset("funk a").unwrap();
        assert_eq!(shared.list_groove_presets().len(), 1);
        assert!(shared.load_groove_preset("FUNK A").is_ok());
        assert!(shared.load_groove_preset("no existe").is_err());
        assert!(shared.save_groove_preset("   ").is_err());
        shared.delete_groove_preset("Funk A").unwrap();
        assert!(shared.list_groove_presets().is_empty());
        assert!(shared.delete_groove_preset("Funk A").is_err());
    }

    #[test]
    fn presets_viajan_en_el_json_del_proyecto() {
        let shared = SessionShared::new();
        shared.save_groove_preset("Intro").unwrap();
        let json = shared.state.lock().unwrap().to_json();
        let back = SessionState::from_json(&json).unwrap();
        assert_eq!(back.groove_presets.len(), 1);
        assert_eq!(back.groove_presets[0].name, "Intro");
    }

    #[test]
    fn vaciar_slot_no_borra_el_preset_global() {
        let shared = SessionShared::new();
        shared
            .save_groove_preset_slot_named(0, "Bajo funky")
            .unwrap();
        assert!(shared.clear_groove_preset_slot(0).is_ok());
        assert!(shared.state.lock().unwrap().groove_preset_slots[0].is_none());
        assert!(shared
            .list_groove_presets()
            .iter()
            .any(|n| n == "Bajo funky"));
        assert!(shared.load_groove_preset("Bajo funky").is_ok());
    }

    #[test]
    fn peticiones_mk3_de_presets_se_acumulan_y_se_consumen_una_vez() {
        let shared = SessionShared::new();

        shared.request_mk3_preset_load(0);
        shared.request_mk3_preset_load(0); // Repetir el mismo slot no duplica el bit.
        shared.request_mk3_preset_load(3);
        shared.request_mk3_preset_save(2);

        assert_eq!(
            shared.take_mk3_preset_requests(),
            (0b0000_1001, 0b0000_0100)
        );
        assert_eq!(shared.take_mk3_preset_requests(), (0, 0));

        // Slots fuera de rango se ignoran.
        shared.request_mk3_preset_load(8);
        shared.request_mk3_preset_save(usize::MAX);
        assert_eq!(shared.take_mk3_preset_requests(), (0, 0));
    }

    #[test]
    fn slots_mk3_se_conservan_al_serializar_la_sesion() {
        let shared = SessionShared::new();
        shared.save_groove_preset_slot(0).unwrap();
        shared.save_groove_preset_slot(7).unwrap();

        let json = shared.state.lock().unwrap().to_json();
        let restored = SessionState::from_json(&json).unwrap();

        assert_eq!(
            restored.groove_preset_slots[0].as_deref(),
            Some("MK3 Slot 1")
        );
        assert_eq!(
            restored.groove_preset_slots[7].as_deref(),
            Some("MK3 Slot 8")
        );
        assert_eq!(restored.groove_preset_active, 7);
        assert!(restored
            .groove_presets
            .iter()
            .any(|preset| preset.name == "MK3 Slot 1"));
        assert!(restored
            .groove_presets
            .iter()
            .any(|preset| preset.name == "MK3 Slot 8"));
    }
}

impl SessionShared {
    /// Publica la lista de parámetros del plugin para la UI.
    /// Formato compatible con `Track::plugin_params`: (id, nombre, valor 0..1).
    pub fn set_plugin_params(&self, t: usize, params: Vec<(String, String, f32)>) {
        self.edit(|st| {
            if let Some(tr) = st.tracks.get_mut(t) {
                tr.plugin_params = params.clone();
            }
            st.set_remote_device_params(t, lanzadera_core::remote::DeviceRef::Instrument, params);
        });
    }

    /// Publica catálogo de parámetros de un dispositivo de cadena (Note FX / FX).
    pub fn set_chain_plugin_params(
        &self,
        t: usize,
        device: lanzadera_core::remote::DeviceRef,
        params: Vec<(String, String, f32)>,
    ) {
        self.edit(|st| {
            st.set_remote_device_params(t, device, params);
        });
    }

    /// Envía un cambio de parámetro al hilo de audio sin pasar por el reductor
    /// de sesión completo. Usa `live_rx`, que ya es un canal SPSC.
    pub fn queue_plugin_param(&self, track: usize, param_idx: usize, value: f32) {
        let cmd = ControlCmd::SetPluginParam {
            track: track as u8,
            param_idx: param_idx as u8,
            value,
        };
        self.push_live(cmd);
    }

    /// Encola un comando estructural de remote controls (aplicar desde UI/control thread).
    pub fn queue_remote_cmd(&self, cmd: RemoteCmd) {
        if let Ok(mut q) = self.remote_queue.lock() {
            q.push_back(cmd);
        }
    }

    /// Encola un comando de modulación (aplicar desde UI/control thread).
    pub fn queue_mod_cmd(&self, cmd: ModCmd) {
        if let Ok(mut q) = self.mod_queue.lock() {
            q.push_back(cmd);
        }
    }

    /// Aplica comandos de modulación pendientes. Publica el snapshot de audio
    /// con el parche compilado; el motor solo lo lee, nunca escribe aquí.
    pub fn drain_mod_cmds(&self) {
        let cmds: Vec<ModCmd> = {
            let Ok(mut q) = self.mod_queue.lock() else {
                return;
            };
            q.drain(..).collect()
        };
        if cmds.is_empty() {
            return;
        }
        self.edit(|st| {
            for cmd in cmds {
                st.apply_mod_cmd(cmd);
            }
        });
    }

    /// Aplica comandos remotos pendientes y encola updates de parámetros al audio.
    pub fn drain_remote_cmds(&self) {
        let cmds: Vec<RemoteCmd> = {
            let Ok(mut q) = self.remote_queue.lock() else {
                return;
            };
            q.drain(..).collect()
        };
        if cmds.is_empty() {
            return;
        }
        let mut updates: Vec<RemoteParamUpdate> = Vec::new();
        self.edit(|st| {
            for cmd in cmds {
                updates.extend(st.apply_remote_cmd(cmd));
            }
        });
        for u in updates {
            self.queue_plugin_param_by_id(u);
        }
    }

    /// Resuelve un update de remote control y lo envía al audio.
    /// Instrumento: usa el camino existente por param_idx (compat).
    /// Note FX / FX: encola mensaje por ID nativo en param_rx.
    pub fn queue_plugin_param_by_id(&self, upd: RemoteParamUpdate) {
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let track = upd.track.min(st.tracks.len().saturating_sub(1));
        let Some(tr) = st.tracks.get(track) else {
            return;
        };
        let value = upd.value.clamp(0.0, 1.0);
        match &upd.device {
            DeviceRef::Instrument => {
                if tr.kind != lanzadera_core::TrackKind::Instrument {
                    return;
                }
                let Some(idx) = tr
                    .plugin_params
                    .iter()
                    .position(|(id, _, _)| id == &upd.param_id)
                else {
                    return;
                };
                drop(st);
                self.set_plugin_param(track, idx, value);
                self.queue_plugin_param(track, idx, value);
            }
            DeviceRef::NoteFx { slot_uid } => {
                let Some(slot) = tr
                    .note_fx_chain
                    .iter()
                    .position(|s| &s.slot_uid == slot_uid)
                else {
                    return;
                };
                let Ok(pid) = upd.param_id.parse::<u32>() else {
                    return;
                };
                drop(st);
                self.edit(|st| {
                    let Some(tr) = st.tracks.get_mut(track) else {
                        return;
                    };
                    if let Some(c) = tr.remote_controls.container_mut(DeviceRef::NoteFx {
                        slot_uid: *slot_uid,
                    }) {
                        if let Some((_, _, pv)) =
                            c.params.iter_mut().find(|(id, _, _)| id == &upd.param_id)
                        {
                            *pv = value;
                        }
                    }
                });
                let _ = self.param_rx.push(ParamMsg {
                    track: track as u8,
                    dev_kind: ParamDevKind::NoteFx as u8,
                    slot: slot.min(255) as u8,
                    _pad: 0,
                    slot_uid: *slot_uid,
                    param_id: pid,
                    value_bits: value.to_bits(),
                });
            }
            DeviceRef::Fx { slot_uid } => {
                let Some(slot) = tr.fx_chain.iter().position(|s| &s.slot_uid == slot_uid) else {
                    return;
                };
                let Ok(pid) = upd.param_id.parse::<u32>() else {
                    return;
                };
                drop(st);
                self.edit(|st| {
                    let Some(tr) = st.tracks.get_mut(track) else {
                        return;
                    };
                    if let Some(c) = tr.remote_controls.container_mut(DeviceRef::Fx {
                        slot_uid: *slot_uid,
                    }) {
                        if let Some((_, _, pv)) =
                            c.params.iter_mut().find(|(id, _, _)| id == &upd.param_id)
                        {
                            *pv = value;
                        }
                    }
                });
                let _ = self.param_rx.push(ParamMsg {
                    track: track as u8,
                    dev_kind: ParamDevKind::Fx as u8,
                    slot: slot.min(255) as u8,
                    _pad: 0,
                    slot_uid: *slot_uid,
                    param_id: pid,
                    value_bits: value.to_bits(),
                });
            }
        }
    }
}

// M5 write/touch/latch: grabar automatización mientras `s.playing`.
fn record_automation(
    shared: &SessionShared,
    st: &mut lanzadera_core::SessionState,
    cmd: ControlCmd,
    tick: u64,
) {
    use lanzadera_core::arrangement::Curve;
    use lanzadera_core::remote::DeviceRef;
    use lanzadera_core::{AutomationMode, AutomationTarget, ParamTarget};

    // Soltar control cierra `touching` incluso si transporte está parado.
    if matches!(cmd, ControlCmd::AutomationTouchEnd) {
        for tr in &mut st.tracks {
            for lane in &mut tr.automation {
                lane.touching = false;
            }
        }
        // también en automatización de clips (ClipSource)
        for src in &mut st.arrangement.sources {
            for lane in &mut src.automation {
                lane.touching = false;
            }
        }
        return;
    }
    if !st.playing {
        return;
    }

    let (track_opt, target, value): (Option<usize>, AutomationTarget, f32) = match cmd {
        ControlCmd::SetVolume { track, value } => (
            Some(resolve_track(st, track)),
            AutomationTarget::Volume,
            value,
        ),
        ControlCmd::SetPan { track, value } => {
            (Some(resolve_track(st, track)), AutomationTarget::Pan, value)
        }
        ControlCmd::SetSend { track, send, value } => (
            Some(resolve_track(st, track)),
            AutomationTarget::Send(send),
            value,
        ),
        ControlCmd::SetMasterVol { value } => (None, AutomationTarget::MasterVolume, value),
        ControlCmd::SetGrooveMasterVol { value } => (None, AutomationTarget::GrooveMaster, value),
        ControlCmd::SetGrooveFxPitch { value } => (None, AutomationTarget::GrooveFxPitch, value),
        ControlCmd::SetGrooveFxFilter { value } => (None, AutomationTarget::GrooveFxFilter, value),
        ControlCmd::SetGrooveFxPerform { value } => {
            (None, AutomationTarget::GrooveFxPerform, value)
        }
        ControlCmd::SetTempo { bpm } => (None, AutomationTarget::Tempo, bpm),
        ControlCmd::SetPluginParam {
            track,
            param_idx,
            value,
        } => {
            let t = (track as usize).min(st.tracks.len().saturating_sub(1));
            let param_id = st
                .tracks
                .get(t)
                .and_then(|tr| tr.plugin_params.get(param_idx as usize))
                .map(|(id, _, _)| id.clone())
                .unwrap_or_else(|| param_idx.to_string());
            (
                Some(t),
                AutomationTarget::Plugin(ParamTarget {
                    device: DeviceRef::Instrument,
                    param_id,
                    slot: 0,
                }),
                value,
            )
        }
        ControlCmd::DeviceParam { param, value } => (
            Some(st.selected_track.min(st.tracks.len().saturating_sub(1))),
            AutomationTarget::Macro(param),
            value.clamp(0.0, 1.0),
        ),
        _ => return,
    };

    let snapped = st.arrangement.snap_tick(tick);
    let global_tracks = if track_opt.is_none() {
        vec![0]
    } else {
        track_opt.clone().into_iter().collect()
    };

    // Lote 2: grabar automatización en ClipSource durante captura (modo clip automation).
    // IMPORTANTE: ClipSource.automation se evalúa en ticks LOCALES al clip
    // (local = tick_global - clip.start_tick + clip.content_offset_tick).
    if shared.write_clip_automation.load(Ordering::Relaxed)
        && shared.arranger_capture.load(Ordering::Relaxed)
    {
        for track in &global_tracks {
            // buscar clip capturado activo en esta pista
            let mut clip_id = 0u64;
            for sc in 0..lanzadera_core::MAX_SCENES {
                let id = shared.active_capture[*track * lanzadera_core::MAX_SCENES + sc]
                    .load(Ordering::Relaxed);
                if id != 0 {
                    clip_id = id;
                    break;
                }
            }
            if clip_id == 0 {
                continue;
            }
            let Some(arr_clip) = st.arrangement.clip(clip_id).cloned() else {
                continue;
            };
            let local_tick = tick
                .saturating_sub(arr_clip.start_tick)
                .saturating_add(arr_clip.content_offset_tick);
            let local_snapped = st.arrangement.snap_tick(local_tick);
            let Some(src) = st.arrangement.source_mut(arr_clip.source_id) else {
                continue;
            };
            // asegurar lane
            if !src.automation.iter().any(|l| l.target == target) {
                let mut lane = lanzadera_core::AutomationLane::new(target.clone());
                lane.mode = AutomationMode::Write;
                src.automation.push(lane);
            }
            for lane in &mut src.automation {
                if lane.target != target {
                    continue;
                }
                match lane.mode {
                    AutomationMode::Write => add_point(lane, local_snapped, value, Curve::Linear),
                    AutomationMode::Touch => {
                        lane.touching = true;
                        add_point(lane, local_snapped, value, Curve::Linear);
                    }
                    AutomationMode::Latch => {
                        lane.latch_active = true;
                        add_point(lane, local_snapped, value, Curve::Linear);
                    }
                    _ => continue,
                }
            }
        }
        return;
    }

    for track in global_tracks {
        let Some(tr) = st.tracks.get_mut(track) else {
            continue;
        };
        for lane in &mut tr.automation {
            if lane.target != target {
                continue;
            }
            match lane.mode {
                AutomationMode::Write => add_point(lane, snapped, value, Curve::Linear),
                AutomationMode::Touch => {
                    lane.touching = true;
                    add_point(lane, snapped, value, Curve::Linear);
                }
                AutomationMode::Latch => {
                    lane.latch_active = true;
                    add_point(lane, snapped, value, Curve::Linear);
                }
                _ => continue,
            }
        }
    }
}

fn add_point(
    lane: &mut lanzadera_core::AutomationLane,
    tick: u64,
    value: f32,
    curve: lanzadera_core::arrangement::Curve,
) {
    lane.points.retain(|p| p.tick != tick);
    lane.points
        .push(lanzadera_core::arrangement::AutomationPoint { tick, value, curve });
    lane.points.sort_by_key(|p| p.tick);
}

fn resolve_track(st: &lanzadera_core::SessionState, track: u8) -> usize {
    let t = if track == lanzadera_core::control::TRACK_CURSOR {
        st.selected_track
    } else {
        track as usize
    };
    t.min(st.tracks.len().saturating_sub(1))
}

#[cfg(test)]
mod automation_record_tests {
    use super::*;
    use lanzadera_core::{AutomationLane, AutomationMode, AutomationTarget};

    fn shared_with_lane(mode: AutomationMode) -> std::sync::Arc<SessionShared> {
        let s = SessionShared::new();
        s.edit(|st| {
            st.playing = true;
            st.tracks[0]
                .automation
                .push(AutomationLane::new(AutomationTarget::Volume));
            st.tracks[0].automation[0].mode = mode;
        });
        s
    }

    #[test]
    fn touch_graba_y_cierra_touching() {
        let s = shared_with_lane(AutomationMode::Touch);
        s.apply_control(ControlCmd::SetVolume {
            track: 0,
            value: 0.3,
        });
        s.apply_control(ControlCmd::AutomationTouchEnd);
        let st = s.state.lock().unwrap();
        let lane = &st.tracks[0].automation[0];
        assert!(!lane.touching);
        assert!(!lane.points.is_empty());
    }

    #[test]
    fn latch_graba_y_queda_latched_tras_soltar() {
        let s = shared_with_lane(AutomationMode::Latch);
        s.apply_control(ControlCmd::SetVolume {
            track: 0,
            value: 0.3,
        });
        s.apply_control(ControlCmd::AutomationTouchEnd);
        let st = s.state.lock().unwrap();
        let lane = &st.tracks[0].automation[0];
        assert!(lane.latch_active);
        assert!(!lane.points.is_empty());
    }
}

/// Grabar en el arrange sobrescribe lo que hubiera debajo (como Bitwig). Pon `false` para
/// conservar los clips anteriores aunque se solapen.
const CAPTURE_OVERWRITES: bool = true;

fn capture_scene_length(st: &lanzadera_core::SessionState, scene: usize) -> u64 {
    let mut scene_len = lanzadera_core::TICKS_PER_BAR;
    let mut any = false;
    for tr in &st.tracks {
        if let Some(Some(c)) = tr.clips.get(scene) {
            any = true;
            let src_len = c.effective_loop_ticks();
            let repeats = if c.loop_count == 0 {
                1
            } else {
                c.loop_count as u64 + 1
            };
            let clip_total = src_len.saturating_mul(repeats).max(1);
            scene_len = if !any {
                clip_total
            } else {
                lanzadera_core::arrangement::lcm_ticks(scene_len, clip_total)
                    .unwrap_or(scene_len.max(clip_total))
            };
        }
    }
    if any {
        scene_len.max(1)
    } else {
        lanzadera_core::TICKS_PER_BAR
    }
}

fn capture_loop_covering(length_tick: u64, loop_length_tick: u64) -> u32 {
    let covering = length_tick
        .max(1)
        .div_ceil(loop_length_tick.max(1))
        .saturating_sub(1);
    covering.min(u32::MAX as u64) as u32
}

#[cfg(test)]
mod gm4_arranger_capture_tests {
    use super::*;
    use lanzadera_core::groove::{GrooveCell, PatternBlock, PatternOrigin, PatternSequenceClip};

    #[test]
    fn apply_arranger_capture_conserva_groove_pattern_sequence() {
        let shared = SessionShared::new();
        shared.arranger_capture.store(true, Ordering::Relaxed);
        let pattern_id = shared.edit(|st| {
            st.tracks[0].name = "Groove".into();
            let id = st.groove_pattern_bank.alloc_pattern("Snare");
            st.groove_pattern_bank.patterns[0].set_cell(
                3,
                4,
                GrooveCell {
                    vel: 90,
                    ghost: true,
                },
            );
            let mut clip = lanzadera_core::Clip::default();
            clip.name = "groove".into();
            clip.groove_sequence = Some(PatternSequenceClip {
                length_ticks: lanzadera_core::TICKS_PER_BAR,
                blocks: vec![PatternBlock {
                    pattern_id: id,
                    start_tick: 0,
                    length_ticks: lanzadera_core::TICKS_PER_BAR,
                    repeats: 1,
                    transpose: 0,
                    muted: false,
                    content_offset_tick: 0,
                }],
                ..Default::default()
            });
            st.tracks[0].clips[0] = Some(clip);
            id
        });
        shared.apply_arranger_capture(crate::capture::CaptureEvent {
            track: 0,
            scene: 0,
            at_tick: 1920,
            kind: crate::capture::CAPTURE_START,
        });
        let st = shared.state.lock().unwrap();
        assert_eq!(st.arrangement.clips.len(), 1);
        let c = &st.arrangement.clips[0];
        assert_eq!(c.start_tick, 1920);
        assert_eq!(c.length_tick, lanzadera_core::TICKS_PER_BAR);
        let src = st.arrangement.source(c.source_id).unwrap();
        match &src.kind {
            lanzadera_core::ClipSourceKind::GroovePatternSequence {
                sequence,
                length_tick,
            } => {
                assert_eq!(*length_tick, lanzadera_core::TICKS_PER_BAR);
                assert_eq!(sequence.blocks[0].pattern_id, pattern_id);
                assert_eq!(sequence.origin, PatternOrigin::FromScene);
            }
            other => panic!("capture no debe applanarse a MIDI/audio: {other:?}"),
        }
    }

    #[test]
    fn captura_copia_la_automatizacion_del_clip_al_arranger() {
        use lanzadera_core::arrangement::Curve;
        use lanzadera_core::AutomationTarget;
        let shared = SessionShared::new();
        shared.arranger_capture.store(true, Ordering::Relaxed);
        shared.edit(|st| {
            let mut clip = lanzadera_core::Clip::default();
            clip.set_automation_point(AutomationTarget::Volume, 0, 0.2, Curve::Linear);
            clip.set_automation_point(AutomationTarget::Volume, 960, 0.9, Curve::Linear);
            st.tracks[0].clips[0] = Some(clip);
        });
        shared.apply_arranger_capture(crate::capture::CaptureEvent {
            track: 0,
            scene: 0,
            at_tick: 1920,
            kind: crate::capture::CAPTURE_START,
        });
        let st = shared.state.lock().unwrap();
        let c = &st.arrangement.clips[0];
        let src = st.arrangement.source(c.source_id).unwrap();
        assert_eq!(src.automation.len(), 1);
        assert_eq!(src.automation[0].target, AutomationTarget::Volume);
        assert_eq!(src.automation[0].points.len(), 2);
        assert_eq!(src.automation[0].points[1].value, 0.9);
    }

    #[test]
    fn captura_mantiene_launcher_y_cierra_clips_al_parar() {
        use lanzadera_core::TrackSourceMode;
        let shared = SessionShared::new();
        shared.arranger_capture.store(true, Ordering::Relaxed);
        shared.edit(|st| {
            st.tracks[0].clips[0] = Some(lanzadera_core::Clip::default());
            st.tracks[0].clips[1] = Some(lanzadera_core::Clip::default());
        });
        let ev = |scene: u8, at_tick: u64, kind: u8| crate::capture::CaptureEvent {
            track: 0,
            scene,
            at_tick,
            kind,
        };
        shared.apply_arranger_capture(ev(0, 1920, crate::capture::CAPTURE_START));
        // Lanzar otra escena en la misma pista cierra el clip anterior en ese instante.
        shared.apply_arranger_capture(ev(1, 3840, crate::capture::CAPTURE_START));
        {
            let st = shared.state.lock().unwrap();
            assert_eq!(st.tracks[0].source_mode, TrackSourceMode::Launcher);
            assert_eq!(st.arrangement.clips.len(), 2);
            let first = st
                .arrangement
                .clips
                .iter()
                .find(|c| c.start_tick == 1920)
                .unwrap();
            assert_eq!(first.length_tick, 1920);
        }
        // Stop/desarmar: cierra el clip abierto con el último tick publicado. Como en Bitwig,
        // la pista sigue en Launcher hasta «Switch playback to Arranger».
        shared.capture_tick.store(7680, Ordering::Relaxed);
        shared.finish_arranger_capture();
        let st = shared.state.lock().unwrap();
        let second = st
            .arrangement
            .clips
            .iter()
            .find(|c| c.start_tick == 3840)
            .unwrap();
        assert_eq!(second.length_tick, 3840);
        assert_eq!(st.tracks[0].source_mode, TrackSourceMode::Launcher);
    }
}

#[cfg(test)]
mod gm6_groove_arm_record_tests {
    use super::*;

    #[test]
    fn control_record_arm_groove_emits_pattern_sequence_clip() {
        let shared = SessionShared::new();
        shared.edit(|st| {
            st.tracks[0].name = "Groove".into();
        });
        shared.apply_control(ControlCmd::ToggleArm { track: 0 });
        shared.apply_control(ControlCmd::Record);
        shared
            .transport_ticks
            .store(lanzadera_core::TICKS_PER_BAR * 4, Ordering::Relaxed);
        shared.groove.select_pattern(2);
        shared.apply_control(ControlCmd::SetGrooveFxPitch { value: 0.8 });
        shared.apply_control(ControlCmd::Record);
        let st = shared.state.lock().unwrap();
        assert!(st.tracks[0].arm);
        let clip = st.tracks[0].clips[st.selected_scene].as_ref().unwrap();
        let seq = clip.groove_sequence.as_ref().unwrap();
        assert_eq!(clip.state, lanzadera_core::ClipState::Playing);
        assert!(!st.recording);
        assert!(!seq.blocks.is_empty());
        assert!(seq
            .automation
            .iter()
            .any(|l| l.target == lanzadera_core::AutomationTarget::GrooveFxPitch));
        assert!(seq.events.iter().any(|e| matches!(
            e,
            lanzadera_core::groove::GrooveEvent::PatternBoundary { .. }
        )));
        assert!(!st.groove_pattern_bank.patterns.is_empty());
    }

    #[test]
    fn launch_scene_armed_groove_records_variations_and_loops() {
        let shared = SessionShared::new();
        shared.edit(|st| {
            st.tracks[0].name = "Groove".into();
            st.tracks[0].arm = true;
            st.quantize = lanzadera_core::Quantize::Immediate;
        });
        // The scene launch arms recording through the core reducer, not through
        // a direct `Record` command.
        shared.apply_control(ControlCmd::LaunchScene { scene: 1 });
        assert!(
            shared.groove.is_recording(),
            "LaunchScene must start Groove recording"
        );
        assert_eq!(shared.groove.recording_target(), Some((0, 1)));
        {
            let st = shared.state.lock().unwrap();
            let audio = lanzadera_core::SessionAudio::from_state(&st);
            assert!(
                !audio.clip_meta(0, 1).exists,
                "un clip Groove en grabación no debe lanzarse"
            );
        }

        shared
            .transport_ticks
            .store(2 * lanzadera_core::TICKS_PER_BAR, Ordering::Relaxed);
        shared.apply_control(ControlCmd::SetMasterVol { value: 0.5 }); // syncs tick
        shared.groove.select_pattern(2);
        shared
            .transport_ticks
            .store(4 * lanzadera_core::TICKS_PER_BAR, Ordering::Relaxed);
        shared.apply_control(ControlCmd::Record);
        assert!(!shared.groove.is_recording());

        let st = shared.state.lock().unwrap();
        assert!(!st.recording);
        let clip = st.tracks[0].clips[1]
            .as_ref()
            .expect("recorded clip in slot");
        assert_eq!(clip.state, lanzadera_core::ClipState::Playing);
        let seq = clip
            .groove_sequence
            .as_ref()
            .expect("PatternSequenceClip stored");
        assert!(seq.loop_);
        assert_eq!(seq.length_ticks, 8 * lanzadera_core::TICKS_PER_BAR);
        let ids: Vec<_> = seq.blocks.iter().map(|b| b.pattern_id).collect();
        assert!(ids.len() >= 2, "pattern variation blocks: {ids:?}");
        assert!(
            ids.windows(2).any(|w| w[0] != w[1]),
            "pattern actually switched: {ids:?}"
        );
        assert!(st
            .groove_pattern_bank
            .patterns
            .iter()
            .any(|p| ids.contains(&p.id)));
        assert!(st
            .tracks
            .iter()
            .filter(|t| lanzadera_core::track::is_groove_track(t))
            .all(|t| t.clips.iter().flatten().all(|c| !matches!(
                c.state,
                lanzadera_core::ClipState::Recording | lanzadera_core::ClipState::RecQueued
            ))));
        // El estado que consume el hilo de audio debe lanzar el clip grabado con
        // su propia duración y su primer `PatternId`, no con el Groove global.
        let audio = lanzadera_core::SessionAudio::from_state(&st);
        let meta = audio.clip_meta(0, 1);
        assert!(meta.exists);
        assert!(meta.groove);
        assert_eq!(meta.groove_loop_ticks, seq.length_ticks as u32);
        assert_eq!(meta.groove_pattern_id, seq.blocks[0].pattern_id);
        drop(st);
        assert!(
            shared.caja_sched.slot_schedule(0, 1).is_some(),
            "el clip grabado publica su calendario por ranura"
        );
    }

    #[test]
    fn groove_slot_schedule_switches_pattern_hits_at_boundary() {
        let shared = SessionShared::new();
        shared.edit(|st| {
            st.tracks[0].name = "Groove".into();
            st.tracks[0].arm = true;
            st.quantize = lanzadera_core::Quantize::Immediate;
        });
        // Patrón 2 vacío salvo un golpe inequívoco en el paso 15; patrón 1 conserva
        // su groove inicial. Así se puede distinguir qué patrón suena en cada mitad.
        shared.groove.clear_pattern(1);
        shared.select_groove_pattern(1);
        shared.groove.toggle_cell(0, 15);
        shared.select_groove_pattern(0);

        shared.apply_control(ControlCmd::LaunchScene { scene: 0 });
        shared
            .transport_ticks
            .store(4 * lanzadera_core::TICKS_PER_BAR, Ordering::Relaxed);
        shared.select_groove_pattern(1);
        shared
            .transport_ticks
            .store(8 * lanzadera_core::TICKS_PER_BAR, Ordering::Relaxed);
        shared.apply_control(ControlCmd::Record);

        let sch = shared
            .caja_sched
            .slot_schedule(0, 0)
            .expect("calendario de la ranura grabada");
        let bar = lanzadera_core::TICKS_PER_BAR as u16;
        let hits = sch.hits();
        assert!(
            hits.iter().any(|h| h.tick < 4 * bar),
            "el patrón 1 suena al inicio"
        );
        assert!(
            hits.iter().any(|h| h.tick >= 4 * bar),
            "el patrón 2 suena tras el cambio"
        );
        let step15 = (15 * lanzadera_core::groove::GROOVE_TICKS_PER_STEP as u16) as u16;
        for h in hits.iter().filter(|h| h.tick >= 4 * bar) {
            assert_eq!(
                h.tick % bar,
                step15,
                "solo el patrón 2 (paso 15) debe sonar en la segunda mitad, no el patrón 1"
            );
        }
    }

    #[test]
    fn editing_groove_pattern_updates_shared_clip_schedule() {
        let shared = SessionShared::new();
        shared.edit(|st| {
            st.tracks[0].name = "Groove".into();
            st.tracks[0].arm = true;
            st.quantize = lanzadera_core::Quantize::Immediate;
        });
        shared.apply_control(ControlCmd::LaunchScene { scene: 0 });
        shared.apply_control(ControlCmd::Record);
        let pattern_id = {
            let st = shared.state.lock().unwrap();
            st.tracks[0].clips[0]
                .as_ref()
                .and_then(|c| c.groove_sequence.as_ref())
                .and_then(|s| s.blocks.first())
                .map(|b| b.pattern_id)
                .expect("recorded block")
        };
        let pad = 23usize;
        let step = 15usize;
        let was_on = shared.groove.snapshot().pattern.cell[pad][step].on();
        shared.groove.toggle_cell(pad, step);
        shared.sync_groove_bank();
        {
            let st = shared.state.lock().unwrap();
            let pat = st
                .groove_pattern_bank
                .pattern(pattern_id)
                .expect("shared bank pattern");
            assert_eq!(
                pat.cell_at(pad, step).on(),
                !was_on,
                "edit lands in the shared bank"
            );
        }
        let sch = shared
            .caja_sched
            .slot_schedule(0, 0)
            .expect("slot schedule republished");
        assert_eq!(
            sch.hits()
                .iter()
                .any(|h| h.tick == (step as u64 * 120) as u16),
            !was_on,
            "edited clip schedule follows the shared pattern"
        );
    }

    /// Reproduction path: once the recorded clip is launched, `ClipEngine`
    /// must expose it as the active Groove slot and the Caja scheduler must
    /// play the per-slot calendar (pattern 1 then pattern 2). The global
    /// Groove Machine calendar must never double the clip.
    #[test]
    fn launched_groove_clip_uses_slot_calendar_and_not_global() {
        use crate::caja_drums::CajaScheduler;

        let shared = SessionShared::new();
        shared.caja_sched.enabled.store(true, Ordering::Relaxed);
        shared.edit(|st| {
            st.tracks[0].name = "Groove".into();
            st.tracks[0].arm = true;
            st.quantize = lanzadera_core::Quantize::Immediate;
        });
        // Two unmistakable patterns: pattern 1 = pad 3 on step 0, pattern 2 =
        // pad 7 on step 0. Any overlap between them is audible in the test.
        shared.groove.clear_pattern(0);
        shared.groove.select_pattern(0);
        shared.groove.toggle_cell(3, 0);
        shared.groove.clear_pattern(1);
        shared.groove.select_pattern(1);
        shared.groove.toggle_cell(7, 0);
        shared.groove.select_pattern(0);

        shared.apply_control(ControlCmd::LaunchScene { scene: 0 });
        shared
            .transport_ticks
            .store(2 * lanzadera_core::TICKS_PER_BAR, Ordering::Relaxed);
        shared.select_groove_pattern(1); // recorded boundary at bar 2
        shared
            .transport_ticks
            .store(4 * lanzadera_core::TICKS_PER_BAR, Ordering::Relaxed);
        shared.apply_control(ControlCmd::Record);

        let audio = {
            let st = shared.state.lock().unwrap();
            lanzadera_core::SessionAudio::from_state(&st)
        };
        // `sync_groove_recording` queued a LaunchClip: drain it in the engine.
        let mut engine = crate::clip_engine::ClipEngine::new(48_000.0);
        engine.set_groove_loop_ticks(shared.caja_sched.groove_loop_ticks.load(Ordering::Relaxed));
        let mut events = Vec::new();
        engine.process(&audio, &shared.trig_rx, &mut events, 1);
        assert_eq!(
            engine.active_groove_slot(&audio),
            Some((0, 0)),
            "el clip Groove lanzado debe poseer la salida de Caja"
        );

        let mut sched = CajaScheduler::new(shared.caja_sched.clone(), 48_000.0);
        let bar_beats = (lanzadera_core::TICKS_PER_BAR / lanzadera_core::PPQ as u64) as f64;
        let triggers_at = |sched: &mut CajaScheduler, bars: u64| {
            let song_beats = bars as f64 * bar_beats;
            let trigs = sched.process_with_slot(64, true, 120.0, song_beats, Some((0, 0)));
            trigs
                .iter()
                .filter(|t| t.2 > 0.0)
                .map(|t| t.1)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            triggers_at(&mut sched, 0),
            vec![3],
            "bar 1 = pattern 1 (pad 3)"
        );
        assert!(
            !triggers_at(&mut sched, 1).contains(&3),
            "pattern 1 must not keep sounding once the clip moves on"
        );
        assert_eq!(
            triggers_at(&mut sched, 2),
            vec![7],
            "bar 3 = pattern 2 (pad 7)"
        );
        assert_eq!(
            triggers_at(&mut sched, 4),
            vec![7],
            "pattern 2 keeps looping"
        );
        assert!(
            !triggers_at(&mut sched, 6).contains(&3),
            "no pattern 1 overlap in the second half of the clip"
        );
    }
}

#[cfg(test)]
mod gm6_origin_tests {
    use super::*;
    use lanzadera_core::TICKS_PER_BAR;

    /// El clip grabado debe guardar los cambios de patrón relativos a la
    /// **captura real** (primera frontera de quantize), no al tick en que se
    /// pulsó Record. Antes, con quantize de compás, el clip quedaba desplazado
    /// hasta un compás y el cambio de patrón caía fuera de tiempo al reproducir.
    #[test]
    fn recorded_blocks_are_relative_to_the_real_capture_origin() {
        let shared = SessionShared::new();
        shared.edit(|st| {
            st.tracks[0].name = "Groove".into();
            st.tracks[0].arm = true;
            st.quantize = lanzadera_core::Quantize::One;
        });
        // Pulso a mitad del compás 1: la captura abre en el compás 2.
        shared.transport_ticks.store(500, Ordering::Relaxed);
        shared.apply_control(ControlCmd::LaunchScene { scene: 0 });
        // Cambio de patrón en el downbeat del compás 3.
        shared
            .transport_ticks
            .store(3 * TICKS_PER_BAR, Ordering::Relaxed);
        shared.select_groove_pattern(1);
        shared
            .transport_ticks
            .store(5 * TICKS_PER_BAR, Ordering::Relaxed);
        shared.apply_control(ControlCmd::Record);

        let st = shared.state.lock().unwrap();
        let seq = st.tracks[0].clips[0]
            .as_ref()
            .and_then(|c| c.groove_sequence.as_ref())
            .expect("clip de Groove grabado");
        assert_eq!(seq.length_ticks, 8 * TICKS_PER_BAR);
        assert_eq!(seq.blocks.len(), 2, "bloques: {:?}", seq.blocks);
        assert_eq!(seq.blocks[0].start_tick, 0);
        assert_eq!(
            seq.blocks[0].length_ticks,
            2 * TICKS_PER_BAR,
            "el patrón 1 ocupa compases 1-2 del clip (captura desde el compás 2)"
        );
        assert_eq!(seq.blocks[1].start_tick, 2 * TICKS_PER_BAR);
        assert_eq!(seq.blocks[1].length_ticks, 6 * TICKS_PER_BAR);
    }

    /// Un cambio de patrón durante la cuenta atrás no debe crear un bloque de
    /// longitud cero ni duplicar el bloque inicial.
    #[test]
    fn pattern_change_before_capture_keeps_one_initial_block() {
        let shared = SessionShared::new();
        shared.edit(|st| {
            st.tracks[0].name = "Groove".into();
            st.tracks[0].arm = true;
            st.quantize = lanzadera_core::Quantize::One;
        });
        shared.transport_ticks.store(100, Ordering::Relaxed);
        shared.apply_control(ControlCmd::LaunchScene { scene: 0 });
        // Todavía dentro de la cuenta atrás (captura abre en 1920).
        shared.transport_ticks.store(700, Ordering::Relaxed);
        shared.select_groove_pattern(1);
        shared
            .transport_ticks
            .store(4 * TICKS_PER_BAR, Ordering::Relaxed);
        shared.apply_control(ControlCmd::Record);

        let st = shared.state.lock().unwrap();
        let seq = st.tracks[0].clips[0]
            .as_ref()
            .and_then(|c| c.groove_sequence.as_ref())
            .expect("clip de Groove grabado");
        assert_eq!(
            seq.blocks.len(),
            1,
            "sin bloque duplicado: {:?}",
            seq.blocks
        );
        assert_eq!(seq.blocks[0].start_tick, 0);
        assert_eq!(seq.blocks[0].length_ticks, 8 * TICKS_PER_BAR);
    }
}

#[cfg(test)]
mod arrange_versions_shared_tests {
    use super::*;

    #[test]
    fn cambiar_de_version_sincroniza_el_slot_y_publica_la_activa() {
        let shared = SessionShared::new();
        shared.edit(|st| {
            let id = st.arrangement.alloc_id();
            st.arrangement.markers.push(lanzadera_core::Marker {
                id,
                tick: 960,
                name: "M1".into(),
                color: [200, 165, 80],
            });
        });
        let idx = shared.edit(|st| st.add_arrangement()).unwrap();
        assert_eq!(idx, 1);
        {
            let st = shared.state.lock().unwrap();
            // La versión que dejamos conserva su contenido…
            assert_eq!(st.arrangements[0].arrangement.markers.len(), 1);
            // …y la nueva arranca vacía y activa.
            assert!(st.arrangement.markers.is_empty());
            assert_eq!(st.active_arrangement, 1);
        }
        assert!(shared.edit(|st| st.switch_arrangement(0)));
        let st = shared.state.lock().unwrap();
        assert_eq!(st.arrangement.markers.len(), 1);
        assert_eq!(st.active_arrangement, 0);
    }

    #[test]
    fn cambiar_de_version_encola_el_audio_de_la_entrante() {
        let shared = SessionShared::new();
        let src_id = shared.edit(|st| {
            let id = st.arrangement.alloc_id();
            st.arrangement.sources.push(lanzadera_core::ClipSource {
                id,
                kind: lanzadera_core::ClipSourceKind::Audio {
                    path: "/audio/verso.wav".into(),
                    sample_rate: 0,
                    channels: 0,
                    frames: 0,
                },
                automation: Vec::new(),
            });
            id
        });
        shared.edit(|st| st.add_arrangement());
        // La versión nueva está vacía: no debe pedir audio.
        shared.load_queue.lock().unwrap().clear();
        assert!(shared.edit(|st| st.switch_arrangement(0)));
        let q = shared.load_queue.lock().unwrap();
        assert_eq!(q.len(), 1, "una carga para la fuente de audio entrante");
        assert_eq!(q[0].track, usize::MAX);
        assert_eq!(q[0].scene as u64, src_id);
        assert_eq!(q[0].path, "/audio/verso.wav");
    }

    #[test]
    fn guardar_y_cargar_conserva_las_versiones() {
        let dir = std::env::temp_dir().join(format!(
            "lanzadera-arrange-versions-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("proyecto.lanzadera");
        let path_s = path.to_string_lossy().into_owned();

        let shared = SessionShared::new();
        shared.edit(|st| st.arrangement.view.cursor_tick = 123);
        shared.edit(|st| st.add_arrangement());
        shared.edit(|st| {
            st.arrangement.view.cursor_tick = 456;
            st.rename_arrangement(1, "Directo");
        });
        shared.save_to_file(&path_s).unwrap();

        let json = std::fs::read_to_string(&path).unwrap();
        assert!(json.contains("\"arrangements\""));

        let other = SessionShared::new();
        other.load_from_file(&path_s).unwrap();
        {
            let st = other.state.lock().unwrap();
            assert_eq!(st.arrangements.len(), 2);
            assert_eq!(st.active_arrangement, 1);
            assert_eq!(st.arrangement.view.cursor_tick, 456);
            assert_eq!(st.arrangements[0].arrangement.view.cursor_tick, 123);
            assert_eq!(st.arrangements[1].name, "Directo");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
