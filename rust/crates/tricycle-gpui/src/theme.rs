//! Dark theme palette and spacing constants for the Tricycle desktop UI.

use gpui::{Hsla, rgb};

/// Window background.
pub const BG: u32 = 0x0e0f13;
/// Card / panel background.
pub const PANEL: u32 = 0x171920;
/// Slightly lighter panel used for inputs and chips.
pub const PANEL_ALT: u32 = 0x1f222b;
/// Even lighter surface used for hover states.
pub const SURFACE_HOVER: u32 = 0x272b36;
/// Hairline borders.
pub const BORDER: u32 = 0x2b2f3a;
/// Primary text.
pub const TEXT: u32 = 0xe7e9ef;
/// Secondary text.
pub const TEXT_MUTED: u32 = 0x8d93a5;
/// Accent (blue).
pub const ACCENT: u32 = 0x4f8cff;
/// Accent hover.
pub const ACCENT_HOVER: u32 = 0x6fa0ff;
/// Danger (red).
pub const DANGER: u32 = 0xef5f5f;
/// Success (green).
pub const SUCCESS: u32 = 0x46c78a;
/// Warning (amber).
pub const WARNING: u32 = 0xf0b44c;

pub const RADIUS: f32 = 6.0;
pub const RADIUS_SM: f32 = 4.0;

pub fn bg() -> Hsla {
    rgb(BG).into()
}

pub fn panel() -> Hsla {
    rgb(PANEL).into()
}

pub fn panel_alt() -> Hsla {
    rgb(PANEL_ALT).into()
}

pub fn surface_hover() -> Hsla {
    rgb(SURFACE_HOVER).into()
}

pub fn border() -> Hsla {
    rgb(BORDER).into()
}

pub fn text() -> Hsla {
    rgb(TEXT).into()
}

pub fn text_muted() -> Hsla {
    rgb(TEXT_MUTED).into()
}

pub fn accent() -> Hsla {
    rgb(ACCENT).into()
}

pub fn accent_hover() -> Hsla {
    rgb(ACCENT_HOVER).into()
}

pub fn danger() -> Hsla {
    rgb(DANGER).into()
}

pub fn success() -> Hsla {
    rgb(SUCCESS).into()
}

pub fn warning() -> Hsla {
    rgb(WARNING).into()
}
