// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! Modelo puro del layout del mixer (sin egui).
//! Inspirado por el patrón de MixerLayout de Lynx Share (AGPL-3.0,
//! https://github.com/Ka1-S/LYNX-SHARE), adaptado a Lanzadera.
//! Ver THIRD_PARTY_NOTICES.md.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MixerLayout {
    Compact,
    Compact2,
    CompactAlt,
    Wide,
    Wide2,
    Wide3,
    WideAlt,
    ExtraLarge,
}

pub const ALL_MIXER_LAYOUTS: [MixerLayout; 8] = [
    MixerLayout::Compact,
    MixerLayout::Compact2,
    MixerLayout::CompactAlt,
    MixerLayout::Wide,
    MixerLayout::Wide2,
    MixerLayout::Wide3,
    MixerLayout::WideAlt,
    MixerLayout::ExtraLarge,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MixerLayoutSpec {
    pub strip_width: i32,
    pub gap: i32,
    pub master_width: i32,
    pub vertical_name: bool,
    pub name_low: bool,
    pub stereo_knob: bool,
    pub stacked_knobs: bool,
    pub knob_size: i32,
    pub solo_button: bool,
    pub db_readout: bool,
    pub fx_badge: bool,
    pub meter_width: i32,
}

impl MixerLayout {
    pub const fn id(self) -> &'static str {
        match self {
            MixerLayout::Compact => "compact",
            MixerLayout::Compact2 => "compact2",
            MixerLayout::CompactAlt => "compact_alt",
            MixerLayout::Wide => "wide",
            MixerLayout::Wide2 => "wide2",
            MixerLayout::Wide3 => "wide3",
            MixerLayout::WideAlt => "wide_alt",
            MixerLayout::ExtraLarge => "extra_large",
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            MixerLayout::Compact => "Compact",
            MixerLayout::Compact2 => "Compact 2",
            MixerLayout::CompactAlt => "Compact alt",
            MixerLayout::Wide => "Wide",
            MixerLayout::Wide2 => "Wide 2",
            MixerLayout::Wide3 => "Wide 3",
            MixerLayout::WideAlt => "Wide alt",
            MixerLayout::ExtraLarge => "Extra large",
        }
    }

    pub fn from_id(id: &str) -> Self {
        match id.trim() {
            "compact" => MixerLayout::Compact,
            "compact2" => MixerLayout::Compact2,
            "compact_alt" => MixerLayout::CompactAlt,
            "wide" => MixerLayout::Wide,
            "wide2" => MixerLayout::Wide2,
            "wide3" => MixerLayout::Wide3,
            "wide_alt" => MixerLayout::WideAlt,
            "extra_large" | "extralarge" => MixerLayout::ExtraLarge,
            // migración desde bool anterior
            "true" | "1" | "ancha" => MixerLayout::Wide,
            "false" | "0" | "estrecha" => MixerLayout::Compact,
            _ => MixerLayout::Wide,
        }
    }

    pub const fn default_layout() -> Self {
        MixerLayout::Wide
    }

    pub const fn spec(self) -> MixerLayoutSpec {
        match self {
            MixerLayout::Compact => MixerLayoutSpec {
                strip_width: 14,
                gap: 2,
                master_width: 28,
                vertical_name: true,
                name_low: false,
                stereo_knob: false,
                stacked_knobs: true,
                knob_size: 16,
                solo_button: true,
                db_readout: false,
                fx_badge: false,
                meter_width: 3,
            },
            MixerLayout::Compact2 => MixerLayoutSpec {
                strip_width: 18,
                gap: 2,
                master_width: 30,
                vertical_name: true,
                name_low: false,
                stereo_knob: false,
                stacked_knobs: true,
                knob_size: 16,
                solo_button: true,
                db_readout: false,
                fx_badge: false,
                meter_width: 3,
            },
            MixerLayout::CompactAlt => MixerLayoutSpec {
                strip_width: 16,
                gap: 2,
                master_width: 28,
                vertical_name: true,
                name_low: true,
                stereo_knob: false,
                stacked_knobs: true,
                knob_size: 16,
                solo_button: true,
                db_readout: false,
                fx_badge: false,
                meter_width: 3,
            },
            MixerLayout::Wide => MixerLayoutSpec {
                strip_width: 38,
                gap: 4,
                master_width: 56,
                vertical_name: true,
                name_low: false,
                stereo_knob: false,
                stacked_knobs: true,
                knob_size: 24,
                solo_button: true,
                db_readout: true,
                fx_badge: true,
                meter_width: 5,
            },
            MixerLayout::Wide2 => MixerLayoutSpec {
                strip_width: 46,
                gap: 4,
                master_width: 54,
                vertical_name: true,
                name_low: false,
                stereo_knob: false,
                stacked_knobs: true,
                knob_size: 24,
                solo_button: true,
                db_readout: true,
                fx_badge: true,
                meter_width: 4,
            },
            MixerLayout::Wide3 => MixerLayoutSpec {
                strip_width: 54,
                gap: 4,
                master_width: 60,
                vertical_name: true,
                name_low: false,
                stereo_knob: false,
                stacked_knobs: true,
                knob_size: 26,
                solo_button: true,
                db_readout: true,
                fx_badge: true,
                meter_width: 5,
            },
            MixerLayout::WideAlt => MixerLayoutSpec {
                strip_width: 42,
                gap: 4,
                master_width: 56,
                vertical_name: true,
                name_low: true,
                stereo_knob: false,
                stacked_knobs: true,
                knob_size: 24,
                solo_button: true,
                db_readout: true,
                fx_badge: true,
                meter_width: 5,
            },
            MixerLayout::ExtraLarge => MixerLayoutSpec {
                strip_width: 72,
                gap: 6,
                master_width: 78,
                vertical_name: false,
                name_low: false,
                stereo_knob: false,
                stacked_knobs: false,
                knob_size: 26,
                solo_button: true,
                db_readout: true,
                fx_badge: true,
                meter_width: 6,
            },
        }
    }

    /// ¿Es una variante "compact"?
    pub const fn is_compact(self) -> bool {
        matches!(
            self,
            MixerLayout::Compact | MixerLayout::Compact2 | MixerLayout::CompactAlt
        )
    }

    /// Migración desde el antiguo bool `mixer_wide`.
    pub const fn from_wide_bool(wide: bool) -> Self {
        if wide {
            MixerLayout::Wide
        } else {
            MixerLayout::Compact
        }
    }
}

impl Default for MixerLayout {
    fn default() -> Self {
        Self::default_layout()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widths_match_spec() {
        assert_eq!(MixerLayout::Compact.spec().strip_width, 20);
        assert_eq!(MixerLayout::Compact2.spec().strip_width, 22);
        assert_eq!(MixerLayout::CompactAlt.spec().strip_width, 20);
        assert_eq!(MixerLayout::Wide.spec().strip_width, 44);
        assert_eq!(MixerLayout::Wide2.spec().strip_width, 42);
        assert_eq!(MixerLayout::Wide3.spec().strip_width, 48);
        assert_eq!(MixerLayout::WideAlt.spec().strip_width, 44);
        assert_eq!(MixerLayout::ExtraLarge.spec().strip_width, 64);
    }

    #[test]
    fn compact_has_no_db_badge_and_thin_meter() {
        for l in [
            MixerLayout::Compact,
            MixerLayout::Compact2,
            MixerLayout::CompactAlt,
        ] {
            let s = l.spec();
            assert!(!s.db_readout);
            assert!(!s.fx_badge);
            assert_eq!(s.meter_width, 3);
            assert_eq!(s.gap, 2);
        }
    }

    #[test]
    fn wide_and_extra_have_expected_knobs() {
        assert_eq!(MixerLayout::Wide.spec().knob_size, 24);
        assert_eq!(MixerLayout::Wide3.spec().knob_size, 26);
        assert_eq!(MixerLayout::Wide2.spec().meter_width, 4);
        assert_eq!(MixerLayout::Wide.spec().meter_width, 5);
        let xl = MixerLayout::ExtraLarge.spec();
        assert_eq!(xl.knob_size, 26);
        assert!(!xl.vertical_name);
        assert!(!xl.stacked_knobs);
    }

    #[test]
    fn default_is_wide() {
        assert_eq!(MixerLayout::default(), MixerLayout::Wide);
    }

    #[test]
    fn id_roundtrip_and_migration() {
        for l in ALL_MIXER_LAYOUTS {
            assert_eq!(MixerLayout::from_id(l.id()), l);
        }
        assert_eq!(MixerLayout::from_id("true"), MixerLayout::Wide);
        assert_eq!(MixerLayout::from_id("false"), MixerLayout::Compact);
        assert_eq!(MixerLayout::from_id("unknown"), MixerLayout::Wide);
    }
}
