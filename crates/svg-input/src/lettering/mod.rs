//! Lettering: text in an Ink/Stitch font, laid out along an object (port of
//! `Font.render_text` and its helpers in `lib/lettering/font.py`, v3.3.0,
//! GPL-3.0-or-later, © Ink/Stitch authors). The fonts are read from the
//! user's own Ink/Stitch install.
//!
//! Ours, not Ink/Stitch's: where the text goes. Ink/Stitch drops it in the
//! document for the user to move; here an object carrying the `lettering`
//! parameter places it: the text starts at the object's first point and runs
//! towards its last (a closed shape: along the bottom of its bounding box),
//! with the baseline on that line.

pub mod font;
mod xz;

pub use font::{find_font, font_list, Font};
use font::{reversed_variant, transform_object, Glyph, Variant};
use crate::font_svg::round_g6;
use crate::transform::Transform;
use inkstitch_core::design::{Design, Lettering, Metadata, Paint, SourceObject};
use inkstitch_core::elements::{Element, ElementKind};
use inkstitch_core::geom::{Affine, Point, PIXELS_PER_MM};
use inkstitch_core::stitches::auto_satin;
use inkstitch_core::params::ParamAccess;
use inkstitch_core::prepare::LETTERING_PARAM;
use std::sync::Arc;

pub const TEXT: &str = "lettering_text";
pub const FONT: &str = "lettering_font";
pub const SCALE: &str = "lettering_scale";
pub const ALIGN: &str = "lettering_align";
pub const BACK_AND_FORTH: &str = "lettering_back_and_forth";
pub const TRIM: &str = "lettering_trim";
pub const COLORS: &str = "lettering_colors";
pub const LETTER_SPACING: &str = "lettering_letter_spacing_mm";
pub const WORD_SPACING: &str = "lettering_word_spacing_mm";
pub const LINE_HEIGHT: &str = "lettering_line_height_mm";
/// Ours: `word` sews each word's underlay first and then its satins back
/// from the last letter; `text` does so for the whole text.
pub const UNDERLAY_FIRST: &str = "lettering_underlay_first";
pub const UNDERLAY_FIRST_NAMES: [&str; 3] = ["off", "word", "text"];

/// Every parameter lettering reads.
pub const PARAMS: [&str; 12] = inkstitch_core::prepare::LETTERING_KEYS;

/// The settings of Ink/Stitch's lettering dialog.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub text: String,
    /// 0 left, 1 centre, 2 right, 3 block (justified by words), 4 block (by letters for one-word lines).
    pub text_align: u8,
    pub back_and_forth: bool,
    /// Percent.
    pub scale: f64,
    /// 0 none, 1 after each line, 2 after each word, 3 after each letter.
    pub trim_option: u8,
    pub letter_spacing_mm: f64,
    pub word_spacing_mm: f64,
    pub line_height_mm: f64,
    /// Ours: 0 off, 1 underlay first word by word, 2 for the whole text.
    pub underlay_first: u8,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { text: String::new(), text_align: 0, back_and_forth: false, scale: 100.0, trim_option: 0, letter_spacing_mm: 0.0, word_spacing_mm: 0.0, line_height_mm: 0.0, underlay_first: 0 }
    }
}

pub const ALIGN_NAMES: [&str; 5] = ["left", "center", "right", "block", "letterspacing"];
pub const TRIM_NAMES: [&str; 4] = ["off", "line", "word", "glyph"];

impl Settings {
    pub fn from_object(obj: &SourceObject) -> Settings {
        let p = |k: &str| obj.params.get(k).map(String::as_str);
        let f = |k: &str, d: f64| p(k).and_then(|v| v.trim().parse::<f64>().ok()).filter(|v| v.is_finite()).unwrap_or(d);
        let index = |k: &str, names: &[&str]| p(k).and_then(|v| names.iter().position(|n| n.eq_ignore_ascii_case(v.trim()))).unwrap_or(0) as u8;
        Settings {
            text: p(TEXT).unwrap_or("").replace("\r\n", "\n").replace('\r', "\n"),
            text_align: index(ALIGN, &ALIGN_NAMES),
            back_and_forth: obj.get_boolean_param(BACK_AND_FORTH, false),
            scale: f(SCALE, 100.0),
            trim_option: index(TRIM, &TRIM_NAMES),
            letter_spacing_mm: f(LETTER_SPACING, 0.0),
            word_spacing_mm: f(WORD_SPACING, 0.0),
            line_height_mm: f(LINE_HEIGHT, 0.0),
            underlay_first: index(UNDERLAY_FIRST, &UNDERLAY_FIRST_NAMES),
        }
    }
}

/// A glyph placed on a line, at `x`, `y` in font pixels.
struct Placed {
    glyph: Arc<Glyph>,
    x: f64,
    y: f64,
    /// Its word's shift for block alignment (a transform on the word's group).
    word_dx: f64,
    trim_after: bool,
}

/// Text laid out in a font, in font pixels before scaling (`render_text`).
pub struct Rendered {
    /// Lines, each a list of words, each a list of glyphs, in stitching order;
    /// with each line's shift for its alignment.
    lines: Vec<(Vec<Vec<Placed>>, f64)>,
    /// Characters the font has no glyph for.
    pub missing: Vec<char>,
    pub glyph_count: usize,
}

/// The x extent of placed glyphs, as inkex measures their group's bounding
/// box: through each glyph's `transform`, which holds its position with six
/// significant digits.
fn x_extent(placed: &[&Placed]) -> Option<(f64, f64)> {
    let at = |p: &Placed| round_g6(p.x) + p.word_dx;
    let lo = placed.iter().map(|p| at(p)).fold(f64::INFINITY, f64::min);
    let hi = placed.iter().map(|p| at(p) + p.glyph.width).fold(f64::NEG_INFINITY, f64::max);
    (lo <= hi).then_some((lo, hi))
}

/// Python's `str.splitlines()`: a trailing line break makes no empty line.
fn split_lines(text: &str) -> Vec<&str> {
    let mut lines: Vec<&str> = text.split('\n').collect();
    if text.ends_with('\n') {
        lines.pop();
    }
    lines
}

/// Python's `str.strip()` for the whitespace that matters here.
fn py_strip(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace())
}

/// `Font.render_text` (without auto-satin and colour sorting).
pub fn render_text(font: &Font, settings: &Settings) -> Result<Rendered, String> {
    let variant_name = font.default_variant().ok_or_else(|| format!("The font '{}' has no variants.", font.name))?;
    let primary = font::variant(font, variant_name).ok_or_else(|| format!("The font '{}' could not be read.", font.name))?;
    let get = |v: Option<&'static str>| v.and_then(|v| font::variant(font, v)).unwrap_or_else(|| primary.clone());
    let reverses = settings.back_and_forth && font.reversible;
    let glyph_sets = if reverses { [primary.clone(), get(reversed_variant(variant_name))] } else { [primary.clone(), primary.clone()] };
    let ltr = variant_name == "ltr";
    let rtl = variant_name == "rtl";

    let mut out = Rendered { lines: Vec::new(), missing: Vec::new(), glyph_count: 0 };
    let mut y = 0.0;
    let mut max_line_width: f64 = 0.0;
    for (i, raw_line) in split_lines(&settings.text).into_iter().enumerate() {
        let glyph_set = &glyph_sets[i % 2];
        let mut line: Vec<char> = py_strip(raw_line).chars().collect();
        if font.text_direction == "rtl" {
            line.reverse();
        }
        let mut words = render_line(font, &line, y, glyph_set, settings, &mut out.missing);
        let odd_reversed = reverses && i % 2 == 1;
        if (ltr && odd_reversed) || (rtl && !odd_reversed) {
            words.reverse();
            for w in &mut words {
                w.reverse();
            }
        }
        y += font.leading + settings.line_height_mm * PIXELS_PER_MM;
        let all: Vec<&Placed> = words.iter().flatten().collect();
        // an empty line is dropped (but still moves the next one down)
        let Some((lo, hi)) = x_extent(&all) else { continue };
        let width = hi - lo;
        max_line_width = max_line_width.max(width);
        let shift = match settings.text_align {
            1 => -width / 2.0,
            2 => -width,
            _ => 0.0,
        };
        out.lines.push((words, shift));
    }
    if matches!(settings.text_align, 3 | 4) {
        for (words, _) in &mut out.lines {
            let all: Vec<&Placed> = words.iter().flatten().collect();
            let Some((lo, hi)) = x_extent(&all) else { continue };
            let distance = max_line_width - (hi - lo);
            if settings.text_align == 4 && words.len() == 1 {
                // spread the letters of a one-word line
                let n = words[0].len();
                if n > 1 {
                    let per = distance / (n - 1) as f64;
                    for (k, g) in words[0].iter_mut().enumerate().skip(1) {
                        g.x += per * k as f64;
                    }
                }
            } else if words.len() > 1 {
                let per = distance / (words.len() - 1) as f64;
                for (k, w) in words.iter_mut().enumerate().skip(1) {
                    for g in w.iter_mut() {
                        g.word_dx += per * k as f64;
                    }
                }
            }
        }
    }
    add_trims(&mut out, settings);
    out.glyph_count = out.lines.iter().flat_map(|(w, _)| w.iter()).map(Vec::len).sum();
    Ok(out)
}

/// `_render_line`: the words of one line, each a list of placed glyphs.
fn render_line(font: &Font, line: &[char], y: f64, glyph_set: &Variant, settings: &Settings, missing: &mut Vec<char>) -> Vec<Vec<Placed>> {
    let mut x = 0.0;
    let mut words = Vec::new();
    let text: String = line.iter().collect();
    for word in text.split(' ') {
        let mut chars: Vec<char> = word.chars().collect();
        let glyphs = if font.text_direction == "rtl" {
            chars.reverse();
            let mut g = word_glyphs(font, glyph_set, &chars, missing);
            g.reverse();
            g
        } else {
            word_glyphs(font, glyph_set, &chars, missing)
        };
        let mut placed = Vec::new();
        let mut last: Option<String> = None;
        for glyph in glyphs {
            let Some(glyph) = glyph else {
                x += font.word_spacing;
                last = None;
                continue;
            };
            // `_render_glyph`
            if let Some(last_name) = &last {
                let pair = if font.text_direction != "rtl" { (last_name.as_str(), glyph.name.as_str()) } else { (glyph.name.as_str(), last_name.as_str()) };
                let kerning = font.kerning_pairs.get(&format!("{} {}", pair.0, pair.1)).or_else(|| font.kerning_pairs.get(&format!("{}{}", pair.0, pair.1))).copied().unwrap_or(0.0);
                x += glyph.min_x - kerning + settings.letter_spacing_mm * PIXELS_PER_MM;
            }
            let at = x;
            let advance_default = font.horiz_adv_x_default.unwrap_or(glyph.width + glyph.min_x);
            x += font.horiz_adv_x.get(&glyph.name).copied().unwrap_or(advance_default) - glyph.min_x;
            last = Some(glyph.name.clone());
            placed.push(Placed { glyph, x: at, y, word_dx: 0.0, trim_after: false });
        }
        words.push(placed);
        x += font.word_spacing + settings.word_spacing_mm * PIXELS_PER_MM;
    }
    words
}

/// `_get_word_glyphs`.
fn word_glyphs(font: &Font, glyph_set: &Variant, word: &[char], missing: &mut Vec<char>) -> Vec<Option<Arc<Glyph>>> {
    let word: Vec<char> = match font.letter_case.as_str() {
        "upper" => word.iter().collect::<String>().to_uppercase().chars().collect(),
        "lower" => word.iter().collect::<String>().to_lowercase().chars().collect(),
        _ => word.to_vec(),
    };
    let mut glyphs = Vec::new();
    let mut skip_until = 0usize;
    let mut previous_is_binding = true;
    for i in 0..word.len() {
        if i < skip_until {
            continue;
        }
        let (glyph, len, binding) = glyph_set.next_glyph(&word, i, previous_is_binding, &font.default_glyph);
        previous_is_binding = binding;
        skip_until = i + len;
        let found = glyph.as_ref().is_some_and(|g| g.name != font.default_glyph || word[i..].iter().collect::<String>().starts_with(&g.name));
        if !found && !missing.contains(&word[i]) {
            missing.push(word[i]);
        }
        if glyph.is_none() && font.default_glyph == " " {
            glyphs.push(None);
        } else if glyph.is_none() {
            glyphs.push(glyph_set.get(&font.default_glyph).cloned());
        } else {
            glyphs.push(glyph);
        }
    }
    glyphs
}

/// `_add_trims` (trims as the "trim after" parameter, not as symbols).
fn add_trims(out: &mut Rendered, settings: &Settings) {
    if settings.trim_option == 0 {
        return;
    }
    let lines: Vec<String> = split_lines(&settings.text)
        .into_iter()
        .enumerate()
        .map(|(i, t)| if i % 2 != 0 && settings.back_and_forth { py_strip(&t.chars().rev().collect::<String>()).to_string() } else { py_strip(t).to_string() })
        .collect();
    let text: Vec<char> = lines.join("\n").chars().collect();
    let breaks: Vec<usize> = text.iter().enumerate().filter(|(_, c)| **c == ' ' || **c == '\n').map(|(i, _)| i).collect();
    let line_breaks: Vec<usize> = text.iter().enumerate().filter(|(_, c)| **c == '\n').map(|(i, _)| i).collect();
    let mut i: isize = -1;
    for placed in out.lines.iter_mut().flat_map(|(w, _)| w.iter_mut()).flat_map(|w| w.iter_mut()) {
        i += 1;
        while i >= 0 && breaks.contains(&(i as usize)) {
            i += 1;
        }
        let next = (i + 1) as usize;
        placed.trim_after = match settings.trim_option {
            3 => true,
            2 => breaks.contains(&next),
            1 => line_breaks.contains(&next),
            _ => false,
        };
    }
}

fn is_cross_stitch(o: &SourceObject) -> bool {
    o.get_str_param("fill_method", "tatami_fill") == "cross_stitch"
}

/// `_update_cross_pattern`: a cross stitch glyph keeps its number of crosses,
/// so they grow with it (`scale` in percent).
fn scale_cross_pattern(o: &mut SourceObject, scale: f64) {
    if !is_cross_stitch(o) || scale == 100.0 {
        return;
    }
    let (x, y) = o.get_split_mm_param_as_px("pattern_size_mm", (3.0, 3.0));
    let side = |v: f64| (v.max(0.1 * PIXELS_PER_MM) * (scale / 100.0)) / PIXELS_PER_MM;
    let (x, y) = (side(x), side(y));
    // As Ink/Stitch does it: only the width is written when the sides differ,
    // so oblong crosses (Ladie's present) turn square at any size but 100 %.
    o.params.insert("pattern_size_mm".into(), if x == y { format!("{x} {y}") } else { x.to_string() });
}

/// Along a sloping line the crosses turn with the letters, as in Ink/Stitch's
/// lettering along a path.
fn turn_cross_grid(o: &mut SourceObject, angle: f64) {
    if angle != 0.0 && is_cross_stitch(o) {
        let own = o.float_param("cross_rotation", 0.0);
        o.params.insert("cross_rotation".into(), (own + angle).to_string());
    }
}

/// Where the text goes on an object: the baseline's start and direction,
/// and its length.
fn anchor_line(obj: &SourceObject) -> Option<(Point, Point)> {
    let sp = obj.path.iter().find(|sp| sp.nodes.len() > 1)?;
    let (a, b) = (sp.nodes[0][1], sp.nodes[sp.nodes.len() - 1][1]);
    if !sp.closed && a.distance(b) > 1e-6 {
        return Some((a, b));
    }
    // a closed shape: along the bottom of its bounding box
    let pts: Vec<Point> = obj.path.iter().flat_map(|sp| sp.nodes.iter().map(|n| n[1])).collect();
    let (x0, x1) = pts.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |a, p| (a.0.min(p.x), a.1.max(p.x)));
    let y1 = pts.iter().map(|p| p.y).fold(f64::NEG_INFINITY, f64::max);
    (x1 > x0).then(|| (Point::new(x0, y1), Point::new(x1, y1)))
}

/// Lay out an object's lettering: the glyphs' objects in document pixels,
/// with notes and warnings.
pub fn lettering_for(obj: &SourceObject) -> Lettering {
    let settings = Settings::from_object(obj);
    let mut l = Lettering::default();
    let key = obj.params.get(FONT).map(|s| s.trim().to_string()).unwrap_or_default();
    if key.is_empty() {
        l.notes.push("Lettering: no font chosen".into());
        l.warnings.push("Choose a font for the lettering.".into());
        return l;
    }
    let Some(font) = find_font(&key) else {
        l.notes.push("Lettering".into());
        l.warnings.push(format!("The font “{key}” is not installed here (fonts are read from your Ink/Stitch installation)."));
        return l;
    };
    let shown: String = settings.text.lines().map(str::trim).filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" / ");
    l.notes.push(if shown.is_empty() { format!("Lettering in {}", font.name) } else { format!("Lettering in {}: “{shown}”", font.name) });
    if settings.text.trim().is_empty() {
        l.warnings.push("Type the text to sew.".into());
        return l;
    }
    let Some((start, end)) = anchor_line(obj) else {
        l.warnings.push("The object has no line to place the text on.".into());
        return l;
    };
    // the font's size range (Ink/Stitch's dialog keeps the scale inside it)
    let (lo, hi) = (font.min_scale * 100.0, font.max_scale * 100.0);
    let scale = settings.scale.clamp(lo.min(hi), hi.max(lo));
    let rendered = match render_text(&font, &Settings { scale, ..settings.clone() }) {
        Ok(r) => r,
        Err(e) => {
            l.warnings.push(e);
            return l;
        }
    };
    let s = scale / 100.0;
    // `size` is the letter height at 100%, in mm
    let height_mm = font.size * s;
    l.notes.push(format!(
        "Letters {height_mm:.1} mm tall at {scale:.0}% (this font is designed for {:.0}–{:.0}%, {:.1}–{:.1} mm).",
        lo,
        hi,
        font.size * font.min_scale,
        font.size * font.max_scale
    ));
    if (scale - settings.scale).abs() > 1e-9 {
        l.warnings.push(format!("{:.0}% is outside this font's range, so {scale:.0}% is used.", settings.scale));
    }
    if !rendered.missing.is_empty() {
        let list: String = rendered.missing.iter().map(|c| format!("“{c}”")).collect::<Vec<_>>().join(" ");
        l.warnings.push(format!("{} has no {list}.", font.name));
    }
    let trims = ["no trims between letters", "a trim after each line", "a trim after each word", "a trim after each letter"][settings.trim_option.min(3) as usize];
    l.notes.push(format!(
        "{} letters{}, with {trims}{}.",
        rendered.glyph_count,
        if font.auto_satin || settings.underlay_first > 0 { "" } else { ", each sewn as the font's author digitized it" },
        if settings.back_and_forth && font.reversible { "; every other line is sewn backwards, so lines join up" } else { "" }
    ));
    // the baseline: from the object's start towards its end; alignment picks the point the text hangs from
    let dir = (end - start).unit_py();
    let origin = match settings.text_align {
        1 => (start + end).div_py(2.0),
        2 => end,
        _ => start,
    };
    let place = Affine::translate(origin.x, origin.y).then_inner(&Affine::new(dir.x, dir.y, -dir.y, dir.x, 0.0, 0.0)).then_inner(&Affine::scale(s, s));
    let angle = dir.y.atan2(dir.x).to_degrees();
    let by_line = obj.params.get(COLORS).map(|v| v.trim() != "font").unwrap_or(true);
    let colour = obj.stroke.as_ref().or(obj.fill.as_ref()).map(|p| p.color());
    let label = obj.label.clone().filter(|v| !v.is_empty()).unwrap_or_else(|| "Lettering".into());
    // Ink/Stitch puts each shift on its own group as a `transform` attribute,
    // which inkex reads back with six significant digits, and composes them
    // from the innermost out (`get_node_transform`)
    let rounded = |x: f64, y: f64| Transform::translate(x, y).str_roundtrip().unwrap_or(Transform::IDENTITY);
    let place = Transform::new(place.a, place.b, place.c, place.d, place.e, place.f);
    let mut groups: Vec<GlyphGroup> = Vec::new();
    let mut word_index = 0;
    for (words, shift) in &rendered.lines {
        let line = rounded(*shift, 0.0);
        for (placed, word) in words.iter().flat_map(|w| {
            word_index += 1;
            let k = word_index;
            w.iter().map(move |p| (p, k))
        }) {
            let local = line.then_inner(&rounded(placed.word_dx, 0.0).then_inner(&rounded(placed.x, placed.y)));
            let t = place.then_inner(&local);
            let mut originals = Vec::with_capacity(placed.glyph.objects.len());
            for glyph_obj in &placed.glyph.objects {
                let mut o = glyph_obj.clone();
                if by_line {
                    if let Some(c) = colour {
                        for paint in [&mut o.fill, &mut o.stroke] {
                            if paint.is_some() {
                                *paint = Some(Paint::Solid(c));
                            }
                        }
                    }
                }
                if font.scale_cross_stitch_pattern {
                    scale_cross_pattern(&mut o, scale);
                }
                o.label = Some(format!("{label}: {}", placed.glyph.name));
                originals.push(o);
            }
            let objects = originals
                .iter()
                .map(|o| {
                    let mut o = o.clone();
                    transform_object(&mut o, &t.to_affine());
                    turn_cross_grid(&mut o, angle);
                    o
                })
                .collect();
            groups.push(GlyphGroup { local, transform: t, originals, objects, trim_after: placed.trim_after, word });
        }
    }
    if font.auto_satin {
        match apply_auto_satin(&mut groups) {
            Ok(()) => l.notes.push(
                "The font asks for auto-satin, as in Ink/Stitch: its satin columns are sewn as one run, letter by letter, cut where that keeps jumps short, travelling by running stitch that the satins then cover."
                    .into(),
            ),
            Err(e) => l.warnings.push(format!("Auto-satin could not route this text ({e}), so the letters are sewn as the font draws them.")),
        }
    }
    let mut placed_objects: Vec<(SourceObject, usize)> = Vec::new();
    for group in groups {
        let n = group.objects.len();
        for (k, mut o) in group.objects.into_iter().enumerate() {
            if group.trim_after && k + 1 == n {
                o.params.insert("trim_after".into(), "true".into());
            }
            placed_objects.push((o, group.word));
        }
    }
    if settings.underlay_first > 0 {
        let whole = settings.underlay_first == 2;
        let (objects, split) = underlay_first(placed_objects, whole);
        l.objects = objects;
        if split > 0 {
            l.notes.push(format!(
                "Underlay first, {}: the underlay of every letter{} is sewn first (a centre walk where a satin has none), from the first letter to the last, \
                 pinning the fabric; then the satins are sewn back from the last letter to the first, each from its other end, so the two passes join with no jump.{}",
                if whole { "for the whole text" } else { "word by word" },
                if whole { "" } else { " in a word (or in each part of it that the font joins without a jump, so the pass adds none)" },
                if settings.trim_option == 3 { " Trims between letters are left out, as the passes run through the letters." } else { "" }
            ));
        }
    } else {
        l.objects = placed_objects.into_iter().map(|(o, _)| o).collect();
    }
    l
}

/// A path sewn the other way: subpaths and nodes in reverse, handles swapped.
fn reversed_path(path: &[inkstitch_core::geom::SubPath]) -> Vec<inkstitch_core::geom::SubPath> {
    path.iter()
        .rev()
        .map(|sp| inkstitch_core::geom::SubPath { nodes: sp.nodes.iter().rev().map(|n| [n[2], n[1], n[0]]).collect(), ..sp.clone() })
        .collect()
}

/// Ours (`UNDERLAY_FIRST`): within each word (and each run of letters in it
/// that the font joins without a jump), or the whole text, and each run of
/// one thread colour, the satins' underlay first, in order, then
/// their top stitches back in reverse order, each satin sewn from its other
/// end (`_satin_part`). Running stitches (the font's travel under its
/// satins) are sewn in both passes, backwards the second time; fills go with
/// the satins. A trim or stop after the run's last letter goes after
/// the run; trims inside it are dropped. Returns the objects and how many
/// satins were split.
fn underlay_first(objects: Vec<(SourceObject, usize)>, whole: bool) -> (Vec<SourceObject>, usize) {
    use inkstitch_core::elements::satin::SATIN_PART;
    let metadata = Metadata::default();
    let threshold = metadata.satin_threshold_px();
    let colour = |o: &SourceObject| {
        inkstitch_core::elements::kinds_for_object(o, threshold).first().map(|&kind| Element { index: 0, obj: o, kind, metadata: &metadata }.color())
    };
    // where the text, sewn as it is, jumps or trims from one object to the
    // next: a pass there would cross that gap twice, so word by word, the
    // run ends there (letters that join stay together)
    let mut breaks = vec![false; objects.len()];
    if !whole {
        let trial = Design { objects: objects.iter().map(|(o, _)| o.clone()).collect(), ..Default::default() };
        let (plan, _) = inkstitch_core::generate_stitch_plan(&trial);
        // a short jump (an i's dot) is crossed twice at little cost: only a
        // trim or a jump of 3 mm or more ends a run
        let long = 3.0 * PIXELS_PER_MM;
        let mut prev: Option<(u32, Point)> = None;
        let mut gap = false;
        for st in plan.color_blocks.iter().flat_map(|b| b.stitches.iter()) {
            if st.trim {
                gap = true;
            }
            if st.jump {
                if prev.is_some_and(|(_, p)| p.distance(st.point()) >= long) {
                    gap = true;
                }
                continue;
            }
            if st.trim || st.stop || st.color_change {
                continue;
            }
            if prev.is_some_and(|(s, _)| s != st.source) && gap {
                if let Some(b) = breaks.get_mut(st.source as usize) {
                    *b = true;
                }
            }
            gap = false;
            prev = Some((st.source, st.point()));
        }
    }
    let mut out = Vec::with_capacity(objects.len() * 2);
    let mut split = 0;
    let mut i = 0;
    while i < objects.len() {
        let key = (if whole { 0 } else { objects[i].1 }, colour(&objects[i].0));
        let mut j = i + 1;
        while j < objects.len() && !breaks[j] && (if whole { 0 } else { objects[j].1 }, colour(&objects[j].0)) == key {
            j += 1;
        }
        let run = &objects[i..j];
        let last = &run[run.len() - 1].0;
        let ending: Vec<(&str, String)> = ["trim_after", "stop_after"].into_iter().filter_map(|k| last.params.get(k).map(|v| (k, v.clone()))).collect();
        let mut under: Vec<SourceObject> = Vec::new();
        let mut top: Vec<SourceObject> = Vec::new();
        for (o, _) in run {
            let mut o = o.clone();
            o.params.remove("trim_after");
            o.params.remove("stop_after");
            let kinds = inkstitch_core::elements::kinds_for_object(&o, threshold);
            let satin = kinds.iter().find(|k| matches!(k, ElementKind::Satin | ElementKind::ShapeSatin)).copied();
            match satin {
                Some(kind) => {
                    let mut u = o.clone();
                    // only the satin, not a fill or line the object also has
                    if kind == ElementKind::Satin {
                        u.fill = None;
                    } else {
                        u.stroke = None;
                    }
                    u.params.insert(SATIN_PART.into(), "underlay".into());
                    under.push(u);
                    o.params.insert(SATIN_PART.into(), "top_reversed".into());
                    top.push(o);
                    split += 1;
                }
                // a running stitch (the font's travel, hidden under the satins):
                // in both passes, the second time backwards
                None if kinds == [ElementKind::Stroke] => {
                    under.push(o.clone());
                    o.path = reversed_path(&o.path);
                    top.push(o);
                }
                None => top.push(o),
            }
        }
        out.extend(under);
        out.extend(top.into_iter().rev());
        if let Some(o) = out.last_mut() {
            for (k, v) in ending {
                o.params.insert(k.into(), v);
            }
        }
        i = j;
    }
    (out, split)
}

/// A glyph's group in Ink/Stitch's lettering: its objects in document
/// pixels, and the group's transform (all the groups' it sits in, composed).
struct GlyphGroup {
    /// The line's, word's and glyph's shifts: where the glyph sits in the
    /// text before it is scaled and placed.
    local: Transform,
    /// `local`, then scaled and placed along the object.
    transform: Transform,
    /// The glyph's objects in the font's own coordinates.
    originals: Vec<SourceObject>,
    objects: Vec<SourceObject>,
    trim_after: bool,
    /// Which word of the text it belongs to.
    word: usize,
}

/// `Font._apply_auto_satin`: the satin columns and strokes of all the glyphs
/// are routed together, in order (`auto_satin(preserve_order=True)`). This
/// happens before Ink/Stitch scales the text, so the routing (its 1 mm pieces,
/// the satins' centre lines) is worked out at the font's own size. Each new
/// element goes at the end of the glyph group its original came from, and is
/// written into it in the group's own coordinates (rounded again by inkex).
fn apply_auto_satin(groups: &mut [GlyphGroup]) -> inkstitch_core::error::Result<()> {
    let metadata = Metadata::default();
    let unscaled: Vec<Vec<SourceObject>> = groups
        .iter()
        .map(|g| {
            let local = g.local.to_affine();
            g.originals
                .iter()
                .map(|o| {
                    let mut o = o.clone();
                    transform_object(&mut o, &local);
                    o
                })
                .collect()
        })
        .collect();
    let mut sources: Vec<(usize, usize)> = Vec::new();
    let mut elements = Vec::new();
    for (g, objects) in unscaled.iter().enumerate() {
        for (k, o) in objects.iter().enumerate() {
            if let Some(kind) = auto_satin::routable(o, &metadata) {
                sources.push((g, k));
                elements.push(Element { index: 0, obj: o, kind, metadata: &metadata });
            }
        }
    }
    if !elements.iter().any(|e| matches!(e.kind, ElementKind::Satin | ElementKind::ShapeSatin)) {
        return Ok(());
    }
    let routed = auto_satin::auto_satin(&elements, &auto_satin::Options { preserve_order: true, ..Default::default() })?;
    drop(elements);
    let mut taken: Vec<Vec<bool>> = groups.iter().map(|g| vec![false; g.objects.len()]).collect();
    for &(g, k) in &sources {
        taken[g][k] = true;
    }
    for (group, taken) in groups.iter_mut().zip(&taken) {
        let mut k = 0;
        group.objects.retain(|_| {
            k += 1;
            !taken[k - 1]
        });
    }
    for (i, r) in routed.into_iter().enumerate() {
        let (g, k) = sources[r.source];
        let group = &mut groups[g];
        let mut obj = r.obj;
        into_group(&mut obj, &group.local, &group.transform);
        if r.satin {
            // the rest of a satin copy (clip, markers) is the original's, placed
            let mut placed = group.originals[k].clone();
            transform_object(&mut placed, &group.transform.to_affine());
            obj.clip = placed.clip;
            obj.markers = placed.markers;
            obj.knockout_original = placed.knockout_original;
        }
        obj.id = format!("{}-autosatin-{i}", obj.id);
        group.objects.push(obj);
    }
    Ok(())
}

/// `preserve_original_groups`: an element is put in its group by giving it
/// the group's inverse transform (`local`, as the group stands while the text
/// is unscaled) and applying that to its path (six significant digits again);
/// it is then read back through the group's final transform.
fn into_group(obj: &mut SourceObject, local: &Transform, group: &Transform) {
    let correction = local.inverse().and_then(|t| t.str_roundtrip());
    let back = group.to_affine();
    for sp in &mut obj.path {
        for node in &mut sp.nodes {
            for p in node.iter_mut() {
                let local = correction.map(|c| c.apply(*p)).unwrap_or(*p);
                *p = back.apply(Point::new(auto_satin::round_g6(local.x), auto_satin::round_g6(local.y)));
            }
        }
    }
}

/// Lay out the lettering of every object that asks for it.
pub fn attach(design: &mut Design) {
    for obj in &mut design.objects {
        if obj.get_boolean_param(LETTERING_PARAM, false) {
            obj.lettering = Some(Arc::new(lettering_for(obj)));
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn param_names_agree() {
        use super::*;
        for k in [TEXT, FONT, SCALE, ALIGN, BACK_AND_FORTH, TRIM, COLORS, LETTER_SPACING, WORD_SPACING, LINE_HEIGHT, UNDERLAY_FIRST] {
            assert!(PARAMS.contains(&k), "{k}");
        }
    }
}
