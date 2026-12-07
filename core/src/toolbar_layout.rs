// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! Modelo puro del layout de la barra superior (sin egui / sin UI).
//! Inspirado por el patrón de Lynx Share (toolbarlayout), adaptado a los
//! grupos reales de Lanzadera. Referencia: https://github.com/Ka1-S/LYNX-SHARE
//! (AGPL-3.0). Ver THIRD_PARTY_NOTICES.md.

use std::fmt;
use std::str::FromStr;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Group {
    Transport,
    Master,
    Record,
    Snap,
    Windows,
    File,
    Meters,
    Output,
}

pub const GROUP_COUNT: usize = 8;

pub const ALL_GROUPS: [Group; GROUP_COUNT] = [
    Group::Transport,
    Group::Master,
    Group::Record,
    Group::Snap,
    Group::Windows,
    Group::File,
    Group::Meters,
    Group::Output,
];

impl Group {
    /// Id estable para persistencia (nunca traducir).
    pub const fn id(self) -> &'static str {
        match self {
            Group::Transport => "transport",
            Group::Master => "master",
            Group::Record => "record",
            Group::Snap => "snap",
            Group::Windows => "windows",
            Group::File => "file",
            Group::Meters => "meters",
            Group::Output => "output",
        }
    }

    /// Nombre visible (ES, base). La UI puede traducir/mostrarlo.
    pub const fn name(self) -> &'static str {
        match self {
            Group::Transport => "Transporte",
            Group::Master => "Máster",
            Group::Record => "Captura",
            Group::Snap => "Cuantización",
            Group::Windows => "Ventanas",
            Group::File => "Edición",
            Group::Meters => "Medidores",
            Group::Output => "Salida",
        }
    }

    /// Prioridad: mayor = se conserva más. Transport nunca se oculta.
    pub const fn priority(self) -> u8 {
        match self {
            Group::Transport => 100,
            Group::Master => 80,
            Group::Record => 70,
            Group::Snap => 90,
            Group::Windows => 75,
            Group::File => 60,
            Group::Meters => 55,
            Group::Output => 50,
        }
    }

    /// Grupos alineados al extremo derecho cuando hay espacio.
    pub const fn right_aligned(self) -> bool {
        matches!(self, Group::Meters | Group::Output)
    }

    /// Visible por defecto en instalación nueva.
    pub const fn shown_by_default(self) -> bool {
        match self {
            Group::Transport
            | Group::Master
            | Group::Record
            | Group::Snap
            | Group::Windows
            | Group::File
            | Group::Meters
            | Group::Output => true,
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        let id = id.trim();
        ALL_GROUPS.into_iter().find(|g| g.id() == id)
    }
}

impl fmt::Display for Group {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())
    }
}

impl FromStr for Group {
    type Err = ();
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::from_id(s).ok_or(())
    }
}

/// Orden por defecto. Transport va primero; medidores/salida al final.
pub const fn default_order() -> [Group; GROUP_COUNT] {
    [
        Group::Transport,
        Group::Record,
        Group::Snap,
        Group::Master,
        Group::Windows,
        Group::File,
        Group::Meters,
        Group::Output,
    ]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum IconSize {
    Small,
    Medium,
    Large,
}

impl IconSize {
    pub const fn id(self) -> &'static str {
        match self {
            IconSize::Small => "small",
            IconSize::Medium => "medium",
            IconSize::Large => "large",
        }
    }

    pub fn from_id(s: &str) -> Self {
        match s.trim() {
            "small" => IconSize::Small,
            "large" => IconSize::Large,
            _ => IconSize::Medium,
        }
    }

    /// Alto de una fila de toolbar.
    pub const fn row_height(self) -> i32 {
        match self {
            IconSize::Small => 26,
            IconSize::Medium => 31,
            IconSize::Large => 37,
        }
    }

    /// Fracción del alto de botón que ocupa el icono.
    pub const fn icon_fraction(self) -> f32 {
        0.62
    }

    /// Tamaño máximo del icono en px.
    pub const fn icon_max_px(self) -> f32 {
        match self {
            IconSize::Small => 15.0,
            IconSize::Medium => 19.0,
            IconSize::Large => 22.0,
        }
    }

    /// Tamaño de icono para tiras de herramientas (editores).
    pub const fn tool_icon_px(self) -> f32 {
        match self {
            IconSize::Small => 16.0,
            IconSize::Medium => 20.0,
            IconSize::Large => 22.0,
        }
    }

    /// Ancho de botón de herramienta.
    pub const fn tool_button_width(self, height: i32) -> i32 {
        height
            + match self {
                IconSize::Small => 0,
                IconSize::Medium => 2,
                IconSize::Large => 4,
            }
    }
}

impl Default for IconSize {
    fn default() -> Self {
        IconSize::Medium
    }
}

impl fmt::Display for IconSize {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())
    }
}

pub const WIDE_WINDOW_PX: i32 = 2400;

/// En ventana muy ancha, Medium sube un escalón (Small/Large se respetan).
pub const fn effective_icon_size(chosen: IconSize, window_width: i32) -> IconSize {
    match (chosen, window_width >= WIDE_WINDOW_PX) {
        (IconSize::Medium, true) => IconSize::Large,
        _ => chosen,
    }
}

pub const UI_SCALES: [u16; 9] = [80, 90, 100, 110, 125, 150, 175, 200, 250];

pub const fn clamp_scale(percent: u16) -> u16 {
    if percent < 75 {
        75
    } else if percent > 250 {
        250
    } else {
        percent
    }
}

/// Reparte espacio sobrante entre huecos (máx. `max_extra` px por hueco).
pub const fn extra_gap(spare: i32, gaps: i32, max_extra: i32) -> i32 {
    if gaps <= 0 || spare <= 0 {
        0
    } else {
        let per = spare / gaps;
        if per < max_extra {
            per
        } else {
            max_extra
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    pub group: Group,
    pub shown: bool,
}

impl Entry {
    pub const fn new(group: Group, shown: bool) -> Self {
        Self { group, shown }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub entries: Vec<Entry>,
    pub icon_size: IconSize,
    pub ui_scale: u16,
    pub visible: bool,
}

impl Default for Layout {
    fn default() -> Self {
        Self::make_default()
    }
}
impl Layout {
    pub fn make_default() -> Self {
        let entries = default_order()
            .into_iter()
            .map(|group| Entry::new(group, group.shown_by_default()))
            .collect();
        Self {
            entries,
            icon_size: IconSize::Medium,
            ui_scale: 100,
            visible: true,
        }
    }

    pub fn is_shown(&self, group: Group) -> bool {
        self.entries
            .iter()
            .find(|e| e.group == group)
            .map(|e| e.shown)
            .unwrap_or(false)
    }

    pub fn set_shown(&mut self, group: Group, shown: bool) {
        if let Some(e) = self.entries.iter_mut().find(|e| e.group == group) {
            e.shown = shown;
        }
    }

    pub fn index_of(&self, group: Group) -> Option<usize> {
        self.entries.iter().position(|e| e.group == group)
    }

    /// Mueve un grupo `delta` posiciones (clamp). Devuelve true si cambió.
    pub fn move_by(&mut self, group: Group, delta: i32) -> bool {
        let Some(from) = self.index_of(group) else {
            return false;
        };
        let len = self.entries.len() as i32;
        let to = (from as i32 + delta).clamp(0, len - 1) as usize;
        if to == from {
            return false;
        }
        let e = self.entries.remove(from);
        self.entries.insert(to, e);
        true
    }

    /// Coloca `group` justo antes de `before` (None = al final).
    /// Devuelve true si el orden cambió.
    pub fn place_before(&mut self, group: Group, before: Option<Group>) -> bool {
        let Some(from) = self.index_of(group) else {
            return false;
        };
        if before == Some(group) {
            return false;
        }
        let old = self.entries.clone();
        let e = self.entries.remove(from);
        let to = before
            .and_then(|b| self.entries.iter().position(|x| x.group == b))
            .unwrap_or(self.entries.len());
        self.entries.insert(to, e);
        self.entries != old
    }

    pub fn is_default(&self) -> bool {
        *self == Self::make_default()
    }

    /// Serializa orden/visibilidad como `transport,-master,...`
    pub fn order_to_string(&self) -> String {
        let mut out = String::new();
        for (i, e) in self.entries.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            if !e.shown {
                out.push('-');
            }
            out.push_str(e.group.id());
        }
        out
    }

    /// Lee una línea de orden. Ids desconocidos se ignoran, duplicados
    /// mantienen la primera aparición, y grupos faltantes se anexan en su
    /// posición por defecto (visibles según su default).
    pub fn order_from_string(&mut self, text: &str) {
        let mut parsed: Vec<Entry> = Vec::new();
        for raw in text.split(',') {
            let mut item = raw.trim().to_string();
            if item.is_empty() {
                continue;
            }
            let mut shown = true;
            while item.starts_with('-') || item.starts_with(' ') {
                if item.starts_with('-') {
                    shown = false;
                }
                item.remove(0);
                item = item.trim_start().to_string();
            }
            let item = item.trim().trim_end_matches('\r').trim();
            if item.is_empty() {
                continue;
            }
            if let Some(group) = Group::from_id(item) {
                if !parsed.iter().any(|e| e.group == group) {
                    parsed.push(Entry::new(group, shown));
                }
            }
            // ids desconocidos: ignorar
        }

        let order = default_order();
        for (i, group) in order.iter().copied().enumerate() {
            if parsed.iter().any(|e| e.group == group) {
                continue;
            }
            // Insertar después del predecesor por defecto más cercano que exista;
            // si no hay predecesor, antes del sucesor por defecto más cercano.
            let mut at = None;
            for before in (0..i).rev() {
                let prev = order[before];
                if let Some(pos) = parsed.iter().position(|e| e.group == prev) {
                    at = Some(pos + 1);
                    break;
                }
            }
            if at.is_none() {
                for after in (i + 1)..order.len() {
                    let next = order[after];
                    if let Some(pos) = parsed.iter().position(|e| e.group == next) {
                        at = Some(pos);
                        break;
                    }
                }
            }
            let entry = Entry::new(group, group.shown_by_default());
            match at {
                Some(pos) => parsed.insert(pos, entry),
                None => parsed.push(entry),
            }
        }

        // Garantía: todos los grupos presentes exactamente una vez.
        if parsed.len() == GROUP_COUNT
            && ALL_GROUPS
                .iter()
                .all(|g| parsed.iter().any(|e| e.group == *g))
        {
            self.entries = parsed;
        } else {
            // Fallback defensivo: default + aplicar visibilidad conocida
            let mut fresh = Self::make_default();
            for e in &parsed {
                fresh.set_shown(e.group, e.shown);
            }
            // mantener orden de los conocidos
            let mut ordered: Vec<Entry> = Vec::new();
            for e in parsed {
                if !ordered.iter().any(|x| x.group == e.group) {
                    ordered.push(e);
                }
            }
            for g in default_order() {
                if !ordered.iter().any(|x| x.group == g) {
                    ordered.push(Entry::new(g, g.shown_by_default()));
                }
            }
            fresh.entries = ordered;
            self.entries = fresh.entries;
        }
    }

    /// Aplica una línea de orden y devuelve self (conveniencia).
    pub fn with_order_string(mut self, text: &str) -> Self {
        self.order_from_string(text);
        self
    }
}

/// Calcula qué grupos son visibles dado el ancho disponible.
/// - Respeta `entry.shown`.
/// - Oculta primero los grupos mostrados de menor prioridad.
/// - `Transport` nunca se oculta (prioridad 100).
/// - Reserva `min_flexible` px para la columna flexible (hint).
pub fn fit(
    layout: &Layout,
    widths: &[i32; GROUP_COUNT],
    gap: i32,
    room: i32,
    min_flexible: i32,
) -> [bool; GROUP_COUNT] {
    let mut visible = [false; GROUP_COUNT];
    for e in &layout.entries {
        visible[group_index(e.group)] = e.shown;
    }

    let used = |vis: &[bool; GROUP_COUNT]| -> i32 {
        let mut total = 0i32;
        for g in ALL_GROUPS {
            let i = group_index(g);
            if vis[i] {
                total += widths[i] + gap;
            }
        }
        total
    };

    while used(&visible) + min_flexible > room {
        let mut lowest: Option<Group> = None;
        for g in ALL_GROUPS {
            let i = group_index(g);
            if !visible[i] || g.priority() >= 100 {
                continue;
            }
            match lowest {
                None => lowest = Some(g),
                Some(cur) if g.priority() < cur.priority() => lowest = Some(g),
                _ => {}
            }
        }
        match lowest {
            Some(g) => visible[group_index(g)] = false,
            None => break,
        }
    }

    visible
}

pub const fn group_index(g: Group) -> usize {
    match g {
        Group::Transport => 0,
        Group::Master => 1,
        Group::Record => 2,
        Group::Snap => 3,
        Group::Windows => 4,
        Group::File => 5,
        Group::Meters => 6,
        Group::Output => 7,
    }
}

pub fn widths_for_groups(f: impl Fn(Group) -> i32) -> [i32; GROUP_COUNT] {
    let mut out = [0i32; GROUP_COUNT];
    let mut i = 0;
    while i < GROUP_COUNT {
        out[i] = f(ALL_GROUPS[i]);
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_layout_has_all_groups_once() {
        let l = Layout::make_default();
        assert_eq!(l.entries.len(), GROUP_COUNT);
        for g in ALL_GROUPS {
            assert_eq!(l.entries.iter().filter(|e| e.group == g).count(), 1);
        }
        assert!(l.is_default());
    }

    #[test]
    fn order_roundtrip() {
        let l = Layout::make_default();
        let s = l.order_to_string();
        let mut l2 = Layout::make_default();
        l2.order_from_string(&s);
        assert_eq!(l, l2);
    }

    #[test]
    fn order_from_string_ignores_unknown_and_dedupes() {
        let mut l = Layout::make_default();
        l.order_from_string("transport,foo,transport,windows,-meters,output");
        assert_eq!(l.index_of(Group::Transport), Some(0));
        assert_eq!(
            l.entries
                .iter()
                .filter(|e| e.group == Group::Transport)
                .count(),
            1
        );
        assert!(!l.is_shown(Group::Meters));
        assert!(l.is_shown(Group::Output));
        // faltantes presentes
        for g in ALL_GROUPS {
            assert!(l.index_of(g).is_some(), "missing {}", g.id());
        }
    }

    #[test]
    fn order_from_string_appends_missing_groups() {
        let mut l = Layout::make_default();
        l.order_from_string("windows,transport");
        assert_eq!(l.entries.len(), GROUP_COUNT);
        // Los grupos conocidos conservan su orden relativo.
        assert!(l.index_of(Group::Windows).unwrap() < l.index_of(Group::Transport).unwrap());
        for g in ALL_GROUPS {
            assert!(l.index_of(g).is_some(), "missing {}", g.id());
        }
    }

    #[test]
    fn move_and_place_before() {
        let mut l = Layout::make_default();
        assert!(l.move_by(Group::Windows, -2));
        let idx = l.index_of(Group::Windows).unwrap();
        assert!(idx < l.index_of(Group::Master).unwrap_or(usize::MAX));

        let mut l2 = Layout::make_default();
        assert!(l2.place_before(Group::Output, Some(Group::Transport)));
        assert_eq!(l2.entries[0].group, Group::Output);
        assert!(l2.place_before(Group::Output, None));
        assert_eq!(l2.entries.last().unwrap().group, Group::Output);
        assert!(!l2.place_before(Group::Transport, Some(Group::Transport)));
    }

    #[test]
    fn set_shown_and_default() {
        let mut l = Layout::make_default();
        assert!(l.is_default());
        l.set_shown(Group::Meters, false);
        assert!(!l.is_default());
        assert!(!l.is_shown(Group::Meters));
        l.set_shown(Group::Meters, true);
        assert!(l.is_default());
    }

    #[test]
    fn fit_drops_low_priority_first_and_keeps_transport() {
        let mut l = Layout::make_default();
        // make all shown
        for g in ALL_GROUPS {
            l.set_shown(g, true);
        }
        let widths = widths_for_groups(|_| 100);
        // room for transport + one other + min_flexible
        let room = 100 + 10 + 100 + 10 + 50; // transport + one group + gaps + min_flexible
        let vis = fit(&l, &widths, 10, room, 50);
        assert!(
            vis[group_index(Group::Transport)],
            "transport must never hide"
        );
        // output has lowest priority (50) so it should be hidden before transport
        assert!(!vis[group_index(Group::Output)]);
        // count visible fits
        let used: i32 = ALL_GROUPS
            .iter()
            .filter(|g| vis[group_index(**g)])
            .map(|_| 110)
            .sum();
        assert!(used + 50 <= room);
    }

    #[test]
    fn fit_keeps_transport_even_when_too_small() {
        let l = Layout::make_default();
        let widths = widths_for_groups(|_| 500);
        let vis = fit(&l, &widths, 10, 100, 50);
        assert!(vis[group_index(Group::Transport)]);
        // others hidden
        assert!(!vis[group_index(Group::Output)]);
        assert!(!vis[group_index(Group::Meters)]);
    }

    #[test]
    fn fit_respects_user_hidden() {
        let mut l = Layout::make_default();
        l.set_shown(Group::File, false);
        let widths = widths_for_groups(|_| 100);
        let vis = fit(&l, &widths, 10, 10_000, 0);
        assert!(!vis[group_index(Group::File)]);
        assert!(vis[group_index(Group::Transport)]);
    }

    #[test]
    fn extra_gap_caps() {
        assert_eq!(extra_gap(0, 4, 28), 0);
        assert_eq!(extra_gap(100, 0, 28), 0);
        assert_eq!(extra_gap(40, 4, 28), 10);
        assert_eq!(extra_gap(400, 4, 28), 28);
        assert_eq!(extra_gap(-10, 4, 28), 0);
    }

    #[test]
    fn icon_size_and_scale() {
        assert_eq!(IconSize::from_id("small"), IconSize::Small);
        assert_eq!(IconSize::from_id("LARGE"), IconSize::Medium); // unknown -> medium
        assert_eq!(IconSize::from_id("large"), IconSize::Large);
        assert_eq!(effective_icon_size(IconSize::Medium, 2400), IconSize::Large);
        assert_eq!(
            effective_icon_size(IconSize::Medium, 2399),
            IconSize::Medium
        );
        assert_eq!(effective_icon_size(IconSize::Small, 4000), IconSize::Small);
        assert_eq!(clamp_scale(10), 75);
        assert_eq!(clamp_scale(100), 100);
        assert_eq!(clamp_scale(999), 250);
        assert_eq!(UI_SCALES.contains(&100), true);
    }
}
