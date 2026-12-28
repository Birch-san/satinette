//! Tartan palette codes (port of `lib/tartan/palette.py` from Ink/Stitch
//! v3.3.0, GPL-3.0-or-later, which credits
//! <https://github.com/clsn/pyTartan>).
//!
//! Three notations are read, as in Ink/Stitch:
//!
//! * a thread count, `B/24 W4 B24 R2 K24 G24 W/2`: letters of the Scottish
//!   Register of Tartans ([`super::colors`]) and numbers of threads, here
//!   0.5 mm each;
//! * a page of the register (`Threadcount:` … `Pallet:` …), which brings its
//!   own colours;
//! * Ink/Stitch's own, `(#0000FF)/12.0 (#FFFFFF)2.0`: colours and
//!   millimetres.
//!
//! `?` before a width leaves the stripe out, `*` sews the colour of the stripe
//! before it there; `...` marks a sett that repeats rather than mirrors, and
//! `|` parts warp and weft where they differ.

use super::colors::register_color;
use crate::design::Color;
use crate::named_colors::SVG_COLORS;

/// Millimetres per thread of a thread count (`tt_unit`).
pub const THREAD_MM: f64 = 0.5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Render {
    /// `?` (0): a gap.
    Gap,
    /// 1
    Sewn,
    /// `*` (2): the last fill colour goes on.
    Continue,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stripe {
    pub render: Render,
    pub color: Color,
    /// mm at 100 %
    pub width: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Palette {
    pub warp: Vec<Stripe>,
    pub weft: Vec<Stripe>,
    /// The sett mirrors at its ends (else it repeats), going by the code. The
    /// fill goes by the setting of that name instead.
    pub symmetry: bool,
    pub equal_warp_weft: bool,
}

impl Palette {
    /// `Palette.update_from_code(code)`. Where Ink/Stitch would stop with an
    /// error at a malformed width, that stripe is left out.
    pub fn from_code(code: &str) -> Palette {
        let mut symmetry = !code.contains("...");
        let equal_warp_weft = !code.contains('|');
        let code = code.replace('/', "").replace("...", "");
        let (warp, weft) = if code.contains("Threadcount") {
            symmetry = !code.contains("full sett");
            (parse_register_page(&code), Vec::new())
        } else if code.contains('(') {
            let mut parts = code.split('|').map(parse_inkstitch_code);
            (parts.next().unwrap_or_default(), parts.next().unwrap_or_default())
        } else {
            (parse_thread_count(&code), Vec::new())
        };
        let weft = if equal_warp_weft { warp.clone() } else { weft };
        Palette { warp, weft, symmetry, equal_warp_weft }
    }

    /// `Palette.update_code()`: the palette in Ink/Stitch's notation.
    pub fn to_code(&self) -> String {
        let write = |stripes: &[Stripe]| -> Vec<String> {
            let mark = |r: Render| match r {
                Render::Gap => "?",
                Render::Sewn => "",
                Render::Continue => "*",
            };
            stripes.iter().map(|s| format!("({}){}{:?}", s.color.hex(), mark(s.render), s.width)).collect()
        };
        let mut code = write(&self.warp);
        if !self.equal_warp_weft {
            code.push("|".into());
            code.extend(write(&self.weft));
        }
        if self.symmetry {
            // Ink/Stitch marks both ends
            if let Some(first) = code.first_mut() {
                *first = first.replacen(')', ")/", 1);
            }
            if code.len() > 1 {
                if let Some(last) = code.last_mut() {
                    *last = last.replacen(')', ")/", 1);
                }
            }
            code.join(" ")
        } else {
            format!("...{}...", code.join(" "))
        }
    }

    /// `Palette.get_palette_width(scale, min_width, direction)`: how wide the
    /// stripes are together; those too narrow to fill count only when there
    /// are no others.
    pub fn width(stripes: &[Stripe], scale: f64, min_width: f64) -> f64 {
        let (mut width, mut stroke_width) = (0.0, 0.0);
        for stripe in stripes {
            let w = stripe.width * (scale / 100.0);
            if w >= min_width && stripe.render != Render::Continue {
                width += w;
            } else if w < min_width && stripe.render != Render::Gap {
                stroke_width += w;
            }
        }
        if width == 0.0 {
            stroke_width
        } else {
            width
        }
    }
}

fn stripe(color: Option<Color>, render: Render, width: &str, unit: f64) -> Option<Stripe> {
    let width: f64 = width.parse().ok().filter(|w: &f64| w.is_finite())?;
    // an unknown colour leaves a gap
    let render = if color.is_none() { Render::Gap } else { render };
    Some(Stripe { render, color: color.unwrap_or(Color::BLACK), width: width * unit })
}

/// The longest run of characters `ok` from the front of `s`, and the rest.
fn take(s: &str, ok: impl Fn(char) -> bool) -> (&str, &str) {
    s.split_at(s.find(|c| !ok(c)).unwrap_or(s.len()))
}

fn take_render(s: &str) -> (Render, &str) {
    match s.as_bytes().first() {
        Some(b'?') => (Render::Gap, &s[1..]),
        Some(b'*') => (Render::Continue, &s[1..]),
        _ => (Render::Sewn, s),
    }
}

fn number(c: char) -> bool {
    c.is_ascii_digit() || c == '.'
}

/// `parse_simple_code(code)`: `([a-zA-Z]+)(\?|\*)?([0-9.]*)`.
fn parse_thread_count(code: &str) -> Vec<Stripe> {
    let mut out = Vec::new();
    let mut rest = code;
    while let Some(i) = rest.find(|c: char| c.is_ascii_alphabetic()) {
        let (letters, r) = take(&rest[i..], |c| c.is_ascii_alphabetic());
        let (render, r) = take_render(r);
        let (width, r) = take(r, number);
        out.extend(stripe(register_color(letters), render, width, THREAD_MM));
        rest = r;
    }
    out
}

/// `parse_inkstitch_code(code)`: `\(([0-9A-Za-z#]+)\)(\?|\*)?([0-9.]+)`.
fn parse_inkstitch_code(code: &str) -> Vec<Stripe> {
    let mut out = Vec::new();
    let mut rest = code;
    while let Some(i) = rest.find('(') {
        rest = &rest[i + 1..];
        let (name, r) = take(rest, |c| c.is_ascii_alphanumeric() || c == '#');
        let Some(r) = r.strip_prefix(')').filter(|_| !name.is_empty()) else {
            continue;
        };
        let (render, r) = take_render(r);
        let (width, r) = take(r, number);
        out.extend(stripe(named_or_hex(name), render, width, 1.0));
        rest = r;
    }
    out
}

fn named_or_hex(name: &str) -> Option<Color> {
    if name.starts_with('#') {
        return Color::from_hex(name);
    }
    SVG_COLORS.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, [r, g, b])| Color::new(*r, *g, *b))
}

/// `parse_threadcount_code(code)`: a page of the Scottish Register.
fn parse_register_page(code: &str) -> Vec<Stripe> {
    let lines: Vec<&str> = code.lines().map(str::trim).collect();
    let after = |key: &str| lines.iter().rposition(|l| l.contains(key)).and_then(|i| lines.get(i + 1)).copied().unwrap_or_default();
    // B=0000FFBLUE;W=FFFFFFWHITE;
    let colors: Vec<(&str, Color)> = after("Pallet:")
        .split(';')
        .filter_map(|entry| {
            let (name, value) = entry.trim().split_once('=')?;
            Some((name, Color::from_hex(value.trim_start_matches('#').get(..6)?)?))
        })
        .collect();
    let mut out = Vec::new();
    let mut rest = after("Threadcount:");
    while let Some(i) = rest.find(|c: char| c.is_ascii_alphabetic()) {
        let (letters, r) = take(&rest[i..], |c| c.is_ascii_alphabetic());
        let (width, r) = take(r, number);
        out.extend(stripe(colors.iter().find(|c| c.0 == letters).map(|c| c.1), Render::Sewn, width, THREAD_MM));
        rest = r;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn brief(stripes: &[Stripe]) -> Vec<(u8, String, f64)> {
        stripes.iter().map(|s| (s.render as u8, s.color.hex(), s.width)).collect()
    }

    /// Expected stripes from Ink/Stitch's own `Palette`.
    #[test]
    fn thread_count() {
        let p = Palette::from_code("B/24 W4 B24 R2 K24 G24 W/2");
        assert!(p.symmetry && p.equal_warp_weft && p.warp == p.weft);
        let want = [("#0000ff", 12.0), ("#ffffff", 2.0), ("#0000ff", 12.0), ("#ff0000", 1.0), ("#000000", 12.0), ("#289c18", 12.0), ("#ffffff", 1.0)];
        assert_eq!(brief(&p.warp), want.map(|(c, w)| (1, c.to_string(), w)));

        let p = Palette::from_code("b24? zz3 R*4 w.5 lb10|G3");
        assert!(!p.equal_warp_weft && p.weft.is_empty());
        assert_eq!(
            brief(&p.warp),
            [(1, "#0000ff", 12.0), (0, "#000000", 1.5), (2, "#ff0000", 2.0), (1, "#ffffff", 0.25), (1, "#82cffd", 5.0), (1, "#289c18", 1.5)].map(|(r, c, w)| (r, c.to_string(), w))
        );
        assert!(Palette::from_code("R/ 24").warp.is_empty());
        assert!(Palette::from_code("").warp.is_empty());
    }

    #[test]
    fn inkstitch_code() {
        let p = Palette::from_code("(red)/5 (#00FF00)?2 (notacolor)3 (#0000ff)*4");
        assert_eq!(brief(&p.warp), [(1, "#ff0000", 5.0), (0, "#00ff00", 2.0), (0, "#000000", 3.0), (2, "#0000ff", 4.0)].map(|(r, c, w)| (r, c.to_string(), w)));
        let p = Palette::from_code("...(red)5 (blue)3...");
        assert!(!p.symmetry && p.equal_warp_weft);
        let p = Palette::from_code("(red)/5 (blue)/3 | (green)/2 (#fff)/4");
        assert_eq!(brief(&p.weft), [(1, "#008000", 2.0), (1, "#ffffff", 4.0)].map(|(r, c, w)| (r, c.to_string(), w)));
        // malformed codes give what can be read of them
        assert_eq!(Palette::from_code("(((red)1.2.3 (é)5 (blue)2 (red").warp.len(), 1);
    }

    #[test]
    fn register_page() {
        let p = Palette::from_code("Threadcount:\nB24W4B24R2K24G24W2\n\nPallet:\nB=0000FFBLUE;W=FFFFFFWHITE;R=FF0000RED;K=000000BLACK;G=289C18GREEN;\n\nThreadcount given over a half sett");
        assert_eq!(p, Palette::from_code("B/24 W4 B24 R2 K24 G24 W/2"));
    }

    #[test]
    fn codes_survive_a_round_trip() {
        for code in ["B/24 W4 B24 R2 K24 G24 W/2", "...R5 B3...", "(red)/5 (blue)?3 | (green)2 (#fff)*/4", "R/8", ""] {
            let p = Palette::from_code(code);
            assert_eq!(Palette::from_code(&p.to_code()), p, "{code}: {}", p.to_code());
        }
    }
}
