//! One neutral palette, light and dark, following the system appearance.

use gpui::{Rgba, WindowAppearance, rgb};

#[derive(Clone, Copy)]
pub struct Theme {
    pub bg: Rgba,
    pub sidebar: Rgba,
    pub surface: Rgba,
    pub raised: Rgba,
    pub border: Rgba,
    pub border_strong: Rgba,
    pub hover: Rgba,
    pub selected: Rgba,
    pub text: Rgba,
    pub muted: Rgba,
    pub faint: Rgba,
    pub accent: Rgba,
    pub accent_text: Rgba,
    pub accent_soft: Rgba,
    pub highlight: Rgba,
    pub danger: Rgba,
    pub danger_soft: Rgba,
    pub warn: Rgba,
    pub warn_soft: Rgba,
    pub success: Rgba,
    /// YAML syntax colours.
    pub syn_key: Rgba,
    pub syn_string: Rgba,
    pub syn_number: Rgba,
    pub syn_literal: Rgba,
    pub dark: bool,
}

pub const MONO: &str = "Menlo";

impl Theme {
    pub fn for_appearance(a: WindowAppearance) -> Self {
        match a {
            WindowAppearance::Dark | WindowAppearance::VibrantDark => Self::dark(),
            _ => Self::light(),
        }
    }

    fn light() -> Self {
        Self {
            bg: rgb(0xffffff),
            sidebar: rgb(0xf6f7f9),
            surface: rgb(0xffffff),
            raised: rgb(0xffffff),
            border: rgb(0xe6e8ec),
            border_strong: rgb(0xd5d9e0),
            hover: rgb(0xf1f3f6),
            selected: rgb(0xe8effd),
            text: rgb(0x1b1f27),
            muted: rgb(0x5f6673),
            faint: rgb(0x9aa1ad),
            accent: rgb(0x2f6fed),
            accent_text: rgb(0xffffff),
            accent_soft: rgb(0xe8effd),
            highlight: rgb(0xfff1b8),
            danger: rgb(0xc93a3a),
            danger_soft: rgb(0xfdecec),
            warn: rgb(0x9a6200),
            warn_soft: rgb(0xfff6e0),
            success: rgb(0x1f8a4c),
            syn_key: rgb(0x1f5fbf),
            syn_string: rgb(0x2f7d3a),
            syn_number: rgb(0xb25b00),
            syn_literal: rgb(0x8a3fb8),
            dark: false,
        }
    }

    fn dark() -> Self {
        Self {
            bg: rgb(0x16181d),
            sidebar: rgb(0x1b1e24),
            surface: rgb(0x16181d),
            raised: rgb(0x22262e),
            border: rgb(0x2a2e37),
            border_strong: rgb(0x383d48),
            hover: rgb(0x22262e),
            selected: rgb(0x1f2b44),
            text: rgb(0xe6e8ec),
            muted: rgb(0xa0a7b4),
            faint: rgb(0x6b7280),
            accent: rgb(0x5b8def),
            accent_text: rgb(0xffffff),
            accent_soft: rgb(0x1f2b44),
            highlight: rgb(0x5a4a12),
            danger: rgb(0xf07171),
            danger_soft: rgb(0x3a1f22),
            warn: rgb(0xe0b050),
            warn_soft: rgb(0x3a3020),
            success: rgb(0x4cc38a),
            syn_key: rgb(0x7aa7f5),
            syn_string: rgb(0x9fcf8a),
            syn_number: rgb(0xe5a46b),
            syn_literal: rgb(0xc792ea),
            dark: true,
        }
    }
}
