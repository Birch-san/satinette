//! CSS for SVG the way inkex resolves it (`inkex/styles.py`,
//! `inkex/properties.py`, `inkex/colors.py`): inline `style`, presentation
//! attributes, `<style>` sheets with simple selectors, the cascade and
//! inheritance, and colour parsing.

use crate::dom::{Dom, NodeId};
use inkstitch_core::named_colors::SVG_COLORS;
use inkstitch_core::design::Color;

#[derive(Clone, Debug, PartialEq)]
pub struct Decl {
    pub name: String,
    pub value: String,
    pub important: bool,
}

/// Parse a declaration list (`a: b; c: d !important`).
pub fn parse_declarations(s: &str) -> Vec<Decl> {
    let mut out: Vec<Decl> = Vec::new();
    for part in split_top_level(s, ';') {
        let Some((name, value)) = part.split_once(':') else { continue };
        let name = name.trim().to_string();
        if name.is_empty() {
            continue;
        }
        let mut value = value.trim();
        let mut important = false;
        if let Some(pos) = value.rfind('!') {
            if value[pos + 1..].trim().eq_ignore_ascii_case("important") {
                important = true;
                value = value[..pos].trim_end();
            }
        }
        if value.is_empty() {
            continue;
        }
        let decl = Decl { name, value: value.to_string(), important };
        // later declarations win unless an earlier one is !important
        match out.iter_mut().find(|d| d.name == decl.name) {
            Some(existing) => {
                if decl.important || !existing.important {
                    *existing = decl;
                }
            }
            None => out.push(decl),
        }
    }
    out
}

/// Split on `sep` outside parentheses and quotes.
fn split_top_level(s: &str, sep: char) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut start = 0;
    for (i, c) in s.char_indices() {
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                }
            }
            None => match c {
                '"' | '\'' => quote = Some(c),
                '(' => depth += 1,
                ')' => depth = depth.saturating_sub(1),
                c if c == sep && depth == 0 => {
                    out.push(&s[start..i]);
                    start = i + c.len_utf8();
                }
                _ => {}
            },
        }
    }
    out.push(&s[start..]);
    out
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Compound {
    tag: Option<String>,
    id: Option<String>,
    classes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
struct Selector {
    /// Compounds from left to right; `child[i]` tells whether compound `i`
    /// must be the direct parent of compound `i + 1` (`>`), otherwise any
    /// ancestor.
    compounds: Vec<Compound>,
    child: Vec<bool>,
    specificity: (u32, u32, u32),
}

#[derive(Clone, Debug)]
struct Rule {
    selectors: Vec<Selector>,
    decls: Vec<Decl>,
}

/// The document's `<style>` sheets.
#[derive(Clone, Debug, Default)]
pub struct StyleSheets {
    rules: Vec<Rule>,
}

fn parse_compound(s: &str) -> Option<Compound> {
    let mut c = Compound::default();
    let mut rest = s;
    let name_len = |t: &str| t.find(['#', '.', '[', ':', '*']).unwrap_or(t.len());
    if let Some(r) = rest.strip_prefix('*') {
        rest = r;
    } else {
        let n = name_len(rest);
        if n > 0 {
            c.tag = Some(rest[..n].to_string());
            rest = &rest[n..];
        }
    }
    while !rest.is_empty() {
        let kind = rest.as_bytes()[0];
        let body = &rest[1..];
        let n = name_len(body);
        if n == 0 {
            return None;
        }
        match kind {
            b'#' => c.id = Some(body[..n].to_string()),
            b'.' => c.classes.push(body[..n].to_string()),
            _ => return None, // attribute selectors, pseudo classes: unsupported
        }
        rest = &body[n..];
    }
    Some(c)
}

fn parse_selector(s: &str) -> Option<Selector> {
    let spaced = s.replace('>', " > ");
    let mut compounds = Vec::new();
    let mut child = Vec::new();
    let mut pending_child = false;
    for tok in spaced.split_whitespace() {
        if tok == ">" {
            if compounds.is_empty() || pending_child {
                return None;
            }
            pending_child = true;
            continue;
        }
        if tok.contains(['+', '~', '|']) {
            return None;
        }
        if !compounds.is_empty() {
            child.push(pending_child);
        }
        pending_child = false;
        compounds.push(parse_compound(tok)?);
    }
    if compounds.is_empty() || pending_child {
        return None;
    }
    let mut spec = (0, 0, 0);
    for c in &compounds {
        spec.0 += c.id.is_some() as u32;
        spec.1 += c.classes.len() as u32;
        spec.2 += c.tag.is_some() as u32;
    }
    Some(Selector { compounds, child, specificity: spec })
}

impl StyleSheets {
    /// Add the content of one `<style>` element.
    pub fn add_sheet(&mut self, css: &str) {
        // strip comments
        let mut text = String::with_capacity(css.len());
        let mut rest = css;
        while let Some(start) = rest.find("/*") {
            text.push_str(&rest[..start]);
            match rest[start + 2..].find("*/") {
                Some(end) => rest = &rest[start + 2 + end + 2..],
                None => {
                    rest = "";
                    break;
                }
            }
        }
        text.push_str(rest);

        let bytes = text.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            let Some(open_rel) = text[i..].find('{') else { break };
            let open = i + open_rel;
            let prelude = text[i..open].trim();
            // matching close brace (at-rules may nest blocks)
            let mut depth = 1;
            let mut j = open + 1;
            while j < bytes.len() && depth > 0 {
                match bytes[j] {
                    b'{' => depth += 1,
                    b'}' => depth -= 1,
                    _ => {}
                }
                j += 1;
            }
            let body_end = if depth == 0 { j - 1 } else { j };
            if !prelude.starts_with('@') {
                // a stray `;`-terminated at-rule (`@import ...;`) may precede the selector
                let prelude = prelude.rsplit(';').next().unwrap_or(prelude).trim();
                let selectors: Vec<Selector> = prelude.split(',').filter_map(|s| parse_selector(s.trim())).collect();
                if !selectors.is_empty() {
                    self.rules.push(Rule { selectors, decls: parse_declarations(&text[open + 1..body_end]) });
                }
            }
            i = j;
        }
    }

    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }
}

fn compound_matches(dom: &Dom, node: NodeId, c: &Compound) -> bool {
    if let Some(tag) = &c.tag {
        if dom.node(node).tag != *tag {
            return false;
        }
    }
    if let Some(id) = &c.id {
        if dom.attr(node, "id") != Some(id.as_str()) {
            return false;
        }
    }
    if !c.classes.is_empty() {
        let class = dom.attr(node, "class").unwrap_or("");
        if !c.classes.iter().all(|want| class.split_whitespace().any(|have| have == want)) {
            return false;
        }
    }
    true
}

fn selector_matches(dom: &Dom, node: NodeId, sel: &Selector) -> bool {
    fn go(dom: &Dom, node: NodeId, sel: &Selector, idx: usize) -> bool {
        if !compound_matches(dom, node, &sel.compounds[idx]) {
            return false;
        }
        if idx == 0 {
            return true;
        }
        if sel.child[idx - 1] {
            dom.parent(node).is_some_and(|p| go(dom, p, sel, idx - 1))
        } else {
            dom.ancestors(node).any(|a| go(dom, a, sel, idx - 1))
        }
    }
    go(dom, node, sel, sel.compounds.len() - 1)
}

/// Inline style declarations of a node.
pub fn inline_style(dom: &Dom, node: NodeId) -> Vec<Decl> {
    dom.attr(node, "style").map(parse_declarations).unwrap_or_default()
}

/// inkex `Style._get_cascade`: the winning declaration for `prop` on this
/// element alone (style sheets < presentation attribute < inline style, with
/// `!important` on top), without inheritance.
pub fn cascade(dom: &Dom, sheets: &StyleSheets, node: NodeId, prop: &str) -> Option<String> {
    // (important, specificity) where the inline style is "infinitely" specific
    let mut best: Option<((bool, (u32, u32, u32)), String)> = None;
    let mut consider = |key: (bool, (u32, u32, u32)), value: &str| {
        // stable sort, last maximum wins => later candidates win ties
        if best.as_ref().map(|(k, _)| key >= *k).unwrap_or(true) {
            best = Some((key, value.to_string()));
        }
    };
    for rule in &sheets.rules {
        if let Some(decl) = rule.decls.iter().find(|d| d.name == prop) {
            for sel in &rule.selectors {
                if selector_matches(dom, node, sel) {
                    consider((decl.important, sel.specificity), &decl.value);
                }
            }
        }
    }
    if let Some(v) = dom.attr(node, prop) {
        consider((false, (0, 0, 0)), v.trim());
    }
    if let Some(style) = dom.attr(node, "style") {
        // cheap pre-check: most style attributes do not mention the property
        if style.contains(prop) {
            if let Some(decl) = parse_declarations(style).into_iter().find(|d| d.name == prop) {
                consider((decl.important, (u32::MAX, 0, 0)), &decl.value);
            }
        }
    }
    best.map(|(_, v)| v)
}

/// Whether a property is inherited (inkex `all_properties[..].inherited`),
/// for the properties the loader looks at.
pub fn is_inherited(prop: &str) -> bool {
    matches!(
        prop,
        "fill"
            | "stroke"
            | "fill-opacity"
            | "fill-rule"
            | "stroke-width"
            | "stroke-dasharray"
            | "stroke-dashoffset"
            | "stroke-linecap"
            | "stroke-linejoin"
            | "stroke-miterlimit"
            | "stroke-opacity"
            | "color"
            | "visibility"
            | "marker-start"
            | "marker-mid"
            | "marker-end"
            | "clip-rule"
    )
}

/// The value of `prop` in inkex's `specified_style()` (cascade plus
/// inheritance), i.e. what Ink/Stitch's `get_style` looks up before applying
/// its default. `None` when the property is not set anywhere relevant.
pub fn specified(dom: &Dom, sheets: &StyleSheets, node: NodeId, prop: &str) -> Option<String> {
    let own = cascade(dom, sheets, node, prop);
    match own {
        Some(v) if v != "inherit" => Some(v),
        Some(v) => {
            // explicit `inherit`: take the parent's specified value if it has one
            match dom.parent(node).and_then(|p| specified(dom, sheets, p, prop)) {
                Some(pv) => Some(pv),
                None => Some(v),
            }
        }
        None => {
            if is_inherited(prop) {
                dom.parent(node).and_then(|p| specified(dom, sheets, p, prop))
            } else {
                None
            }
        }
    }
}

/// Ink/Stitch `EmbroideryElement.get_style(name, default)`: `none`/`None`
/// become `None`.
pub fn get_style(dom: &Dom, sheets: &StyleSheets, node: NodeId, prop: &str, default: Option<&str>) -> Option<String> {
    let v = specified(dom, sheets, node, prop).or_else(|| default.map(str::to_string));
    v.filter(|v| v != "none" && v != "None")
}

/// inkex `Style._get_style` up to (but excluding) the value conversion:
/// returns the raw winning value and the element it was found on. `None`
/// means "use the property's default".
pub fn computed_raw(dom: &Dom, sheets: &StyleSheets, node: NodeId, prop: &str) -> (Option<String>, Option<NodeId>) {
    let inherited = is_inherited(prop);
    let mut current = Some(node);
    let mut result = None;
    while let Some(cur) = current {
        result = cascade(dom, sheets, cur, prop);
        let is_inherit = result.as_deref() == Some("inherit");
        if result.is_some() && !is_inherit {
            break;
        }
        current = dom.parent(cur);
        if current.is_none() || (!inherited && !is_inherit) {
            break;
        }
    }
    if result.as_deref() == Some("inherit") {
        result = None;
    }
    (result, current)
}

/// Error of inkex `Color(...)` (`ColorError`).
#[derive(Debug, PartialEq)]
pub struct ColorError;

/// What inkex `Color(str)` gives, reduced to what Ink/Stitch makes of it
/// (`ThreadColor`: `tuple(Color(color).to('rgb'))`).
///
/// `paint_mode` selects how `rgb()`/`hsl()` arguments are read. For `fill`,
/// `stroke` and `color` inkex re-serialises the tinycss2 tokens first, so
/// every number arrives as a float and percent signs are lost: a channel
/// `<= 1.0` is a fraction of 255 (`rgb(1, 1, 1)` is white) and
/// `rgb(100%, 0%, 0%)` is `(100, 0, 0)`. For other colours (`stop-color`)
/// the original text is parsed: integers are taken as is, floats `<= 1.0`
/// and percentages are fractions of 255. The named colour `none` is an
/// empty colour, i.e. black.
pub fn parse_color(text: &str, paint_mode: bool) -> Result<Color, ColorError> {
    let color = text.trim();
    let lower = color.to_ascii_lowercase();
    if lower == "none" {
        return Ok(Color::BLACK);
    }
    if let Some((_, rgb)) = SVG_COLORS.iter().find(|(name, _)| *name == lower) {
        return Ok(Color::new(rgb[0], rgb[1], rgb[2]));
    }
    if color.starts_with("url(") {
        return Err(ColorError);
    }
    if color.starts_with('#') {
        // drop icc directives
        let col = color.split(' ').next().unwrap_or(color);
        let hex = &col[1..];
        if !hex.is_ascii() {
            return Err(ColorError);
        }
        let hex: String = if hex.len() == 3 { hex.chars().flat_map(|c| [c, c]).collect() } else { hex.to_string() };
        if hex.len() < 5 {
            return Err(ColorError);
        }
        // inkex reads everything after the 4th digit as blue
        let v = |s: &str| i64::from_str_radix(s, 16).map_err(|_| ColorError);
        return Ok(from_channels(v(&hex[0..2])?, v(&hex[2..4])?, v(&hex[4..])?));
    }
    if color.contains('(') && color.contains(')') {
        let stripped = lower.trim().trim_matches(')');
        let mut it = stripped.split('(');
        let (Some(space), Some(values), None) = (it.next(), it.next(), it.next()) else {
            return Err(ColorError);
        };
        let space = space.trim();
        let expected = match space {
            "rgb" | "hsl" => 3,
            "rgba" | "hsla" => 4,
            _ => return Err(ColorError),
        };
        let mut channels: Vec<f64> = Vec::new();
        for (i, val) in values.split(',').enumerate() {
            if i >= expected {
                return Err(ColorError);
            }
            let val = val.trim();
            // (value, whether Python holds it as a float)
            let (mut v, is_float): (f64, bool) = if paint_mode {
                // the paint converter serialises every number token as a
                // float and drops the percent sign
                (val.trim_end_matches('%').trim().parse().map_err(|_| ColorError)?, true)
            } else if let Some(p) = val.strip_suffix('%') {
                (p.trim_matches('%').parse::<f64>().map_err(|_| ColorError)? / 100.0, true)
            } else if val.contains('.') {
                (val.parse().map_err(|_| ColorError)?, true)
            } else {
                (val.parse::<i64>().map_err(|_| ColorError)? as f64, false)
            };
            if i == 3 {
                v = v.min(1.0);
            } else {
                if is_float && v <= 1.0 {
                    v *= 255.0;
                }
                v = v.trunc().max(0.0);
            }
            channels.push(v);
        }
        if channels.len() < 3 {
            return Err(ColorError);
        }
        if space.starts_with("hsl") {
            let to_u8 = |v: f64| v.clamp(0.0, 255.0) as u8;
            let (h, s, l) = (channels[0] / 255.0, channels[1] / 255.0, channels[2] / 255.0);
            let rgb = hsl_to_rgb(h, s, l);
            // Color(list of floats): values <= 1.0 are scaled to 0..255
            let f = |v: f64| to_u8(if v <= 1.0 { (v * 255.0).trunc().max(0.0) } else { v.trunc() });
            return Ok(Color::new(f(rgb[0]), f(rgb[1]), f(rgb[2])));
        }
        return Ok(from_channels(channels[0] as i64, channels[1] as i64, channels[2] as i64));
    }
    // a bare integer is an RGBA long
    if let Ok(n) = color.parse::<i64>() {
        return Ok(Color::new(((n >> 24) & 255) as u8, ((n >> 16) & 255) as u8, ((n >> 8) & 255) as u8));
    }
    Err(ColorError)
}

/// Channels are not clamped by inkex. Ink/Stitch prints the colour as
/// `#rrggbb` with `%02x` per channel, and of an over-long result the last six
/// hex digits end up as the thread colour (`rgb(300, 0, 20)` is `#2c0014`,
/// `#12345678` is `#345678`).
fn from_channels(r: i64, g: i64, b: i64) -> Color {
    let s = format!("{:02x}{:02x}{:02x}", r.max(0), g.max(0), b.max(0));
    let tail = &s[s.len() - 6..];
    let v = |i: usize| u8::from_str_radix(&tail[i..i + 2], 16).unwrap_or(0);
    Color::new(v(0), v(2), v(4))
}

fn hsl_to_rgb(hue: f64, sat: f64, light: f64) -> [f64; 3] {
    if sat == 0.0 {
        return [light, light, light];
    }
    let val2 = if light < 0.5 { light * (1.0 + sat) } else { light + sat - light * sat };
    let val1 = 2.0 * light - val2;
    let hue_to_rgb = |mut hue: f64| {
        if hue < 0.0 {
            hue += 6.0;
        }
        if hue > 6.0 {
            hue -= 6.0;
        }
        if hue < 1.0 {
            val1 + (val2 - val1) * hue
        } else if hue < 3.0 {
            val2
        } else if hue < 4.0 {
            val1 + (val2 - val1) * (4.0 - hue)
        } else {
            val1
        }
    };
    [hue_to_rgb(hue * 6.0 + 2.0), hue_to_rgb(hue * 6.0), hue_to_rgb(hue * 6.0 - 2.0)]
}

/// A parsed paint value (inkex `_PaintValueConverter.convert`).
#[derive(Clone, Debug, PartialEq)]
pub enum PaintValue {
    None,
    Color(Color),
    /// `currentColor`
    CurrentColor,
    /// `context-fill` / `context-stroke` (Ink/Stitch renders them black)
    Context,
    /// `url(#id)` with an optional fallback identifier.
    Url { id: String, fallback: Option<String> },
}

pub fn parse_paint(value: &str) -> Result<PaintValue, ColorError> {
    let v = value.trim();
    if v.is_empty() {
        return Err(ColorError);
    }
    if let Some(rest) = v.strip_prefix("url(") {
        let Some(close) = rest.find(')') else { return Err(ColorError) };
        let target = rest[..close].trim().trim_matches(|c| c == '"' || c == '\'').trim();
        let id = target.strip_prefix('#').unwrap_or(target.get(1..).unwrap_or("")).to_string();
        let fallback = rest[close + 1..].split_whitespace().find(|t| t.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_')).map(str::to_string);
        return Ok(PaintValue::Url { id, fallback });
    }
    if v.starts_with('#') {
        // hash token: only the first token counts
        let tok = v.split_whitespace().next().unwrap_or(v);
        return parse_color(tok, true).map(PaintValue::Color);
    }
    let lower = v.to_ascii_lowercase();
    if ["rgb(", "rgba(", "hsl(", "hsla("].iter().any(|p| lower.starts_with(p)) {
        let Some(close) = v.find(')') else { return Err(ColorError) };
        return parse_color(&v[..=close], true).map(PaintValue::Color);
    }
    let ident = v.split_whitespace().next().unwrap_or(v);
    if !ident.chars().next().is_some_and(|c| c.is_alphabetic() || c == '-' || c == '_') {
        return Err(ColorError);
    }
    match ident {
        "none" => Ok(PaintValue::None),
        "currentColor" => Ok(PaintValue::CurrentColor),
        "context-fill" | "context-stroke" => Ok(PaintValue::Context),
        _ => parse_color(ident, true).map(PaintValue::Color),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declarations() {
        let d = parse_declarations("fill:#ff0000; stroke : none ;stroke-width:2px;fill:blue;marker-start:url(#a;b)");
        assert_eq!(d.len(), 4);
        assert_eq!(d[0], Decl { name: "fill".into(), value: "blue".into(), important: false });
        assert_eq!(d[1].value, "none");
        assert_eq!(d[3].value, "url(#a;b)");
        let d = parse_declarations("fill:red !important;fill:blue");
        assert_eq!(d[0].value, "red");
        assert!(d[0].important);
    }

    #[test]
    fn colors() {
        assert_eq!(parse_color("#f00", true), Ok(Color::new(255, 0, 0)));
        assert_eq!(parse_color("#12aBcd", true), Ok(Color::new(0x12, 0xab, 0xcd)));
        assert_eq!(parse_color("Red", true), Ok(Color::new(255, 0, 0)));
        assert_eq!(parse_color("rgb(255, 128, 0)", true), Ok(Color::new(255, 128, 0)));
        // inkex quirks
        assert_eq!(parse_color("rgb(1, 1, 1)", true), Ok(Color::new(255, 255, 255)));
        assert_eq!(parse_color("rgb(1, 1, 1)", false), Ok(Color::new(1, 1, 1)));
        assert_eq!(parse_color("rgb(100%, 0%, 0%)", true), Ok(Color::new(100, 0, 0)));
        assert_eq!(parse_color("rgb(100%, 50%, 0%)", false), Ok(Color::new(255, 127, 0)));
        assert_eq!(parse_color("rgb(255 0 0)", true), Err(ColorError));
        assert_eq!(parse_color("notacolor", true), Err(ColorError));
        assert_eq!(parse_color("#12", true), Err(ColorError));
        // unclamped channels / over-long hex (as observed from Ink/Stitch's output)
        assert_eq!(parse_color("rgb(300,-5,20)", true), Ok(Color::new(0x2c, 0x00, 0x14)));
        assert_eq!(parse_color("#12345678", true), Ok(Color::new(0x34, 0x56, 0x78)));
        assert_eq!(parse_color("hsl(120,100%,50%)", true), Ok(Color::new(0x1e, 0x45, 0x3e)));
        assert_eq!(parse_color("none", false), Ok(Color::BLACK));
        assert_eq!(parse_paint("none"), Ok(PaintValue::None));
        assert_eq!(parse_paint("#abc"), Ok(PaintValue::Color(Color::new(0xaa, 0xbb, 0xcc))));
        assert_eq!(parse_paint("url(#g1) none"), Ok(PaintValue::Url { id: "g1".into(), fallback: Some("none".into()) }));
        assert_eq!(parse_paint("url(\"#g1\")"), Ok(PaintValue::Url { id: "g1".into(), fallback: None }));
        // `None` is not the keyword `none`; inkex makes it the (empty, black) named colour
        assert_eq!(parse_paint("None"), Ok(PaintValue::Color(Color::BLACK)));
        assert_eq!(parse_paint("currentColor"), Ok(PaintValue::CurrentColor));
    }

    #[test]
    fn selectors() {
        let s = parse_selector("g.layer > path#p1.a.b").unwrap();
        assert_eq!(s.specificity, (1, 3, 2));
        assert_eq!(s.child, vec![true]);
        assert!(parse_selector("a:hover").is_none());
        assert!(parse_selector("[x=y]").is_none());
        let mut sheets = StyleSheets::default();
        sheets.add_sheet("/* c */ @media print { .x { fill: red } } .a, path { fill: blue; } #q{stroke:green}");
        assert_eq!(sheets.rules.len(), 2);
    }
}
