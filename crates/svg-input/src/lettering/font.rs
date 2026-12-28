//! Ink/Stitch lettering fonts: finding them, their `font.json`, and their
//! glyphs (port of `lib/lettering/font.py`, `font_variant.py`, `glyph.py`,
//! `utils.py` and `paths.py`, v3.3.0, GPL-3.0-or-later, © Ink/Stitch authors).

use super::xz;
use crate::font_svg::load_font_svg;
use inkstitch_core::design::SourceObject;
use inkstitch_core::geom::Affine;
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

/// Where Ink/Stitch looks for fonts (`get_font_paths`): the fonts bundled with
/// the installed Ink/Stitch, `~/.inkstitch/fonts`, the user folder's `fonts`,
/// and the custom font folder set in Ink/Stitch. `INKSTITCH_FONTS` adds folders.
pub fn font_dirs() -> Vec<PathBuf> {
    let var = |name: &str| std::env::var_os(name).map(PathBuf::from);
    let home = var(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap_or_default();
    let mut dirs = Vec::new();
    if let Some(extra) = std::env::var_os("INKSTITCH_FONTS") {
        dirs.extend(std::env::split_paths(&extra));
    }
    // Inkscape's extension folders, and the folder `platformdirs.user_config_dir("inkstitch")` names.
    let (extensions, user_dir) = if cfg!(target_os = "macos") {
        let support = home.join("Library/Application Support");
        (vec![support.join("org.inkscape.Inkscape/config/inkscape/extensions")], support.join("inkstitch"))
    } else if cfg!(windows) {
        let mut roots = vec![var("APPDATA").unwrap_or_else(|| home.join("AppData/Roaming")).join("inkscape/extensions")];
        roots.extend(var("ProgramFiles").map(|p| p.join("Inkscape/share/inkscape/extensions")));
        (roots, var("LOCALAPPDATA").unwrap_or_else(|| home.join("AppData/Local")).join("inkstitch/inkstitch"))
    } else {
        let config = var("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config"));
        (vec![config.join("inkscape/extensions"), PathBuf::from("/usr/share/inkscape/extensions")], config.join("inkstitch"))
    };
    for root in extensions {
        let root = root.join("inkstitch");
        // the macOS app, the Windows and Linux builds, a source checkout
        for inner in ["inkstitch.app/Contents/Resources/fonts/src", "inkstitch/fonts/src", "fonts/src"] {
            dirs.push(root.join(inner));
        }
    }
    dirs.push(home.join(".inkstitch/fonts"));
    dirs.push(user_dir.join("fonts"));
    // `get_custom_font_dir`
    if let Ok(text) = std::fs::read_to_string(user_dir.join("custom_dirs.json")) {
        if let Some(dir) = serde_json::from_str::<Value>(&text).ok().and_then(|v| v.get("custom_font_dir").and_then(Value::as_str).map(str::to_string)) {
            if !dir.is_empty() {
                dirs.push(PathBuf::from(dir));
            }
        }
    }
    dirs
}

/// A font's `font.json`, with Ink/Stitch's defaults.
#[derive(Clone, Debug)]
pub struct Font {
    /// The folder's name (Ink/Stitch's font id).
    pub id: String,
    pub path: PathBuf,
    pub name: String,
    pub description: String,
    pub keywords: Vec<String>,
    pub license: String,
    pub text_direction: String,
    pub letter_case: String,
    pub default_glyph: String,
    pub leading: f64,
    pub kerning_pairs: HashMap<String, f64>,
    pub auto_satin: bool,
    pub min_scale: f64,
    pub max_scale: f64,
    /// Letter height at 100%, in mm.
    pub size: f64,
    pub horiz_adv_x: HashMap<String, f64>,
    pub horiz_adv_x_default: Option<f64>,
    pub word_spacing: f64,
    pub reversible: bool,
    pub sortable: bool,
    /// Scale the cross stitch grid along with the letters.
    pub scale_cross_stitch_pattern: bool,
    default_variant: String,
}

fn read_maybe_xz(dir: &Path, name: &str) -> Option<Vec<u8>> {
    // the plain file first: local, human-readable changes override the distributed one
    if let Ok(bytes) = std::fs::read(dir.join(name)) {
        return Some(bytes);
    }
    xz::decompress(&std::fs::read(dir.join(format!("{name}.xz"))).ok()?)
}

fn utf8(bytes: Vec<u8>) -> Option<String> {
    let text = String::from_utf8(bytes).ok()?;
    Some(text.strip_prefix('\u{feff}').map(str::to_string).unwrap_or(text))
}

fn num(v: Option<&Value>) -> Option<f64> {
    match v? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

fn num_map(v: Option<&Value>) -> HashMap<String, f64> {
    v.and_then(Value::as_object).map(|m| m.iter().filter_map(|(k, v)| Some((k.clone(), num(Some(v))?))).collect()).unwrap_or_default()
}

impl Font {
    /// Read a font folder's `font.json`; `None` when there is none or it is unreadable.
    pub fn load(path: &Path) -> Option<Font> {
        let meta: Value = serde_json::from_str(&utf8(read_maybe_xz(path, "font.json")?)?).ok()?;
        let s = |k: &str, d: &str| meta.get(k).and_then(Value::as_str).unwrap_or(d).to_string();
        let b = |k: &str, d: bool| meta.get(k).and_then(Value::as_bool).unwrap_or(d);
        let f = |k: &str, d: f64| num(meta.get(k)).unwrap_or(d);
        Some(Font {
            id: path.file_name()?.to_string_lossy().into_owned(),
            path: path.to_path_buf(),
            name: s("name", ""),
            description: s("description", ""),
            keywords: meta.get("keywords").and_then(Value::as_array).map(|a| a.iter().filter_map(|k| k.as_str().map(str::to_string)).collect()).unwrap_or_default(),
            license: s("font_license", "SIL Open Font License v1.1"),
            text_direction: s("text_direction", "ltr"),
            letter_case: s("letter_case", ""),
            default_glyph: s("default_glyph", "\u{fffd}"),
            leading: f("leading", 100.0),
            kerning_pairs: num_map(meta.get("kerning_pairs")),
            auto_satin: b("auto_satin", true),
            min_scale: f("min_scale", 1.0),
            max_scale: f("max_scale", 1.0),
            size: f("size", 0.0),
            horiz_adv_x: num_map(meta.get("horiz_adv_x")),
            horiz_adv_x_default: num(meta.get("horiz_adv_x_default")),
            word_spacing: f("horiz_adv_x_space", 20.0),
            reversible: b("reversible", true),
            sortable: b("sortable", false),
            scale_cross_stitch_pattern: b("scale_cross_stitch_pattern", false),
            default_variant: s("default_variant", "ltr"),
        })
    }

    /// Whether the letters are sewn in cross stitch.
    pub fn is_cross_stitch(&self) -> bool {
        self.keywords.iter().any(|k| k == "crossstitch")
    }

    pub fn preview_image(&self) -> Option<PathBuf> {
        let p = self.path.join("preview.png");
        p.is_file().then_some(p)
    }

    /// `has_variants`, in Ink/Stitch's order.
    pub fn variants(&self) -> Vec<&'static str> {
        VARIANT_TYPES.iter().zip(LEGACY_VARIANT_TYPES).filter(|(v, l)| self.has_variant(v) || self.has_variant(l)).map(|(v, _)| *v).collect()
    }

    fn has_variant(&self, variant: &str) -> bool {
        let p = &self.path;
        if p.join(format!("{variant}.svg")).is_file() || p.join(format!("{variant}.svg.xz")).is_file() {
            return true;
        }
        let dir = p.join(variant);
        dir.is_dir()
            && std::fs::read_dir(&dir).map(|rd| rd.flatten().any(|e| e.file_name().to_string_lossy().ends_with(".svg") || e.file_name().to_string_lossy().ends_with(".svg.xz"))).unwrap_or(false)
    }

    /// `default_variant`: the one `font.json` names, or else the first there is.
    pub fn default_variant(&self) -> Option<&'static str> {
        let wanted = match LEGACY_VARIANT_TYPES.iter().position(|l| *l == self.default_variant) {
            Some(i) => VARIANT_TYPES[i],
            None => VARIANT_TYPES.iter().copied().find(|v| *v == self.default_variant).unwrap_or("ltr"),
        };
        let have = self.variants();
        if have.contains(&wanted) {
            Some(wanted)
        } else {
            have.first().copied()
        }
    }
}

pub const VARIANT_TYPES: [&str; 4] = ["ltr", "rtl", "ttb", "btt"];
pub const LEGACY_VARIANT_TYPES: [&str; 4] = ["\u{2192}", "\u{2190}", "\u{2193}", "\u{2191}"];

/// `FontVariant.reversed_variant`.
pub fn reversed_variant(variant: &str) -> Option<&'static str> {
    match variant {
        "ltr" | "\u{2192}" => Some("rtl"),
        "rtl" | "\u{2190}" => Some("ltr"),
        "ttb" | "\u{2193}" => Some("btt"),
        "btt" | "\u{2191}" => Some("ttb"),
        _ => None,
    }
}

/// One character (or ligature) of a font variant, moved so that its left
/// edge is at x = 0 and its baseline at y = 0.
#[derive(Debug)]
pub struct Glyph {
    pub name: String,
    pub objects: Vec<SourceObject>,
    pub min_x: f64,
    pub width: f64,
}

/// A font variant's glyphs (`FontVariant`).
#[derive(Debug, Default)]
pub struct Variant {
    /// Names in the order the font defines them (dict order in Ink/Stitch).
    order: Vec<String>,
    glyphs: HashMap<String, Arc<Glyph>>,
    pub warnings: Vec<String>,
}

/// Move an object by an affine transform: its outline, clip, commands and
/// helper lines, and its stroke width by the transform's scale.
pub fn transform_object(o: &mut SourceObject, t: &Affine) {
    let paths = |p: &mut Vec<inkstitch_core::geom::SubPath>| {
        for sp in p.iter_mut() {
            *sp = sp.transformed(t);
        }
    };
    paths(&mut o.path);
    if let Some(c) = o.clip.as_mut() {
        paths(c);
    }
    if let Some(k) = o.knockout_original.as_mut() {
        paths(k);
    }
    for m in &mut o.markers {
        paths(&mut m.path);
    }
    for c in &mut o.commands {
        c.target_point = t.apply(c.target_point);
    }
    for paint in [o.fill.as_mut(), o.stroke.as_mut()].into_iter().flatten() {
        if let inkstitch_core::design::Paint::LinearGradient { start, end, angle_line, .. } = paint {
            *start = t.apply(*start);
            *end = t.apply(*end);
            if let Some(l) = angle_line.as_mut() {
                *l = [t.apply(l[0]), t.apply(l[1])];
            }
        }
    }
    o.stroke_width *= t.mean_scale();
    o.transform = t.then_inner(&o.transform);
}

impl Variant {
    /// `FontVariant._load_glyphs`.
    fn load(font: &Font, variant: &str) -> Option<Variant> {
        let mut files = variant_files(&font.path, variant);
        if files.is_empty() {
            let i = VARIANT_TYPES.iter().position(|v| *v == variant)?;
            files = variant_files(&font.path, LEGACY_VARIANT_TYPES[i]);
        }
        if files.is_empty() {
            return None;
        }
        let mut out = Variant::default();
        for file in files {
            let bytes = if file.extension().is_some_and(|e| e == "xz") {
                std::fs::read(&file).ok().and_then(|b| xz::decompress(&b))
            } else {
                std::fs::read(&file).ok()
            };
            let Some(text) = bytes.and_then(utf8) else {
                out.warnings.push(format!("Could not read {}.", file.display()));
                continue;
            };
            let svg = match load_font_svg(&text) {
                Ok(svg) => svg,
                Err(e) => {
                    out.warnings.push(format!("Could not read {}: {e}", file.display()));
                    continue;
                }
            };
            for layer in svg.glyphs {
                let glyph = Arc::new(Glyph { name: layer.name.clone(), objects: layer.objects, min_x: layer.min_x, width: layer.width });
                if out.glyphs.insert(layer.name.clone(), glyph).is_none() {
                    out.order.push(layer.name);
                }
            }
        }
        Some(out)
    }

    pub fn get(&self, name: &str) -> Option<&Arc<Glyph>> {
        self.glyphs.get(name)
    }

    pub fn contains(&self, name: &str) -> bool {
        self.glyphs.contains_key(name)
    }

    /// `glyphs_start_with`: longest names first.
    fn glyphs_start_with(&self, character: char) -> Vec<&str> {
        let mut names: Vec<&str> = self.order.iter().map(String::as_str).filter(|n| n.starts_with(character)).collect();
        let key = |n: &str| (n.split('.').next().unwrap_or("").chars().count(), n.chars().count());
        // Python's sorted(reverse=True) is stable: equal keys keep their order
        names.sort_by(|a, b| key(b).cmp(&key(a)));
        names
    }

    fn is_binding(character: char) -> bool {
        !['ا', 'أ', 'ﺇ', 'آ', 'ٱ', 'د', 'ذ', 'ر', 'ز', 'و', 'ؤ'].contains(&character)
    }

    fn category(c: char) -> char {
        unicode_general_category::get_general_category(c).abbreviation().chars().next().unwrap_or('C')
    }

    fn is_mark(c: char) -> bool {
        Self::category(c) == 'M'
    }

    fn is_letter(c: char) -> bool {
        Self::category(c) == 'L'
    }

    /// `get_next_glyph_shape`: the Arabic form of `word[starting..=ending]`.
    fn next_glyph_shape(word: &[char], starting: usize, ending: usize, previous_is_binding: bool) -> &'static str {
        let mut last = word.len() as isize - 1;
        let mut first = 0usize;
        while last >= 0 && !Self::is_letter(word[last as usize]) {
            last -= 1;
        }
        while first < word.len() && !Self::is_letter(word[first]) {
            first += 1;
        }
        if starting == first {
            if !Self::is_binding(word[ending]) || word.len() == 1 {
                "isol"
            } else {
                "init"
            }
        } else if ending as isize == last || !Self::is_binding(word[ending]) {
            if previous_is_binding {
                "fina"
            } else {
                "isol"
            }
        } else if previous_is_binding {
            "medi"
        } else {
            "init"
        }
    }

    /// `get_next_glyph`: the glyph that starts at `word[i]`, how many
    /// characters it covers, and whether it binds to the next.
    pub fn next_glyph(&self, word: &[char], i: usize, previous_is_binding: bool, default_glyph: &str) -> (Option<Arc<Glyph>>, usize, bool) {
        let rest: String = word[i..].iter().collect();
        for name in self.glyphs_start_with(word[i]) {
            let parts: Vec<&str> = name.split('.').collect();
            if parts.len() == 2 && ["isol", "init", "medi", "fina"].contains(&parts[1]) {
                let base: Vec<char> = parts[0].chars().collect();
                let Some(&last) = base.last() else { continue };
                let is_binding = Self::is_binding(last);
                if word.len() < i + base.len() {
                    continue;
                }
                let shape = Self::next_glyph_shape(word, i, i + base.len() - 1, previous_is_binding);
                if parts[1] == shape && rest.starts_with(parts[0]) {
                    return (self.glyphs.get(name).cloned(), base.len(), is_binding);
                }
            } else if rest.starts_with(name) {
                let n = name.chars().count();
                if Self::is_mark(word[i]) {
                    return (self.glyphs.get(name).cloned(), n, previous_is_binding);
                }
                return (self.glyphs.get(name).cloned(), n, true);
            }
        }
        (self.glyphs.get(default_glyph).cloned(), 1, true)
    }
}

fn variant_files(dir: &Path, variant: &str) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let direct = dir.join(format!("{variant}.svg"));
    let compressed = dir.join(format!("{variant}.svg.xz"));
    if direct.is_file() {
        files.push(direct);
    }
    if compressed.is_file() {
        files.push(compressed);
    } else if dir.join(variant).is_dir() {
        if let Ok(rd) = std::fs::read_dir(dir.join(variant)) {
            let mut found: Vec<PathBuf> = rd
                .flatten()
                .map(|e| e.path())
                .filter(|p| {
                    let n = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    n.ends_with(".svg") || n.ends_with(".svg.xz")
                })
                .collect();
            // os.listdir has no set order; take them by name
            found.sort();
            files.extend(found);
        }
    }
    files
}

// ---------------------------------------------------------------- finding and caching

/// Every font in the font folders (`get_font_list`), by name; the first
/// folder that has a font id wins.
pub fn font_list() -> Arc<Vec<Arc<Font>>> {
    static LIST: OnceLock<Mutex<Option<Arc<Vec<Arc<Font>>>>>> = OnceLock::new();
    let cell = LIST.get_or_init(|| Mutex::new(None));
    let mut guard = cell.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(list) = guard.as_ref() {
        return list.clone();
    }
    let mut fonts: Vec<Arc<Font>> = Vec::new();
    for dir in font_dirs() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.is_dir() && !p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.'))).collect();
        entries.sort();
        for path in entries {
            let Some(font) = Font::load(&path) else { continue };
            if font.name.is_empty() || fonts.iter().any(|f| f.id == font.id) {
                continue;
            }
            fonts.push(Arc::new(font));
        }
    }
    fonts.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    let list = Arc::new(fonts);
    *guard = Some(list.clone());
    list
}

/// A font by its id (folder name) or its name.
pub fn find_font(key: &str) -> Option<Arc<Font>> {
    let list = font_list();
    let found = list.iter().find(|f| f.id == key).or_else(|| list.iter().find(|f| f.name == key)).cloned();
    found
}

/// A font variant's glyphs, loaded once.
pub fn variant(font: &Font, variant: &str) -> Option<Arc<Variant>> {
    static CACHE: OnceLock<Mutex<HashMap<(PathBuf, String), Option<Arc<Variant>>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let key = (font.path.clone(), variant.to_string());
    if let Some(v) = cache.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
        return v.clone();
    }
    let loaded = Variant::load(font, variant).map(Arc::new);
    cache.lock().unwrap_or_else(|e| e.into_inner()).insert(key, loaded.clone());
    loaded
}
