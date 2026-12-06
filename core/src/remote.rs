// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! Remote controls / macro pages (Fase A).
//!
//! Modelo de datos para páginas de macros estilo Bitwig Remote Controls.
//! Esta fase define persistencia, identidad estable de targets y comandos;
//! la UI DEVICE se implementa en fases posteriores.

use serde::{Deserialize, Serialize};

pub const REMOTE_SLOTS_PER_PAGE: usize = 8;
pub const MACRO_MAPPINGS_PER_SLOT: usize = 8;

fn def_half() -> f32 {
    0.5
}
fn def_zero() -> f32 {
    0.0
}
fn def_one() -> f32 {
    1.0
}
fn def_true() -> bool {
    true
}

fn default_slots() -> [MacroSlot; REMOTE_SLOTS_PER_PAGE] {
    std::array::from_fn(|i| MacroSlot {
        name: format!("Macro {}", i + 1),
        ..MacroSlot::default()
    })
}

/// Referencia estable a un dispositivo dentro de una pista.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub enum DeviceRef {
    Instrument,
    NoteFx { slot_uid: u64 },
    Fx { slot_uid: u64 },
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum RemotePageKind {
    #[default]
    Preset,
    Device,
    Track,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum MappingCurve {
    #[default]
    Linear,
}

/// Target estable de un parámetro de plugin.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub struct ParamTarget {
    pub device: DeviceRef,
    /// ID estable del parámetro reportado por el host/plugin.
    pub param_id: String,
    /// Índice dentro de la cadena CLAP (0 instrumento/default; VST3 usa `slot_uid`).
    #[serde(default)]
    pub slot: u8,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct MacroMapping {
    pub target: ParamTarget,
    #[serde(default = "def_zero")]
    pub min: f32,
    #[serde(default = "def_one")]
    pub max: f32,
    #[serde(default)]
    pub curve: MappingCurve,
    #[serde(default = "def_true")]
    pub enabled: bool,
}

impl MacroMapping {
    pub fn new(target: ParamTarget) -> Self {
        Self {
            target,
            min: 0.0,
            max: 1.0,
            curve: MappingCurve::Linear,
            enabled: true,
        }
    }

    pub fn map_value(&self, macro_value: f32) -> f32 {
        let mv = macro_value.clamp(0.0, 1.0);
        let min = self.min.clamp(0.0, 1.0);
        let max = self.max.clamp(0.0, 1.0);
        match self.curve {
            MappingCurve::Linear => min + (max - min) * mv,
        }
    }
}

/// Binding MIDI learn para mover una macro con un CC físico.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct MidiLearnBinding {
    /// None = cualquier canal.
    #[serde(default)]
    pub channel: Option<u8>,
    pub cc: u8,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct MacroSlot {
    #[serde(default)]
    pub name: String,
    #[serde(default = "def_half")]
    pub value: f32,
    #[serde(default)]
    pub mappings: Vec<MacroMapping>,
    #[serde(default)]
    pub midi_binding: Option<MidiLearnBinding>,
}

impl Default for MacroSlot {
    fn default() -> Self {
        Self {
            name: String::new(),
            value: 0.5,
            mappings: Vec::new(),
            midi_binding: None,
        }
    }
}

impl MacroSlot {
    pub fn clamp_value(&mut self) {
        self.value = self.value.clamp(0.0, 1.0);
    }

    pub fn add_or_update_mapping(&mut self, mapping: MacroMapping) -> bool {
        if let Some(existing) = self
            .mappings
            .iter_mut()
            .find(|m| m.target == mapping.target)
        {
            *existing = mapping;
            return true;
        }
        if self.mappings.len() >= MACRO_MAPPINGS_PER_SLOT {
            return false;
        }
        self.mappings.push(mapping);
        true
    }

    pub fn remove_mapping(&mut self, target: &ParamTarget) -> bool {
        let before = self.mappings.len();
        self.mappings.retain(|m| &m.target != target);
        before != self.mappings.len()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct RemoteControlPage {
    #[serde(default)]
    pub id: u64,
    #[serde(default)]
    pub name: String,
    #[serde(default = "default_slots")]
    pub slots: [MacroSlot; REMOTE_SLOTS_PER_PAGE],
    #[serde(default)]
    pub kind: RemotePageKind,
}

impl Default for RemoteControlPage {
    fn default() -> Self {
        Self {
            id: 0,
            name: "Page 1".to_string(),
            slots: default_slots(),
            kind: RemotePageKind::Preset,
        }
    }
}

impl RemoteControlPage {
    pub fn new(id: u64, name: impl Into<String>) -> Self {
        Self {
            id,
            name: name.into(),
            ..Self::default()
        }
    }
}

/// Contenedor de remote controls para un dispositivo concreto de la pista.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct DeviceRemoteContainer {
    pub device: DeviceRef,
    #[serde(default)]
    pub pages: Vec<RemoteControlPage>,
    #[serde(default)]
    pub active_page: usize,
    #[serde(default)]
    pub macros_expanded: bool,
    /// Catálogo de parámetros del plugin (id, nombre, valor normalizado 0..1).
    /// Sirve como lista lateral de parámetros asignables a macros.
    #[serde(default)]
    pub params: Vec<(String, String, f32)>,
}

impl DeviceRemoteContainer {
    pub fn new(device: DeviceRef, first_page_id: u64) -> Self {
        Self {
            device,
            pages: vec![RemoteControlPage::new(first_page_id, "Page 1")],
            active_page: 0,
            macros_expanded: true,
            params: Vec::new(),
        }
    }

    pub fn ensure_page(&mut self, first_page_id: u64) {
        if self.pages.is_empty() {
            self.pages
                .push(RemoteControlPage::new(first_page_id, "Page 1"));
            self.active_page = 0;
        }
        if self.active_page >= self.pages.len() {
            self.active_page = self.pages.len().saturating_sub(1);
        }
    }

    pub fn active_page_mut(&mut self) -> Option<&mut RemoteControlPage> {
        self.pages.get_mut(self.active_page)
    }

    pub fn active_page_ref(&self) -> Option<&RemoteControlPage> {
        self.pages.get(self.active_page)
    }
}

/// Estado de remote controls por pista.
#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq)]
pub struct DeviceRemoteControls {
    #[serde(default)]
    pub containers: Vec<DeviceRemoteContainer>,
    #[serde(default)]
    pub active_device: Option<DeviceRef>,
    #[serde(default)]
    pub next_id: u64,
}

impl DeviceRemoteControls {
    pub fn alloc_id(&mut self) -> u64 {
        self.next_id = self.next_id.wrapping_add(1).max(1);
        if self
            .containers
            .iter()
            .any(|c| c.pages.iter().any(|p| p.id == self.next_id))
        {
            // extremely unlikely; linear probe
            let mut id = self.next_id;
            loop {
                id = id.wrapping_add(1).max(1);
                if !self
                    .containers
                    .iter()
                    .any(|c| c.pages.iter().any(|p| p.id == id))
                {
                    self.next_id = id;
                    break;
                }
            }
        }
        self.next_id
    }

    pub fn ensure_container(&mut self, device: DeviceRef) {
        if let Some(idx) = self.containers.iter().position(|c| c.device == device) {
            let pid = if self.containers[idx].pages.is_empty() {
                self.alloc_id()
            } else {
                self.containers[idx].pages[0].id
            };
            self.containers[idx].ensure_page(pid);
            return;
        }
        let pid = self.alloc_id();
        self.containers
            .push(DeviceRemoteContainer::new(device, pid));
        if self.active_device.is_none() {
            self.active_device = Some(device);
        }
    }

    pub fn remove_container(&mut self, device: DeviceRef) {
        self.containers.retain(|c| c.device != device);
        if self.active_device == Some(device) {
            self.active_device = self.containers.first().map(|c| c.device);
        }
    }

    pub fn container_mut(&mut self, device: DeviceRef) -> Option<&mut DeviceRemoteContainer> {
        self.containers.iter_mut().find(|c| c.device == device)
    }

    pub fn container_ref(&self, device: DeviceRef) -> Option<&DeviceRemoteContainer> {
        self.containers.iter().find(|c| c.device == device)
    }

    pub fn sync_devices(&mut self, has_instrument: bool, note_fx_uids: &[u64], fx_uids: &[u64]) {
        if has_instrument {
            self.ensure_container(DeviceRef::Instrument);
        } else {
            self.remove_container(DeviceRef::Instrument);
        }
        for &uid in note_fx_uids {
            self.ensure_container(DeviceRef::NoteFx { slot_uid: uid });
        }
        for &uid in fx_uids {
            self.ensure_container(DeviceRef::Fx { slot_uid: uid });
        }
        self.containers.retain(|c| match c.device {
            DeviceRef::Instrument => has_instrument,
            DeviceRef::NoteFx { slot_uid } => note_fx_uids.contains(&slot_uid),
            DeviceRef::Fx { slot_uid } => fx_uids.contains(&slot_uid),
        });
        if self.active_device.is_none() {
            self.active_device = self.containers.first().map(|c| c.device);
        } else if let Some(ad) = self.active_device {
            if !self.containers.iter().any(|c| c.device == ad) {
                self.active_device = self.containers.first().map(|c| c.device);
            }
        }
    }
}

/// Actualización de parámetro resultante de aplicar una macro.
#[derive(Clone, Debug, PartialEq)]
pub struct RemoteParamUpdate {
    pub track: usize,
    pub device: DeviceRef,
    pub param_id: String,
    pub value: f32,
}

/// Aplica el valor actual de una macro y devuelve updates a parámetros.
pub fn macro_param_updates(track: usize, slot: &MacroSlot) -> Vec<RemoteParamUpdate> {
    let mut out = Vec::new();
    for m in &slot.mappings {
        if !m.enabled {
            continue;
        }
        out.push(RemoteParamUpdate {
            track,
            device: m.target.device,
            param_id: m.target.param_id.clone(),
            value: m.map_value(slot.value).clamp(0.0, 1.0),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_cmd_serde_roundtrip() {
        let cmds = vec![
            RemoteCmd::SetMacroValue {
                track: 1,
                device: DeviceRef::Instrument,
                page: 0,
                slot: 2,
                value: 0.75,
            },
            RemoteCmd::AddPage {
                track: 0,
                device: DeviceRef::Fx { slot_uid: 42 },
            },
            RemoteCmd::SetMidiBinding {
                track: 0,
                device: DeviceRef::NoteFx { slot_uid: 7 },
                page: 0,
                slot: 1,
                binding: Some(MidiLearnBinding {
                    channel: Some(1),
                    cc: 74,
                }),
            },
            RemoteCmd::AddOrUpdateMapping {
                track: 0,
                device: DeviceRef::Instrument,
                page: 0,
                slot: 0,
                mapping: MacroMapping::new(ParamTarget {
                    device: DeviceRef::Instrument,
                    param_id: "99".into(),
                    slot: 0,
                }),
            },
        ];
        for cmd in cmds {
            let json = serde_json::to_string(&cmd).unwrap();
            let back: RemoteCmd = serde_json::from_str(&json).unwrap();
            assert_eq!(cmd, back);
        }
    }

    #[test]
    fn mapping_linear_min_max() {
        let m = MacroMapping {
            target: ParamTarget {
                device: DeviceRef::Instrument,
                param_id: "cutoff".into(),
                slot: 0,
            },
            min: 0.2,
            max: 0.8,
            curve: MappingCurve::Linear,
            enabled: true,
        };
        assert!((m.map_value(0.0) - 0.2).abs() < 1e-6);
        assert!((m.map_value(1.0) - 0.8).abs() < 1e-6);
        assert!((m.map_value(0.5) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn slot_max_mappings() {
        let mut slot = MacroSlot::default();
        for i in 0..MACRO_MAPPINGS_PER_SLOT {
            let ok = slot.add_or_update_mapping(MacroMapping::new(ParamTarget {
                device: DeviceRef::Instrument,
                param_id: format!("p{i}"),
                slot: 0,
            }));
            assert!(ok);
        }
        let ok = slot.add_or_update_mapping(MacroMapping::new(ParamTarget {
            device: DeviceRef::Instrument,
            param_id: "extra".into(),
            slot: 0,
        }));
        assert!(!ok);
        assert_eq!(slot.mappings.len(), MACRO_MAPPINGS_PER_SLOT);
    }

    #[test]
    fn sync_containers_preserves_pages() {
        let mut rc = DeviceRemoteControls::default();
        rc.sync_devices(true, &[10], &[]);
        let inst = rc.container_mut(DeviceRef::Instrument).unwrap();
        inst.pages[0].name = "Custom".into();
        rc.sync_devices(true, &[10, 20], &[30]);
        let inst = rc.container_ref(DeviceRef::Instrument).unwrap();
        assert_eq!(inst.pages[0].name, "Custom");
        assert!(rc
            .container_ref(DeviceRef::NoteFx { slot_uid: 10 })
            .is_some());
        assert!(rc
            .container_ref(DeviceRef::NoteFx { slot_uid: 20 })
            .is_some());
        assert!(rc.container_ref(DeviceRef::Fx { slot_uid: 30 }).is_some());
    }
}

/// Comandos estructurales de remote controls (no RT/u32). Se aplican en el hilo de UI/control.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub enum RemoteCmd {
    SetMacroValue {
        track: usize,
        device: DeviceRef,
        page: usize,
        slot: usize,
        value: f32,
    },
    AddPage {
        track: usize,
        device: DeviceRef,
    },
    RemovePage {
        track: usize,
        device: DeviceRef,
        page: usize,
    },
    RenamePage {
        track: usize,
        device: DeviceRef,
        page: usize,
        name: String,
    },
    SetMacroName {
        track: usize,
        device: DeviceRef,
        page: usize,
        slot: usize,
        name: String,
    },
    AddOrUpdateMapping {
        track: usize,
        device: DeviceRef,
        page: usize,
        slot: usize,
        mapping: MacroMapping,
    },
    RemoveMapping {
        track: usize,
        device: DeviceRef,
        page: usize,
        slot: usize,
        target: ParamTarget,
    },
    ClearMappings {
        track: usize,
        device: DeviceRef,
        page: usize,
        slot: usize,
    },
    SetMidiBinding {
        track: usize,
        device: DeviceRef,
        page: usize,
        slot: usize,
        binding: Option<MidiLearnBinding>,
    },
    SetActiveDevice {
        track: usize,
        device: DeviceRef,
    },
    SetActivePage {
        track: usize,
        device: DeviceRef,
        page: usize,
    },
}
