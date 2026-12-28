//! Colour letters of the Scottish Register of Tartans (port of
//! `lib/tartan/colors.py` from Ink/Stitch v3.3.0, GPL-3.0-or-later, which
//! credits <https://github.com/clsn/pyTartan>).
//!
//! The register uses a letter for several shades; as in Ink/Stitch, each
//! stands for one here.

use crate::design::Color;

pub const REGISTER_COLORS: [(&str, &str, Color); 25] = [
    ("LR", "light red", Color::new(0xE8, 0x78, 0x78)),
    ("R", "red", Color::new(0xFF, 0x00, 0x00)),
    ("DR", "dark red", Color::new(0x88, 0x00, 0x00)),
    ("O", "orange", Color::new(0xFF, 0x50, 0x00)),
    ("DO", "dark orange", Color::new(0xBE, 0x78, 0x32)),
    ("LY", "light yellow", Color::new(0xF9, 0xF5, 0xC8)),
    ("Y", "yellow", Color::new(0xFF, 0xFF, 0x00)),
    ("DY", "dark yellow", Color::new(0xC8, 0x8C, 0x00)),
    ("LG", "light green", Color::new(0xAC, 0xD7, 0x4A)),
    ("G", "green", Color::new(0x28, 0x9C, 0x18)),
    ("DG", "dark green", Color::new(0x00, 0x40, 0x28)),
    ("LB", "light blue", Color::new(0x82, 0xCF, 0xFD)),
    ("B", "blue", Color::new(0x00, 0x00, 0xFF)),
    ("DB", "dark blue", Color::new(0x00, 0x00, 0x8C)),
    ("LP", "light purple", Color::new(0xA8, 0xAC, 0xE8)),
    ("P", "purple", Color::new(0x78, 0x00, 0x78)),
    ("DP", "dark purple", Color::new(0x1E, 0x09, 0x48)),
    ("W", "white", Color::new(0xFF, 0xFF, 0xFF)),
    ("LN", "light grey", Color::new(0xE0, 0xE0, 0xE0)),
    ("N", "grey", Color::new(0xA0, 0xA0, 0xA0)),
    ("DN", "dark grey", Color::new(0x55, 0x5A, 0x64)),
    ("K", "black", Color::new(0x00, 0x00, 0x00)),
    ("LT", "light brown", Color::new(0xA0, 0x7C, 0x58)),
    ("T", "brown", Color::new(0x60, 0x38, 0x00)),
    ("DT", "dark brown", Color::new(0x44, 0x18, 0x00)),
];

/// `string_to_color(color_string)`: the colour of a register letter.
pub fn register_color(code: &str) -> Option<Color> {
    REGISTER_COLORS.iter().find(|c| c.0.eq_ignore_ascii_case(code)).map(|c| c.2)
}
