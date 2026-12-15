//! The colours and sizes of the window's parts.

use gpui::{Hsla, Rgba, rgb, rgba};

pub const BG: u32 = 0x28292b;
pub const BG_PANEL: u32 = 0x202123;
pub const BG_CANVAS: u32 = 0x171819;
pub const FG: u32 = 0xe6e6e6;
pub const FG_MUTED: u32 = 0xaaa9a8;
pub const LINE: u32 = 0x38393b;
pub const ACCENT: u32 = 0x83abda;
/// The same hue dark enough to stand out on the white page and its highlights.
pub const ACCENT_PAPER: u32 = 0x2b6ab4;
pub const ERROR: u32 = 0xf2877f;

pub const FONT: &str = if cfg!(target_os = "macos") { ".SystemUIFont" } else { "Segoe UI" };
pub const FONT_SIZE: f32 = 12.0;
pub const RADIUS: f32 = 2.0;
pub const TOOLBAR_H: f32 = 32.0;
pub const STATUSBAR_H: f32 = 24.0;

/// What a pointer over something that can be pressed adds to its background.
pub fn hover() -> Rgba {
    rgba(0xffffff0f)
}

pub fn alpha(color: u32, opacity: f32) -> Hsla {
    let mut c: Hsla = rgb(color).into();
    c.a = opacity;
    c
}

fn channels(color: u32) -> [f32; 3] {
    [(color >> 16 & 0xff) as f32, (color >> 8 & 0xff) as f32, (color & 0xff) as f32]
}

/// `share` of `a` with the rest of `b`, each channel mixed as stored.
pub fn mix(a: u32, share: f32, b: u32) -> Rgba {
    let (a, b) = (channels(a), channels(b));
    let c = |i: usize| (a[i] * share + b[i] * (1.0 - share)) / 255.0;
    Rgba { r: c(0), g: c(1), b: c(2), a: 1.0 }
}

/// `#rrggbb` as a number; grey when it cannot be read.
pub fn parse_hex(color: &str) -> u32 {
    u32::from_str_radix(color.trim_start_matches('#'), 16).unwrap_or(0x888888)
}

/// The background and the text of a comment's number, in the hue of its annotation.
pub fn number_colors(annotation: &str) -> (Rgba, Rgba) {
    let c = parse_hex(annotation);
    (mix(c, 0.30, 0x3e4043), mix(c, 0.28, 0xffffff))
}
