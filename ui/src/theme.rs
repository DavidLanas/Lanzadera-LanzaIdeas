// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! Tokens de diseño — sistema semántico para Lanzadera.
//! Superficies 0–3, borde, texto primario/secundario/deshabilitado, acento,
//! estados play/trigger/stop/rec, escala de espaciado y radios.
//! Mantiene alias legacy (`bg/panel/panel_raised/...`) para compatibilidad.
use egui::{vec2, Color32, Rounding};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeMode {
    Dark,
    Light,
    HighContrast,
}

#[derive(Clone, Copy)]
pub struct Spacing {
    pub xs: f32, // 4
    pub sm: f32, // 8
    pub md: f32, // 12
    pub lg: f32, // 16
}

pub const SPACE: Spacing = Spacing {
    xs: 4.0,
    sm: 8.0,
    md: 12.0,
    lg: 16.0,
};

#[derive(Clone, Copy)]
pub struct Radius {
    pub sm: f32, // 4
    pub md: f32, // 6
    pub lg: f32, // 8
}

/// Colores de ESTADO del monitoreo (DSP, audio, XRUN, PDC). No dependen del tema: en la mayoría
/// de los temas `accent_green` es el color de acento (rojo/otro), y pintar con él la carga DSP
/// rompía la lógica de alerta verde → ámbar → rojo.
pub const STATUS_OK: Color32 = Color32::from_rgb(63, 212, 90);
pub const STATUS_WARN: Color32 = Color32::from_rgb(232, 181, 58);
pub const STATUS_CRIT: Color32 = Color32::from_rgb(229, 56, 59);

/// Color de la carga DSP (en %): verde < 70, ámbar < 90, rojo a partir de ahí.
pub fn dsp_status_color(dsp_pct: f32) -> Color32 {
    if dsp_pct < 70.0 {
        STATUS_OK
    } else if dsp_pct < 90.0 {
        STATUS_WARN
    } else {
        STATUS_CRIT
    }
}

pub const RADIUS: Radius = Radius {
    sm: 4.0,
    md: 6.0,
    lg: 8.0,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Density {
    Compact,
    Comfortable,
}

#[derive(Clone, Copy)]
pub struct TextSizes {
    pub xs: f32,
    pub sm: f32,
    pub md: f32,
    pub lg: f32,
    pub mono: f32,
}

pub const TEXT: TextSizes = TextSizes {
    xs: 10.0,
    sm: 11.0,
    md: 12.0,
    lg: 14.0,
    mono: 12.0,
};

impl Density {
    pub fn spacing(self) -> Spacing {
        match self {
            Density::Compact => Spacing {
                xs: 2.0,
                sm: 4.0,
                md: 8.0,
                lg: 12.0,
            },
            Density::Comfortable => Spacing {
                xs: 4.0,
                sm: 8.0,
                md: 12.0,
                lg: 16.0,
            },
        }
    }
    pub fn button_padding(self) -> egui::Vec2 {
        match self {
            Density::Compact => egui::vec2(8.0, 3.0),
            Density::Comfortable => egui::vec2(10.0, 5.0),
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Compact => "compact",
            Self::Comfortable => "comfortable",
        }
    }
    pub fn from_str(s: &str) -> Self {
        match s {
            "compact" => Self::Compact,
            _ => Self::Comfortable,
        }
    }
}

#[derive(Clone, Copy)]
pub struct Theme {
    // Superficies semánticas
    pub surface_0: Color32,
    pub surface_1: Color32,
    pub surface_2: Color32,
    pub surface_3: Color32,
    pub border: Color32,
    pub border_strong: Color32,

    // Texto
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub text_disabled: Color32,

    // Acento / marca
    pub accent: Color32,
    pub accent_hover: Color32,
    pub accent_active: Color32,
    pub accent_dim: Color32,
    pub accent_hot: Color32,
    pub accent_on: Color32,

    // Estados de transporte/clip
    pub state_play: Color32,
    pub state_trigger: Color32,
    pub state_stop: Color32,
    pub state_rec: Color32,

    // Selección / interacción
    pub selection: Color32,

    // Legacy aliases (compat)
    pub clip_empty: Color32,
    pub clip_playing: Color32,
    pub clip_triggered: Color32,
    pub clip_stopping: Color32,
    pub clip_rec: Color32,
    pub strip_bg: Color32,
    pub strip_border: Color32,
    pub fader_track: Color32,
    pub fader_thumb: Color32,
    pub meter_low: Color32,
    pub meter_mid: Color32,
    pub meter_high: Color32,
    pub knob_bg: Color32,
    pub knob_arc: Color32,
    pub piano_white: Color32,
    pub piano_black: Color32,
    pub piano_note: Color32,
    pub piano_head: Color32,
    pub text_dim: Color32,
    pub text_bright: Color32,
    pub accent_gold: Color32,
    pub accent_green: Color32,
    pub bg: Color32,
    pub panel: Color32,
    pub panel_raised: Color32,
    pub transport_bg: Color32,
}

impl Theme {
    pub const fn dark() -> Self {
        // Gris algo más oscuro para fondo general, tipo Preferencias/Lynx.
        let surface_0 = Color32::from_rgb(34, 36, 42);
        let surface_1 = Color32::from_rgb(38, 40, 46);
        let surface_2 = Color32::from_rgb(52, 55, 62);
        let surface_3 = Color32::from_rgb(62, 66, 76);
        let border = Color32::from_rgb(66, 70, 80);
        let border_strong = Color32::from_rgb(96, 100, 112);
        let text_primary = Color32::from_rgb(236, 237, 240);
        let text_secondary = Color32::from_rgb(156, 160, 170);
        let text_disabled = Color32::from_rgb(108, 112, 122);
        let accent = Color32::from_rgb(63, 212, 90);
        let accent_hover = Color32::from_rgb(88, 224, 112);
        let accent_active = Color32::from_rgb(35, 168, 58);
        let accent_dim = Color32::from_rgb(35, 168, 58);
        let accent_hot = Color32::from_rgb(194, 255, 185);
        let accent_on = Color32::from_rgb(4, 35, 11);
        let state_play = Color32::from_rgb(63, 212, 90);
        let state_trigger = Color32::from_rgb(240, 190, 55);
        let state_stop = Color32::from_rgb(230, 140, 50);
        let state_rec = Color32::from_rgb(220, 55, 55);
        let selection = Color32::from_rgb(80, 160, 255);
        Self {
            surface_0,
            surface_1,
            surface_2,
            surface_3,
            border,
            border_strong,
            text_primary,
            text_secondary,
            text_disabled,
            accent,
            accent_hover,
            accent_active,
            accent_dim,
            accent_hot,
            accent_on,
            state_play,
            state_trigger,
            state_stop,
            state_rec,
            selection,
            // legacy
            clip_empty: surface_2,
            clip_playing: state_play,
            clip_triggered: state_trigger,
            clip_stopping: state_stop,
            clip_rec: state_rec,
            strip_bg: Color32::from_rgb(46, 48, 56),
            strip_border: border,
            fader_track: Color32::from_rgb(24, 26, 32),
            fader_thumb: Color32::from_rgb(224, 226, 232),
            meter_low: state_play,
            meter_mid: Color32::from_rgb(230, 200, 60),
            meter_high: Color32::from_rgb(235, 80, 70),
            knob_bg: Color32::from_rgb(54, 58, 68),
            knob_arc: accent,
            piano_white: Color32::from_rgb(236, 237, 240),
            piano_black: Color32::from_rgb(28, 30, 36),
            piano_note: accent,
            piano_head: accent_hot,
            text_dim: text_secondary,
            text_bright: text_primary,
            accent_gold: Color32::from_rgb(200, 165, 80),
            accent_green: accent,
            bg: surface_0,
            panel: surface_1,
            panel_raised: surface_2,
            // Panel superior conserva su gris oscuro.
            transport_bg: Color32::from_rgb(23, 24, 29),
        }
    }

    pub const fn light() -> Self {
        let surface_0 = Color32::from_rgb(242, 243, 246);
        let surface_1 = Color32::from_rgb(255, 255, 255);
        let surface_2 = Color32::from_rgb(230, 233, 238);
        let surface_3 = Color32::from_rgb(214, 219, 227);
        let border = Color32::from_rgb(196, 201, 210);
        let border_strong = Color32::from_rgb(150, 156, 168);
        let text_primary = Color32::from_rgb(28, 30, 36);
        let text_secondary = Color32::from_rgb(86, 90, 100);
        let text_disabled = Color32::from_rgb(140, 144, 154);
        let accent = Color32::from_rgb(28, 160, 70);
        let accent_hover = Color32::from_rgb(40, 180, 85);
        let accent_active = Color32::from_rgb(20, 120, 52);
        let accent_dim = Color32::from_rgb(20, 120, 52);
        let accent_hot = Color32::from_rgb(210, 255, 220);
        let accent_on = Color32::from_rgb(255, 255, 255);
        let state_play = Color32::from_rgb(28, 160, 70);
        let state_trigger = Color32::from_rgb(220, 160, 20);
        let state_stop = Color32::from_rgb(220, 120, 30);
        let state_rec = Color32::from_rgb(210, 50, 50);
        let selection = Color32::from_rgb(40, 120, 220);
        Self {
            surface_0,
            surface_1,
            surface_2,
            surface_3,
            border,
            border_strong,
            text_primary,
            text_secondary,
            text_disabled,
            accent,
            accent_hover,
            accent_active,
            accent_dim,
            accent_hot,
            accent_on,
            state_play,
            state_trigger,
            state_stop,
            state_rec,
            selection,
            clip_empty: surface_2,
            clip_playing: state_play,
            clip_triggered: state_trigger,
            clip_stopping: state_stop,
            clip_rec: state_rec,
            strip_bg: Color32::from_rgb(236, 238, 242),
            strip_border: border,
            fader_track: Color32::from_rgb(210, 214, 222),
            fader_thumb: Color32::from_rgb(60, 64, 74),
            meter_low: state_play,
            meter_mid: Color32::from_rgb(210, 180, 40),
            meter_high: Color32::from_rgb(220, 70, 60),
            knob_bg: Color32::from_rgb(220, 224, 232),
            knob_arc: accent,
            piano_white: Color32::from_rgb(252, 252, 252),
            piano_black: Color32::from_rgb(50, 52, 60),
            piano_note: accent,
            piano_head: accent_hover,
            text_dim: text_secondary,
            text_bright: text_primary,
            accent_gold: Color32::from_rgb(170, 130, 40),
            accent_green: accent,
            bg: surface_0,
            panel: surface_1,
            panel_raised: surface_2,
            transport_bg: Color32::from_rgb(236, 238, 242),
        }
    }

    pub const fn high_contrast() -> Self {
        let mut t = Self::dark();
        t.surface_0 = Color32::from_rgb(0, 0, 0);
        t.surface_1 = Color32::from_rgb(18, 18, 18);
        t.surface_2 = Color32::from_rgb(34, 34, 34);
        t.surface_3 = Color32::from_rgb(56, 56, 56);
        t.border = Color32::from_rgb(140, 140, 140);
        t.border_strong = Color32::from_rgb(220, 220, 220);
        t.text_primary = Color32::from_rgb(255, 255, 255);
        t.text_secondary = Color32::from_rgb(220, 220, 220);
        t.text_disabled = Color32::from_rgb(160, 160, 160);
        t.text_dim = t.text_secondary;
        t.text_bright = t.text_primary;
        t.bg = t.surface_0;
        t.panel = t.surface_1;
        t.panel_raised = t.surface_2;
        t.strip_bg = t.surface_1;
        t.strip_border = t.border;
        t.selection = Color32::from_rgb(120, 190, 255);
        t
    }
}

// ── Tema Bitwig (paleta adaptada de Hikaru OpenLive, AGPL-3.0-or-later) ─────
const fn rgb(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

pub const BITWIG: Theme = Theme {
    surface_0: rgb(0x1F1F21),
    surface_1: rgb(0x2B2C2F),
    surface_2: rgb(0x46484E),
    surface_3: rgb(0x565860),
    border: rgb(0x151618),
    border_strong: rgb(0x3A3C42),
    text_primary: rgb(0xE6E8EC),
    text_secondary: rgb(0xA6A9B0),
    text_disabled: rgb(0x6C6F76),
    accent: rgb(0xFF7A00),
    accent_hover: rgb(0xFFA040),
    accent_active: rgb(0xD96500),
    accent_dim: rgb(0x7A3D08),
    accent_hot: rgb(0xFFA040),
    accent_on: rgb(0x121214),
    state_play: rgb(0x1FEB54),
    state_trigger: rgb(0xF2CA19),
    state_stop: rgb(0xD9B32A),
    state_rec: rgb(0xF02A2A),
    selection: rgb(0xFF7A00),
    clip_empty: rgb(0x262626),
    clip_playing: rgb(0x1FEB54),
    clip_triggered: rgb(0xF2CA19),
    clip_stopping: rgb(0xD9B32A),
    clip_rec: rgb(0xF02A2A),
    strip_bg: rgb(0x2E2F33),
    strip_border: rgb(0x151618),
    fader_track: rgb(0x161618),
    fader_thumb: rgb(0xFF7A00),
    meter_low: rgb(0x1FEB54),
    meter_mid: rgb(0xF2CA19),
    meter_high: rgb(0xF02A2A),
    knob_bg: rgb(0x5C5F66),
    knob_arc: rgb(0xFF7A00),
    piano_white: rgb(0xD8DADF),
    piano_black: rgb(0x1C1D20),
    piano_note: rgb(0xFF7A00),
    piano_head: rgb(0x3AA8E0),
    text_dim: rgb(0xA6A9B0),
    text_bright: rgb(0xE6E8EC),
    accent_gold: rgb(0xFF9A3C),
    accent_green: rgb(0x1FEB54),
    bg: rgb(0x0E0F11),
    panel: rgb(0x2B2C2F),
    panel_raised: rgb(0x46484E),
    transport_bg: rgb(0x2E2F33),
};

pub const T: Theme = Theme::dark();
pub const T_LIGHT: Theme = Theme::light();
pub const T_HIGH_CONTRAST: Theme = Theme::high_contrast();

static ACTIVE_THEME: std::sync::RwLock<&'static Theme> = std::sync::RwLock::new(&BITWIG);

/// Tema activo actual (lo usan todos los widgets pintados a mano).
static THEME_HUE_BITS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
pub fn set_theme_hue(deg: f32) {
    THEME_HUE_BITS.store(deg.to_bits(), std::sync::atomic::Ordering::Relaxed);
}
pub fn theme_hue() -> f32 {
    f32::from_bits(THEME_HUE_BITS.load(std::sync::atomic::Ordering::Relaxed))
}
fn hue_shift_color(c: egui::Color32, deg: f32) -> egui::Color32 {
    if deg.abs() < 0.5 { return c; }
    let (h,s,v,a) = {
        let r=c.r() as f32/255.0; let g=c.g() as f32/255.0; let b=c.b() as f32/255.0;
        let max=r.max(g).max(b); let min=r.min(g).min(b); let d=max-min;
        let mut h= if d==0.0 {0.0} else if max==r {((g-b)/d)%6.0} else if max==g {(b-r)/d+2.0} else {(r-g)/d+4.0};
        h = (h*60.0 + 360.0) % 360.0;
        let s = if max==0.0 {0.0} else {d/max};
        (h,s,max,c.a())
    };
    let h = (h + deg + 360.0) % 360.0;
    let c1 = v*s; let x=c1*(1.0-((h/60.0)%2.0-1.0).abs()); let m=v-c1;
    let (r,g,b)=match (h/60.0) as i32 {0=>(c1,x,0.0),1=>(x,c1,0.0),2=>(0.0,c1,x),3=>(0.0,x,c1),4=>(x,0.0,c1),_=> (c1,0.0,x)};
    egui::Color32::from_rgba_unmultiplied(((r+m)*255.0) as u8, ((g+m)*255.0) as u8, ((b+m)*255.0) as u8, a)
}

pub fn theme() -> &'static Theme {
    ACTIVE_THEME.read().map(|g| *g).unwrap_or(&T)
}

pub fn set_active(mode: ExtendedThemeMode) {
    let theme = theme_for_extended(mode);
    if let Ok(mut w) = ACTIVE_THEME.write() {
        *w = theme;
    }
}

pub fn theme_for_mode(mode: ThemeMode) -> &'static Theme {
    match mode {
        ThemeMode::Dark => &T,
        ThemeMode::Light => &T_LIGHT,
        ThemeMode::HighContrast => &T_HIGH_CONTRAST,
    }
}

// ── Temas inspirados en Lynx Share ──────────────────────────────────────────
// Enums para identificar las nuevas paletas, inspiradas en Lynx Share Theme.h/ThemeSettings.h.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LynxTheme {
    Dark,
    Light,
    HighContrast,
    Ocean,
    Purple,
    Midnight,
}

/// Modo extendido que incluye los temas Lynx junto con los ThemeMode originales.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExtendedThemeMode {
    Bitwig,
    Dark,
    Light,
    HighContrast,
    LynxDark,
    LynxLight,
    LynxOcean,
    LynxPurple,
    LynxMidnight,
}

impl ExtendedThemeMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Bitwig => "bitwig",
            Self::Dark => "dark",
            Self::Light => "light",
            Self::HighContrast => "high_contrast",
            Self::LynxDark => "lynx_dark",
            Self::LynxLight => "lynx_light",
            Self::LynxOcean => "lynx_ocean",
            Self::LynxPurple => "lynx_purple",
            Self::LynxMidnight => "lynx_midnight",
        }
    }
    pub fn from_str(s: &str) -> Self {
        match s {
            "bitwig" => Self::Bitwig,
            "dark" => Self::Dark,
            "light" => Self::Light,
            "high_contrast" => Self::HighContrast,
            "lynx_dark" => Self::LynxDark,
            "lynx_light" => Self::LynxLight,
            "lynx_ocean" => Self::LynxOcean,
            "lynx_purple" => Self::LynxPurple,
            "lynx_midnight" => Self::LynxMidnight,
            _ => Self::Bitwig,
        }
    }
}

/// Función auxiliar: obtiene un &'static Theme según ExtendedThemeMode.
pub fn theme_for_extended(mode: ExtendedThemeMode) -> &'static Theme {
    match mode {
        ExtendedThemeMode::Bitwig => &BITWIG,
        ExtendedThemeMode::Dark => &T,
        ExtendedThemeMode::Light => &T_LIGHT,
        ExtendedThemeMode::HighContrast => &T_HIGH_CONTRAST,
        ExtendedThemeMode::LynxDark => &LNX_DARK,
        ExtendedThemeMode::LynxLight => &LNX_LIGHT,
        ExtendedThemeMode::LynxOcean => &LNX_OCEAN,
        ExtendedThemeMode::LynxPurple => &LNX_PURPLE,
        ExtendedThemeMode::LynxMidnight => &LNX_MIDNIGHT,
    }
}

// Instancias estáticas de los temas Lynx (mismo patrón que T, T_LIGHT, T_HIGH_CONTRAST).
// Cada una es un Theme const compilado con la paleta inspirada en Lynx Share.

pub const LNX_DARK: Theme = Theme {
    // Fondo general más claro (estilo ventana de preferencias Lynx Share); barra superior queda oscura.
    surface_0: Color32::from_rgb(38, 40, 46),
    surface_1: Color32::from_rgb(42, 44, 50),
    surface_2: Color32::from_rgb(52, 55, 62),
    surface_3: Color32::from_rgb(62, 66, 76),
    border: Color32::from_rgb(66, 70, 80),
    border_strong: Color32::from_rgb(96, 100, 112),
    text_primary: Color32::from_rgb(236, 237, 242),
    text_secondary: Color32::from_rgb(161, 166, 176),
    text_disabled: Color32::from_rgb(118, 123, 133),
    accent: Color32::from_rgb(229, 56, 59),
    accent_hover: Color32::from_rgb(242, 84, 90),
    accent_active: Color32::from_rgb(193, 42, 48),
    accent_dim: Color32::from_rgb(92, 31, 36),
    accent_hot: Color32::from_rgb(242, 84, 90),
    accent_on: Color32::from_rgb(4, 35, 11),
    state_play: Color32::from_rgb(61, 220, 132),
    state_trigger: Color32::from_rgb(240, 190, 53),
    state_stop: Color32::from_rgb(230, 140, 50),
    state_rec: Color32::from_rgb(220, 53, 53),
    selection: Color32::from_rgb(229, 56, 59),
    clip_empty: Color32::from_rgb(52, 55, 62),
    clip_playing: Color32::from_rgb(61, 220, 132),
    clip_triggered: Color32::from_rgb(240, 190, 53),
    clip_stopping: Color32::from_rgb(230, 140, 50),
    clip_rec: Color32::from_rgb(220, 53, 53),
    strip_bg: Color32::from_rgb(46, 48, 56),
    strip_border: Color32::from_rgb(66, 70, 80),
    fader_track: Color32::from_rgb(24, 26, 32),
    fader_thumb: Color32::from_rgb(224, 226, 232),
    meter_low: Color32::from_rgb(61, 220, 132),
    meter_mid: Color32::from_rgb(245, 197, 66),
    meter_high: Color32::from_rgb(245, 59, 63),
    knob_bg: Color32::from_rgb(54, 58, 68),
    knob_arc: Color32::from_rgb(197, 201, 209),
    piano_white: Color32::from_rgb(236, 237, 240),
    piano_black: Color32::from_rgb(22, 24, 30),
    piano_note: Color32::from_rgb(229, 56, 59),
    piano_head: Color32::from_rgb(242, 84, 90),
    text_dim: Color32::from_rgb(118, 123, 133),
    text_bright: Color32::from_rgb(236, 237, 242),
    accent_gold: Color32::from_rgb(200, 165, 80),
    accent_green: Color32::from_rgb(229, 56, 59),
    bg: Color32::from_rgb(38, 40, 46),
    panel: Color32::from_rgb(42, 44, 50),
    panel_raised: Color32::from_rgb(52, 55, 62),
    transport_bg: Color32::from_rgb(23, 24, 29),
};

pub const LNX_LIGHT: Theme = Theme {
    surface_0: Color32::from_rgb(242, 243, 246),
    surface_1: Color32::from_rgb(255, 255, 255),
    surface_2: Color32::from_rgb(230, 233, 238),
    surface_3: Color32::from_rgb(214, 219, 227),
    border: Color32::from_rgb(196, 201, 210),
    border_strong: Color32::from_rgb(150, 156, 168),
    text_primary: Color32::from_rgb(28, 30, 36),
    text_secondary: Color32::from_rgb(141, 144, 152),
    text_disabled: Color32::from_rgb(96, 99, 108),
    accent: Color32::from_rgb(229, 56, 59),
    accent_hover: Color32::from_rgb(242, 84, 90),
    accent_active: Color32::from_rgb(193, 42, 48),
    accent_dim: Color32::from_rgb(92, 31, 36),
    accent_hot: Color32::from_rgb(242, 84, 90),
    accent_on: Color32::from_rgb(4, 35, 11),
    state_play: Color32::from_rgb(61, 220, 132),
    state_trigger: Color32::from_rgb(240, 190, 53),
    state_stop: Color32::from_rgb(230, 140, 50),
    state_rec: Color32::from_rgb(220, 53, 53),
    selection: Color32::from_rgb(229, 56, 59),
    clip_empty: Color32::from_rgb(230, 233, 238),
    clip_playing: Color32::from_rgb(61, 220, 132),
    clip_triggered: Color32::from_rgb(240, 190, 53),
    clip_stopping: Color32::from_rgb(230, 140, 50),
    clip_rec: Color32::from_rgb(220, 53, 53),
    strip_bg: Color32::from_rgb(236, 238, 242),
    strip_border: Color32::from_rgb(196, 201, 210),
    fader_track: Color32::from_rgb(210, 214, 222),
    fader_thumb: Color32::from_rgb(60, 64, 74),
    meter_low: Color32::from_rgb(61, 220, 132),
    meter_mid: Color32::from_rgb(210, 160, 32),
    meter_high: Color32::from_rgb(220, 30, 38),
    knob_bg: Color32::from_rgb(220, 224, 232),
    knob_arc: Color32::from_rgb(229, 56, 59),
    piano_white: Color32::from_rgb(252, 252, 252),
    piano_black: Color32::from_rgb(50, 52, 60),
    piano_note: Color32::from_rgb(229, 56, 59),
    piano_head: Color32::from_rgb(242, 84, 90),
    text_dim: Color32::from_rgb(141, 144, 152),
    text_bright: Color32::from_rgb(28, 30, 36),
    accent_gold: Color32::from_rgb(200, 165, 80),
    accent_green: Color32::from_rgb(229, 56, 59),
    bg: Color32::from_rgb(242, 243, 246),
    panel: Color32::from_rgb(255, 255, 255),
    panel_raised: Color32::from_rgb(230, 233, 238),
    transport_bg: Color32::from_rgb(236, 238, 242),
};

pub const LNX_HIGH_CONTRAST: Theme = Theme {
    surface_0: Color32::from_rgb(0, 0, 0),
    surface_1: Color32::from_rgb(18, 18, 18),
    surface_2: Color32::from_rgb(34, 34, 34),
    surface_3: Color32::from_rgb(56, 56, 56),
    border: Color32::from_rgb(140, 140, 140),
    border_strong: Color32::from_rgb(220, 220, 220),
    text_primary: Color32::from_rgb(255, 255, 255),
    text_secondary: Color32::from_rgb(220, 220, 220),
    text_disabled: Color32::from_rgb(160, 160, 160),
    text_dim: Color32::from_rgb(220, 220, 220),
    text_bright: Color32::from_rgb(255, 255, 255),
    accent: Color32::from_rgb(229, 56, 59),
    accent_hover: Color32::from_rgb(242, 84, 90),
    accent_active: Color32::from_rgb(193, 42, 48),
    accent_dim: Color32::from_rgb(92, 31, 36),
    accent_hot: Color32::from_rgb(242, 84, 90),
    accent_on: Color32::from_rgb(4, 35, 11),
    state_play: Color32::from_rgb(61, 220, 132),
    state_trigger: Color32::from_rgb(240, 190, 53),
    state_stop: Color32::from_rgb(230, 140, 50),
    state_rec: Color32::from_rgb(220, 53, 53),
    selection: Color32::from_rgb(120, 190, 255),
    clip_empty: Color32::from_rgb(34, 34, 34),
    clip_playing: Color32::from_rgb(61, 220, 132),
    clip_triggered: Color32::from_rgb(240, 190, 53),
    clip_stopping: Color32::from_rgb(230, 140, 50),
    clip_rec: Color32::from_rgb(220, 53, 53),
    strip_bg: Color32::from_rgb(18, 20, 26),
    strip_border: Color32::from_rgb(140, 140, 140),
    fader_track: Color32::from_rgb(12, 13, 17),
    fader_thumb: Color32::from_rgb(224, 226, 232),
    meter_low: Color32::from_rgb(61, 220, 132),
    meter_mid: Color32::from_rgb(245, 197, 66),
    meter_high: Color32::from_rgb(245, 59, 63),
    knob_bg: Color32::from_rgb(30, 33, 42),
    knob_arc: Color32::from_rgb(197, 201, 209),
    piano_white: Color32::from_rgb(236, 237, 240),
    piano_black: Color32::from_rgb(14, 16, 20),
    piano_note: Color32::from_rgb(229, 56, 59),
    piano_head: Color32::from_rgb(242, 84, 90),
    accent_gold: Color32::from_rgb(200, 165, 80),
    accent_green: Color32::from_rgb(229, 56, 59),
    bg: Color32::from_rgb(0, 0, 0),
    panel: Color32::from_rgb(18, 18, 18),
    panel_raised: Color32::from_rgb(34, 34, 34),
    transport_bg: Color32::from_rgb(12, 13, 18),
};

pub const LNX_OCEAN: Theme = Theme {
    surface_0: Color32::from_rgb(14, 15, 18),
    surface_1: Color32::from_rgb(21, 22, 26),
    surface_2: Color32::from_rgb(27, 29, 34),
    surface_3: Color32::from_rgb(35, 38, 44),
    border: Color32::from_rgb(42, 45, 52),
    border_strong: Color32::from_rgb(59, 63, 72),
    text_primary: Color32::from_rgb(236, 237, 242),
    text_secondary: Color32::from_rgb(161, 166, 176),
    text_disabled: Color32::from_rgb(118, 123, 133),
    text_dim: Color32::from_rgb(161, 166, 176),
    text_bright: Color32::from_rgb(236, 237, 242),
    accent: Color32::from_rgb(110, 168, 254),
    accent_hover: Color32::from_rgb(130, 180, 255),
    accent_active: Color32::from_rgb(86, 155, 235),
    accent_dim: Color32::from_rgb(52, 120, 185),
    accent_hot: Color32::from_rgb(130, 180, 255),
    accent_on: Color32::from_rgb(4, 35, 11),
    state_play: Color32::from_rgb(61, 220, 132),
    state_trigger: Color32::from_rgb(240, 190, 53),
    state_stop: Color32::from_rgb(230, 140, 50),
    state_rec: Color32::from_rgb(220, 53, 53),
    selection: Color32::from_rgb(110, 168, 254),
    clip_empty: Color32::from_rgb(27, 29, 34),
    clip_playing: Color32::from_rgb(61, 220, 132),
    clip_triggered: Color32::from_rgb(240, 190, 53),
    clip_stopping: Color32::from_rgb(230, 140, 50),
    clip_rec: Color32::from_rgb(220, 53, 53),
    strip_bg: Color32::from_rgb(30, 32, 38),
    strip_border: Color32::from_rgb(42, 45, 52),
    fader_track: Color32::from_rgb(26, 27, 30),
    fader_thumb: Color32::from_rgb(224, 226, 232),
    meter_low: Color32::from_rgb(61, 220, 132),
    meter_mid: Color32::from_rgb(245, 197, 66),
    meter_high: Color32::from_rgb(245, 59, 63),
    knob_bg: Color32::from_rgb(46, 49, 58),
    knob_arc: Color32::from_rgb(197, 201, 209),
    piano_white: Color32::from_rgb(236, 237, 240),
    piano_black: Color32::from_rgb(22, 24, 30),
    piano_note: Color32::from_rgb(110, 168, 254),
    piano_head: Color32::from_rgb(130, 180, 255),
    accent_gold: Color32::from_rgb(200, 165, 80),
    accent_green: Color32::from_rgb(63, 212, 90),
    bg: Color32::from_rgb(14, 15, 18),
    panel: Color32::from_rgb(21, 22, 26),
    panel_raised: Color32::from_rgb(27, 29, 34),
    transport_bg: Color32::from_rgb(23, 24, 29),
};

pub const LNX_PURPLE: Theme = Theme {
    surface_0: Color32::from_rgb(14, 15, 18),
    surface_1: Color32::from_rgb(21, 22, 26),
    surface_2: Color32::from_rgb(27, 29, 34),
    surface_3: Color32::from_rgb(35, 38, 44),
    border: Color32::from_rgb(42, 45, 52),
    border_strong: Color32::from_rgb(59, 63, 72),
    text_primary: Color32::from_rgb(236, 237, 242),
    text_secondary: Color32::from_rgb(161, 166, 176),
    text_disabled: Color32::from_rgb(118, 123, 133),
    accent: Color32::from_rgb(170, 50, 200),
    accent_hover: Color32::from_rgb(180, 60, 210),
    accent_active: Color32::from_rgb(150, 30, 170),
    accent_dim: Color32::from_rgb(80, 10, 130),
    accent_hot: Color32::from_rgb(180, 60, 210),
    accent_on: Color32::from_rgb(4, 35, 11),
    state_play: Color32::from_rgb(61, 220, 132),
    state_trigger: Color32::from_rgb(240, 190, 53),
    state_stop: Color32::from_rgb(230, 140, 50),
    state_rec: Color32::from_rgb(220, 53, 53),
    selection: Color32::from_rgb(170, 50, 200),
    clip_empty: Color32::from_rgb(27, 29, 34),
    clip_playing: Color32::from_rgb(61, 220, 132),
    clip_triggered: Color32::from_rgb(240, 190, 53),
    clip_stopping: Color32::from_rgb(230, 140, 50),
    clip_rec: Color32::from_rgb(220, 53, 53),
    strip_bg: Color32::from_rgb(30, 32, 38),
    strip_border: Color32::from_rgb(42, 45, 52),
    fader_track: Color32::from_rgb(26, 27, 30),
    fader_thumb: Color32::from_rgb(224, 226, 232),
    meter_low: Color32::from_rgb(170, 50, 200),
    meter_mid: Color32::from_rgb(245, 197, 66),
    meter_high: Color32::from_rgb(245, 59, 63),
    knob_bg: Color32::from_rgb(46, 49, 58),
    knob_arc: Color32::from_rgb(197, 201, 209),
    piano_white: Color32::from_rgb(236, 237, 240),
    piano_black: Color32::from_rgb(22, 24, 30),
    piano_note: Color32::from_rgb(170, 50, 200),
    piano_head: Color32::from_rgb(180, 60, 210),
    text_dim: Color32::from_rgb(161, 166, 176),
    text_bright: Color32::from_rgb(236, 237, 242),
    accent_gold: Color32::from_rgb(200, 165, 80),
    accent_green: Color32::from_rgb(229, 56, 59),
    bg: Color32::from_rgb(14, 15, 18),
    panel: Color32::from_rgb(21, 22, 26),
    panel_raised: Color32::from_rgb(27, 29, 34),
    transport_bg: Color32::from_rgb(23, 24, 29),
};

pub const LNX_MIDNIGHT: Theme = Theme {
    surface_0: Color32::from_rgb(8, 9, 12),
    surface_1: Color32::from_rgb(12, 13, 17),
    surface_2: Color32::from_rgb(18, 20, 25),
    surface_3: Color32::from_rgb(25, 28, 35),
    border: Color32::from_rgb(35, 38, 48),
    border_strong: Color32::from_rgb(60, 64, 78),
    text_primary: Color32::from_rgb(236, 237, 242),
    text_secondary: Color32::from_rgb(161, 166, 176),
    text_disabled: Color32::from_rgb(118, 123, 133),
    accent: Color32::from_rgb(229, 56, 59),
    accent_hover: Color32::from_rgb(242, 84, 90),
    accent_active: Color32::from_rgb(193, 42, 48),
    accent_dim: Color32::from_rgb(92, 31, 36),
    accent_hot: Color32::from_rgb(242, 84, 90),
    accent_on: Color32::from_rgb(4, 35, 11),
    state_play: Color32::from_rgb(61, 220, 132),
    state_trigger: Color32::from_rgb(240, 190, 53),
    state_stop: Color32::from_rgb(230, 140, 50),
    state_rec: Color32::from_rgb(220, 53, 53),
    selection: Color32::from_rgb(229, 56, 59),
    clip_empty: Color32::from_rgb(18, 20, 25),
    clip_playing: Color32::from_rgb(61, 220, 132),
    clip_triggered: Color32::from_rgb(240, 190, 53),
    clip_stopping: Color32::from_rgb(230, 140, 50),
    clip_rec: Color32::from_rgb(220, 53, 53),
    strip_bg: Color32::from_rgb(18, 20, 26),
    strip_border: Color32::from_rgb(35, 38, 48),
    fader_track: Color32::from_rgb(12, 13, 17),
    fader_thumb: Color32::from_rgb(224, 226, 232),
    meter_low: Color32::from_rgb(61, 220, 132),
    meter_mid: Color32::from_rgb(245, 197, 66),
    meter_high: Color32::from_rgb(245, 59, 63),
    knob_bg: Color32::from_rgb(30, 33, 42),
    knob_arc: Color32::from_rgb(197, 201, 209),
    piano_white: Color32::from_rgb(236, 237, 240),
    piano_black: Color32::from_rgb(14, 16, 20),
    piano_note: Color32::from_rgb(229, 56, 59),
    piano_head: Color32::from_rgb(242, 84, 90),
    text_dim: Color32::from_rgb(161, 166, 176),
    text_bright: Color32::from_rgb(236, 237, 242),
    accent_gold: Color32::from_rgb(200, 165, 80),
    accent_green: Color32::from_rgb(229, 56, 59),
    bg: Color32::from_rgb(8, 9, 12),
    panel: Color32::from_rgb(12, 13, 17),
    panel_raised: Color32::from_rgb(18, 20, 25),
    transport_bg: Color32::from_rgb(12, 13, 18),
};

// ── Métodos lynx_* en impl Theme ──────────────────────────────────────────
// Estos métodos permiten crear los temas Lynx desde el impl Theme,
// para que theme_for_extended pueda referenciarlos cómodamente.

impl Theme {
    /// Tema oscuro inspirado en Lynx Share.
    pub const fn lynx_dark() -> Self {
        Self {
            surface_0: Color32::from_rgb(14, 15, 18),
            surface_1: Color32::from_rgb(21, 22, 26),
            surface_2: Color32::from_rgb(27, 29, 34),
            surface_3: Color32::from_rgb(35, 38, 44),
            border: Color32::from_rgb(42, 45, 52),
            border_strong: Color32::from_rgb(59, 63, 72),
            text_primary: Color32::from_rgb(236, 237, 242),
            text_secondary: Color32::from_rgb(161, 166, 176),
            text_disabled: Color32::from_rgb(118, 123, 133),
            accent: Color32::from_rgb(229, 56, 59),
            accent_hover: Color32::from_rgb(242, 84, 90),
            accent_active: Color32::from_rgb(193, 42, 48),
            accent_dim: Color32::from_rgb(92, 31, 36),
            accent_hot: Color32::from_rgb(242, 84, 90),
            accent_on: Color32::from_rgb(4, 35, 11),
            state_play: Color32::from_rgb(61, 220, 132),
            state_trigger: Color32::from_rgb(240, 190, 53),
            state_stop: Color32::from_rgb(230, 140, 50),
            state_rec: Color32::from_rgb(220, 53, 53),
            selection: Color32::from_rgb(229, 56, 59),
            clip_empty: Color32::from_rgb(27, 29, 34),
            clip_playing: Color32::from_rgb(61, 220, 132),
            clip_triggered: Color32::from_rgb(240, 190, 53),
            clip_stopping: Color32::from_rgb(230, 140, 50),
            clip_rec: Color32::from_rgb(220, 53, 53),
            strip_bg: Color32::from_rgb(30, 32, 38),
            strip_border: Color32::from_rgb(42, 45, 52),
            fader_track: Color32::from_rgb(26, 27, 30),
            fader_thumb: Color32::from_rgb(224, 226, 232),
            meter_low: Color32::from_rgb(61, 220, 132),
            meter_mid: Color32::from_rgb(245, 197, 66),
            meter_high: Color32::from_rgb(245, 59, 63),
            knob_bg: Color32::from_rgb(46, 49, 58),
            knob_arc: Color32::from_rgb(197, 201, 209),
            piano_white: Color32::from_rgb(236, 237, 240),
            piano_black: Color32::from_rgb(22, 24, 30),
            piano_note: Color32::from_rgb(229, 56, 59),
            piano_head: Color32::from_rgb(242, 84, 90),
            text_dim: Color32::from_rgb(118, 123, 133),
            text_bright: Color32::from_rgb(236, 237, 242),
            accent_gold: Color32::from_rgb(200, 165, 80),
            accent_green: Color32::from_rgb(229, 56, 59),
            bg: Color32::from_rgb(14, 15, 18),
            panel: Color32::from_rgb(21, 22, 26),
            panel_raised: Color32::from_rgb(27, 29, 34),
            transport_bg: Color32::from_rgb(23, 24, 29),
        }
    }

    /// Tema claro inspirado en Lynx Share.
    pub const fn lynx_light() -> Self {
        Self {
            surface_0: Color32::from_rgb(242, 243, 246),
            surface_1: Color32::from_rgb(255, 255, 255),
            surface_2: Color32::from_rgb(230, 233, 238),
            surface_3: Color32::from_rgb(214, 219, 227),
            border: Color32::from_rgb(196, 201, 210),
            border_strong: Color32::from_rgb(150, 156, 168),
            text_primary: Color32::from_rgb(28, 30, 36),
            text_secondary: Color32::from_rgb(141, 144, 152),
            text_disabled: Color32::from_rgb(96, 99, 108),
            accent: Color32::from_rgb(229, 56, 59),
            accent_hover: Color32::from_rgb(242, 84, 90),
            accent_active: Color32::from_rgb(193, 42, 48),
            accent_dim: Color32::from_rgb(92, 31, 36),
            accent_hot: Color32::from_rgb(242, 84, 90),
            accent_on: Color32::from_rgb(4, 35, 11),
            state_play: Color32::from_rgb(61, 220, 132),
            state_trigger: Color32::from_rgb(240, 190, 53),
            state_stop: Color32::from_rgb(230, 140, 50),
            state_rec: Color32::from_rgb(220, 53, 53),
            selection: Color32::from_rgb(229, 56, 59),
            clip_empty: Color32::from_rgb(230, 233, 238),
            clip_playing: Color32::from_rgb(61, 220, 132),
            clip_triggered: Color32::from_rgb(240, 190, 53),
            clip_stopping: Color32::from_rgb(230, 140, 50),
            clip_rec: Color32::from_rgb(220, 53, 53),
            strip_bg: Color32::from_rgb(236, 238, 242),
            strip_border: Color32::from_rgb(196, 201, 210),
            fader_track: Color32::from_rgb(210, 214, 222),
            fader_thumb: Color32::from_rgb(60, 64, 74),
            meter_low: Color32::from_rgb(61, 220, 132),
            meter_mid: Color32::from_rgb(210, 160, 32),
            meter_high: Color32::from_rgb(220, 30, 38),
            knob_bg: Color32::from_rgb(220, 224, 232),
            knob_arc: Color32::from_rgb(229, 56, 59),
            piano_white: Color32::from_rgb(252, 252, 252),
            piano_black: Color32::from_rgb(50, 52, 60),
            piano_note: Color32::from_rgb(229, 56, 59),
            piano_head: Color32::from_rgb(242, 84, 90),
            text_dim: Color32::from_rgb(141, 144, 152),
            text_bright: Color32::from_rgb(28, 30, 36),
            accent_gold: Color32::from_rgb(200, 165, 80),
            accent_green: Color32::from_rgb(229, 56, 59),
            bg: Color32::from_rgb(242, 243, 246),
            panel: Color32::from_rgb(255, 255, 255),
            panel_raised: Color32::from_rgb(230, 233, 238),
            transport_bg: Color32::from_rgb(236, 238, 242),
        }
    }

    /// Tema alto contraste Lynx.
    pub const fn lynx_high_contrast() -> Self {
        let mut t = Self::dark();
        t.surface_0 = Color32::from_rgb(0, 0, 0);
        t.surface_1 = Color32::from_rgb(18, 18, 18);
        t.surface_2 = Color32::from_rgb(34, 34, 34);
        t.surface_3 = Color32::from_rgb(56, 56, 56);
        t.border = Color32::from_rgb(140, 140, 140);
        t.border_strong = Color32::from_rgb(220, 220, 220);
        t.text_primary = Color32::from_rgb(255, 255, 255);
        t.text_secondary = Color32::from_rgb(220, 220, 220);
        t.text_disabled = Color32::from_rgb(160, 160, 160);
        t.text_dim = t.text_secondary;
        t.text_bright = t.text_primary;
        t.selection = Color32::from_rgb(120, 190, 255);
        t
    }
}
fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let candidates: &[(&str, &[&str])] = &[
        (
            "inter_regular",
            &[
                "/usr/share/fonts/opentype/inter/Inter-Regular.otf",
                "/usr/share/fonts/truetype/inter/Inter-Regular.ttf",
                "/usr/share/fonts/inter/Inter-Regular.otf",
            ],
        ),
        (
            "inter_semibold",
            &[
                "/usr/share/fonts/opentype/inter/Inter-SemiBold.otf",
                "/usr/share/fonts/truetype/inter/Inter-SemiBold.ttf",
                "/usr/share/fonts/inter/Inter-SemiBold.otf",
            ],
        ),
        (
            "inter_bold",
            &[
                "/usr/share/fonts/opentype/inter/Inter-Bold.otf",
                "/usr/share/fonts/truetype/inter/Inter-Bold.ttf",
                "/usr/share/fonts/inter/Inter-Bold.otf",
            ],
        ),
        // DejaVu cubre flechas, formas geométricas y signos (✕ ✂ ▸ ★ …) que
        // Inter no trae; sin él, egui pinta un "?" en su lugar.
        (
            "dejavu_sans",
            &[
                "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
                "/usr/share/fonts/TTF/DejaVuSans.ttf",
                "/usr/share/fonts/dejavu/DejaVuSans.ttf",
            ],
        ),
        (
            "dejavu_mono",
            &[
                "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
                "/usr/share/fonts/TTF/DejaVuSansMono.ttf",
                "/usr/share/fonts/dejavu/DejaVuSansMono.ttf",
            ],
        ),
    ];
    let mut loaded_regular = false;
    let mut loaded_semibold = false;
    for (name, paths) in candidates {
        if let Some(bytes) = paths.iter().find_map(|p| std::fs::read(p).ok()) {
            fonts
                .font_data
                .insert((*name).to_owned(), egui::FontData::from_owned(bytes));
            if *name == "inter_regular" {
                loaded_regular = true;
            }
            if *name == "inter_semibold" || *name == "inter_bold" {
                loaded_semibold = true;
            }
        }
    }
    let has_dejavu = fonts.font_data.contains_key("dejavu_sans");
    if loaded_regular {
        fonts
            .families
            .entry(egui::FontFamily::Proportional)
            .or_default()
            .insert(0, "inter_regular".to_owned());
    }
    if loaded_semibold {
        let bold_name = if fonts.font_data.contains_key("inter_bold") {
            "inter_bold"
        } else {
            "inter_semibold"
        };
        let mut familia = vec![
            bold_name.to_owned(),
            "inter_regular".to_owned(),
            "Ubuntu-Light".to_owned(),
            "NotoEmoji-Regular".to_owned(),
            "emoji-icon-font".to_owned(),
        ];
        if has_dejavu {
            familia.push("dejavu_sans".to_owned());
        }
        fonts
            .families
            .insert(egui::FontFamily::Name("semibold".into()), familia);
        fonts
            .families
            .entry(egui::FontFamily::Proportional)
            .or_default()
            .insert(0, "inter_regular".to_owned());
    }
    let has_dejavu_mono = fonts.font_data.contains_key("dejavu_mono");
    if has_dejavu_mono {
        fonts
            .families
            .entry(egui::FontFamily::Monospace)
            .or_default()
            .insert(0, "dejavu_mono".to_owned());
    }
    if has_dejavu {
        // Al final: los emojis siguen usando las fuentes de egui y el resto de
        // signos caen en DejaVu en vez de convertirse en tofu.
        for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
            fonts
                .families
                .entry(family)
                .or_default()
                .push("dejavu_sans".to_owned());
        }
    }
    // Barlow Semi Condensed (SIL OFL 1.1), la tipografía del estilo Bitwig.
    fonts.font_data.insert(
        "barlow_regular".to_owned(),
        egui::FontData::from_static(include_bytes!(
            "../assets/fonts/Barlow/BarlowSemiCondensed-Regular.ttf"
        )),
    );
    fonts.font_data.insert(
        "barlow_semibold".to_owned(),
        egui::FontData::from_static(include_bytes!(
            "../assets/fonts/Barlow/BarlowSemiCondensed-SemiBold.ttf"
        )),
    );
    fonts
        .families
        .entry(egui::FontFamily::Proportional)
        .or_default()
        .insert(0, "barlow_regular".to_owned());
    // Familia "lcd": cifras condensadas del visor de transporte.
    fonts.font_data.insert(
        "barlow_lcd".to_owned(),
        egui::FontData::from_static(include_bytes!(
            "../assets/fonts/Barlow/BarlowCondensed-Medium.ttf"
        )),
    );
    let mut lcd = vec!["barlow_lcd".to_owned()];
    lcd.extend(fonts.families[&egui::FontFamily::Proportional].iter().cloned());
    fonts.families.insert(egui::FontFamily::Name("lcd".into()), lcd);
    let mut semi = vec!["barlow_semibold".to_owned()];
    semi.extend(fonts.families[&egui::FontFamily::Proportional].iter().cloned());
    fonts
        .families
        .insert(egui::FontFamily::Name("semibold".into()), semi);
    ctx.set_fonts(fonts);
}

pub fn semibold_font(size: f32) -> egui::FontId {
    egui::FontId::new(size, egui::FontFamily::Name("semibold".into()))
}

pub fn mono_font(size: f32) -> egui::FontId {
    egui::FontId::new(size, egui::FontFamily::Monospace)
}

pub fn apply(ctx: &egui::Context) {
    if !lanzadera_core::config::get().bitwig_skin_applied {
        lanzadera_core::config::update(|c| {
            c.theme_mode = "bitwig".to_string();
            c.bitwig_skin_applied = true;
        });
    }
    let cfg = lanzadera_core::config::get();
    let mode = ExtendedThemeMode::from_str(&cfg.theme_mode);
    let density = Density::from_str(&cfg.density);
    apply_mode(ctx, mode);
    apply_density(ctx, density);
}

pub fn apply_density(ctx: &egui::Context, density: Density) {
    let mut style = (*ctx.style()).clone();
    let sp = density.spacing();
    style.spacing.item_spacing = egui::vec2(sp.sm, sp.xs);
    style.spacing.button_padding = density.button_padding();
    ctx.set_style(style);
}

pub fn apply_mode(ctx: &egui::Context, mode: ExtendedThemeMode) {
    install_fonts(ctx);
    set_active(mode);
    let t = theme_for_extended(mode);
    let visuals = match mode {
        ExtendedThemeMode::Light | ExtendedThemeMode::LynxLight => egui::Visuals::light(),
        ExtendedThemeMode::Bitwig | ExtendedThemeMode::Dark | ExtendedThemeMode::HighContrast | ExtendedThemeMode::LynxDark | ExtendedThemeMode::LynxOcean | ExtendedThemeMode::LynxPurple | ExtendedThemeMode::LynxMidnight => egui::Visuals::dark(),
    };
    let mut v = visuals;
    let hue = theme_hue();
    let accent = hue_shift_color(t.accent, hue);
    let accent_dim = hue_shift_color(t.accent_dim, hue);
    v.selection.bg_fill = accent_dim;
    v.selection.stroke.color = hue_shift_color(t.text_bright, hue*0.15);
    v.hyperlink_color = accent;
    v.panel_fill = t.bg;
    v.window_fill = t.panel;
    v.extreme_bg_color = t.fader_track;
    v.faint_bg_color = t.panel_raised;
    v.window_rounding = Rounding::same(RADIUS.lg);
    v.menu_rounding = Rounding::same(RADIUS.lg);
    v.widgets.noninteractive.rounding = Rounding::same(RADIUS.md - 1.0);
    v.widgets.inactive.rounding = Rounding::same(RADIUS.md - 1.0);
    v.widgets.hovered.rounding = Rounding::same(RADIUS.md - 1.0);
    v.widgets.active.rounding = Rounding::same(RADIUS.md - 1.0);
    v.widgets.noninteractive.bg_fill = t.panel;
    v.widgets.noninteractive.fg_stroke.color = t.text_bright;
    v.widgets.inactive.bg_fill = t.panel_raised;
    v.widgets.inactive.fg_stroke.color = t.text_bright;
    v.widgets.hovered.bg_fill = t.surface_3;
    v.widgets.hovered.fg_stroke.color = t.text_bright;
    v.widgets.active.bg_fill = t.accent_active;
    v.widgets.active.fg_stroke.color = t.text_bright;
    v.selection.bg_fill =
        Color32::from_rgba_unmultiplied(t.selection.r(), t.selection.g(), t.selection.b(), 45);
    v.selection.stroke.color = t.accent;
    v.hyperlink_color = t.accent;
    v.warn_fg_color = Color32::from_rgb(240, 190, 55);
    v.error_fg_color = Color32::from_rgb(235, 80, 70);
    if mode == ExtendedThemeMode::Bitwig {
        let r = Rounding::same(crate::bitwig::RADIUS);
        v.window_rounding = Rounding::same(4.0);
        v.menu_rounding = r;
        v.widgets.noninteractive.rounding = r;
        v.widgets.inactive.rounding = r;
        v.widgets.hovered.rounding = r;
        v.widgets.active.rounding = r;
        v.widgets.inactive.weak_bg_fill = t.surface_2;
        v.widgets.hovered.weak_bg_fill = t.surface_3;
        v.widgets.active.weak_bg_fill = t.accent;
        v.widgets.active.fg_stroke.color = t.accent_on;
        v.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, t.accent);
        v.widgets.inactive.bg_stroke = egui::Stroke::new(1.0, t.border);
        v.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, t.border);
        v.selection.bg_fill = Color32::from_rgba_unmultiplied(255, 122, 0, 80);
    }
    ctx.set_visuals(v);

    let mut s = (*ctx.style()).clone();
    s.spacing.item_spacing = vec2(6.0, 5.0);
    s.spacing.button_padding = vec2(10.0, 5.0);
    s.spacing.indent = 14.0;
    s.spacing.interact_size.y = 26.0;
    // Aire entre el texto y los bordes de ventanas, menús y tooltips (antes iba pegado).
    s.spacing.window_margin = egui::Margin::same(14.0);
    s.spacing.menu_margin = egui::Margin::symmetric(8.0, 6.0);
    s.spacing.menu_spacing = 3.0;
    s.spacing.tooltip_width = 360.0;
    s.text_styles
        .insert(egui::TextStyle::Body, egui::FontId::proportional(13.5));
    s.text_styles
        .insert(egui::TextStyle::Button, egui::FontId::proportional(13.5));
    s.text_styles
        .insert(egui::TextStyle::Small, egui::FontId::proportional(11.5));
    s.text_styles
        .insert(egui::TextStyle::Heading, crate::theme::semibold_font(17.0));
    ctx.set_style(s);
}

#[cfg(test)]
mod status_color_tests {
    use super::*;

    #[test]
    fn la_alerta_del_dsp_es_igual_en_todos_los_temas() {
        // No depende del tema: verde, ámbar y rojo fijos en los umbrales 70 y 90.
        assert_eq!(dsp_status_color(0.0), STATUS_OK);
        assert_eq!(dsp_status_color(69.9), STATUS_OK);
        assert_eq!(dsp_status_color(70.0), STATUS_WARN);
        assert_eq!(dsp_status_color(89.9), STATUS_WARN);
        assert_eq!(dsp_status_color(90.0), STATUS_CRIT);
        assert_eq!(dsp_status_color(100.0), STATUS_CRIT);
    }
}
