//! The parameter inspector: an editor for the embroidery parameters of the
//! selected objects, generated from the engine's parameter schema.

mod tartan;

use inkstitch_core::design::SourceObject;
use inkstitch_core::elements::ElementKind;
use inkstitch_core::schema::{schema, ParamDef, ParamKind};
use std::collections::{BTreeMap, HashMap};

/// One edit: set (`Some`) or clear (`None`) a parameter on the selection.
pub type Edit = (String, Option<String>);

#[derive(Default)]
pub struct InspectorState {
    /// Text being typed, per parameter, so partial input ("0.") survives a
    /// frame. Cleared when the selection changes.
    buffers: HashMap<String, String>,
    selection_key: String,
    pub filter: String,
    /// The thread palette last picked from (index into `palettes::all()`).
    palette: usize,
    /// Lettering: the font search, and the fonts' preview pictures.
    font_filter: String,
    previews: HashMap<String, Option<egui::TextureHandle>>,
}

fn truthy(v: &str) -> bool {
    matches!(v.trim().to_ascii_lowercase().as_str(), "yes" | "y" | "true" | "t" | "1")
}

/// The value shared by all selected objects: `Some(Some(v))` set to `v`
/// everywhere, `Some(None)` unset everywhere, `None` mixed.
fn shared<'a>(objects: &[&'a SourceObject], name: &str) -> Option<Option<&'a str>> {
    let mut it = objects.iter().map(|o| o.params.get(name).map(String::as_str).filter(|s| !s.trim().is_empty()));
    let first = it.next()?;
    it.all(|v| v == first).then_some(first)
}

fn effective<'a>(objects: &[&'a SourceObject], def: &'a ParamDef) -> Option<&'a str> {
    match shared(objects, &def.name) {
        Some(Some(v)) => Some(v),
        Some(None) => def.default.as_deref(),
        None => None,
    }
}

/// Current value of a parameter by name, for evaluating visibility rules.
fn current<'a>(objects: &[&'a SourceObject], defs: &'a BTreeMap<&'a str, &'a ParamDef>, name: &str) -> Option<String> {
    let def = defs.get(name)?;
    let v = effective(objects, def)?;
    Some(match def.kind {
        // dropdowns store an index; combos store an id that may be given as an index for the default
        ParamKind::Combo => def
            .options
            .iter()
            .find(|o| o.id.as_str() == Some(v))
            .or_else(|| v.parse::<usize>().ok().and_then(|i| def.options.get(i)))
            .and_then(|o| o.id.as_str().map(str::to_string))
            .unwrap_or_else(|| v.to_string()),
        _ => v.to_string(),
    })
}

fn visible(def: &ParamDef, objects: &[&SourceObject], defs: &BTreeMap<&str, &ParamDef>) -> bool {
    if def.select_items.is_empty() {
        return true;
    }
    // a setting that is hidden itself (a choice of another fill method) shows nothing
    let shown = |param: &str| *param == def.name || defs.get(param).map_or(true, |d| visible(d, objects, defs));
    def.select_items.iter().any(|(param, value)| current(objects, defs, param).as_deref() == Some(value.as_str()) && shown(param))
}

/// Which kinds of element the object currently produces.
pub fn kinds_of(o: &SourceObject, satin_threshold_px: f64) -> Vec<ElementKind> {
    inkstitch_core::elements::kinds_for_object(o, satin_threshold_px)
}

pub fn kind_label(k: ElementKind) -> &'static str {
    match k {
        ElementKind::Fill => "Fill",
        ElementKind::Stroke => "Stroke",
        ElementKind::Satin => "Satin column",
        ElementKind::ShapeSatin => "Satin (filled shape)",
    }
}

fn param_row(ui: &mut egui::Ui, state: &mut InspectorState, def: &ParamDef, objects: &[&SourceObject], edits: &mut Vec<Edit>) {
    let value = shared(objects, &def.name);
    let mixed = value.is_none();
    let set = value.flatten();
    let label = match &def.unit {
        Some(u) if !u.is_empty() => format!("{} ({})", def.label, u),
        _ => def.label.clone(),
    };
    ui.horizontal(|ui| {
        let resp = match def.kind {
            ParamKind::Boolean | ParamKind::Toggle => {
                let mut on = set.map(truthy).unwrap_or_else(|| def.default.as_deref().map(truthy).unwrap_or(false));
                let r = ui.add(egui::Checkbox::new(&mut on, &label).indeterminate(mixed));
                if r.changed() {
                    edits.push((def.name.clone(), Some(if on { "True" } else { "False" }.to_string())));
                }
                r
            }
            ParamKind::Dropdown | ParamKind::Combo => {
                let r = ui.label(&label);
                let by_index = def.kind == ParamKind::Dropdown;
                let cur = set.or(def.default.as_deref());
                let selected = cur.and_then(|v| {
                    def.options
                        .iter()
                        .position(|o| !by_index && o.id.as_str() == Some(v))
                        .or_else(|| v.parse::<usize>().ok().filter(|i| *i < def.options.len()))
                });
                let text = if mixed { "(mixed)".to_string() } else { selected.map(|i| def.options[i].name.clone()).unwrap_or_default() };
                egui::ComboBox::from_id_salt(("param", &def.name)).selected_text(text).width(150.0).show_ui(ui, |ui| {
                    for (i, o) in def.options.iter().enumerate() {
                        if o.hidden && selected != Some(i) {
                            continue;
                        }
                        if ui.selectable_label(selected == Some(i), &o.name).clicked() {
                            let v = if by_index { i.to_string() } else { o.id.as_str().map(str::to_string).unwrap_or_else(|| i.to_string()) };
                            edits.push((def.name.clone(), Some(v)));
                        }
                    }
                });
                r
            }
            ParamKind::Color => {
                let r = ui.label(&label);
                let current = set.and_then(inkstitch_core::design::Color::from_hex);
                let mut rgb = current.map(|c| [c.r, c.g, c.b]).unwrap_or([128, 128, 128]);
                if ui.color_edit_button_srgb(&mut rgb).changed() {
                    let hex = format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2]);
                    state.buffers.insert(def.name.clone(), hex.clone());
                    edits.push((def.name.clone(), Some(hex)));
                }
                // a thread from one of the palettes
                let picked = thread_menu(ui, &mut state.palette, current.map(|c| [c.r, c.g, c.b]));
                if let Some(rgb) = picked {
                    let hex = format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2]);
                    state.buffers.insert(def.name.clone(), hex.clone());
                    edits.push((def.name.clone(), Some(hex)));
                }
                // hex too, so a colour can be pasted from Affinity's colour panel
                let buf = state.buffers.entry(def.name.clone()).or_insert_with(|| set.unwrap_or("").to_string());
                let hint = if mixed { "(mixed)" } else { "auto" };
                let edit = ui.add(egui::TextEdit::singleline(buf).hint_text(hint).desired_width(70.0));
                if edit.changed() {
                    let t = buf.trim();
                    if t.is_empty() {
                        edits.push((def.name.clone(), None));
                    } else if let Some(c) = inkstitch_core::design::Color::from_hex(t) {
                        edits.push((def.name.clone(), Some(format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b))));
                    }
                }
                if !edit.has_focus() && !edit.changed() {
                    let want = set.unwrap_or("");
                    if buf.trim() != want {
                        *buf = want.to_string();
                    }
                }
                if let Some((palette, swatch)) = current.and_then(|c| crate::palettes::find([c.r, c.g, c.b])) {
                    ui.label(egui::RichText::new(&swatch.name).weak()).on_hover_text(palette);
                }
                r
            }
            _ => {
                let r = ui.label(&label);
                let buf = state.buffers.entry(def.name.clone()).or_insert_with(|| set.unwrap_or("").to_string());
                // no fixed default: Ink/Stitch derives the value (e.g. underlay angle from the fill angle)
                let hint = if mixed { "(mixed)".to_string() } else { def.default.clone().filter(|d| !d.is_empty()).unwrap_or_else(|| "auto".to_string()) };
                let numeric = matches!(def.kind, ParamKind::Float | ParamKind::Int | ParamKind::RandomSeed);
                let edit = ui.add(egui::TextEdit::singleline(buf).hint_text(hint).desired_width(if numeric { 70.0 } else { 150.0 }));
                if edit.changed() {
                    let t = buf.trim();
                    let ok = t.is_empty()
                        || match def.kind {
                            // several float params accept space-separated lists
                            ParamKind::Float => t.split_whitespace().all(|p| p.parse::<f64>().is_ok()),
                            ParamKind::Int | ParamKind::RandomSeed => t.split_whitespace().all(|p| p.parse::<i64>().is_ok()),
                            _ => true,
                        };
                    if ok {
                        edits.push((def.name.clone(), (!t.is_empty()).then(|| t.to_string())));
                    }
                }
                if !edit.has_focus() && !edit.changed() {
                    // follow external changes (undo in Affinity, another selection)
                    let want = set.unwrap_or("");
                    if buf.trim() != want {
                        *buf = want.to_string();
                    }
                }
                if def.kind == ParamKind::RandomSeed && ui.small_button("Re-roll").on_hover_text("New random seed").clicked() {
                    let seed = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(1) % 100_000).to_string();
                    *buf = seed.clone();
                    edits.push((def.name.clone(), Some(seed)));
                }
                r
            }
        };
        if let Some(t) = &def.tooltip {
            resp.on_hover_text(t);
        }
        if set.is_some() || mixed {
            if ui.small_button("reset").on_hover_text("Reset to default").clicked() {
                state.buffers.remove(&def.name);
                edits.push((def.name.clone(), None));
            }
        }
    });
}

/// Draw the editor for one element kind. Returns the edits the user made.
pub fn kind_params(ui: &mut egui::Ui, state: &mut InspectorState, kind: ElementKind, objects: &[&SourceObject], edits: &mut Vec<Edit>) {
    let key: String = objects.iter().map(|o| o.id.as_str()).collect::<Vec<_>>().join(",");
    if key != state.selection_key {
        state.selection_key = key;
        state.buffers.clear();
    }
    let s = schema();
    let defs: Vec<&ParamDef> = s.for_kind(kind).iter().collect();
    let by_name: BTreeMap<&str, &ParamDef> = defs.iter().chain(s.common.iter().collect::<Vec<_>>().iter()).map(|d| (d.name.as_str(), *d)).collect();
    let filter = state.filter.to_lowercase();
    let matches = |d: &ParamDef| filter.is_empty() || d.label.to_lowercase().contains(&filter) || d.name.contains(&filter);

    // group, preserving schema order
    let mut groups: Vec<(String, Vec<&ParamDef>)> = Vec::new();
    // `satin_column` is the line-stitch / satin switch shown above the lists.
    for d in defs.iter().copied().filter(|d| d.kind != ParamKind::Other && d.name != "satin_column") {
        let g = d.group.clone().unwrap_or_else(|| kind_label(kind).to_string());
        match groups.iter_mut().find(|(name, _)| *name == g) {
            Some((_, v)) => v.push(d),
            None => groups.push((g, vec![d])),
        }
    }
    // the kind's own group (fill method and its settings) first, then underlays and the rest
    let main = kind_label(kind).to_string();
    if let Some(i) = groups.iter().position(|(name, _)| *name == main) {
        let g = groups.remove(i);
        groups.insert(0, g);
    }
    groups.push(("Lock stitches, trims and stops".to_string(), s.common.iter().collect()));

    for (gi, (group, params)) in groups.iter().enumerate() {
        let mut shown: Vec<&&ParamDef> = params.iter().filter(|d| visible(d, objects, &by_name) && matches(d)).collect();
        // Ink/Stitch's own order within a group (the method first, its settings next)
        shown.sort_by(|a, b| a.sort_index.total_cmp(&b.sort_index));
        if shown.is_empty() {
            continue;
        }
        // A group headed by a toggle shows the rest only when it is on.
        let toggle = params.iter().find(|d| d.kind == ParamKind::Toggle);
        let toggle_on = toggle.map(|t| {
            let on = effective(objects, t).map(truthy).unwrap_or(false);
            if t.inverse { !on } else { on }
        });
        egui::CollapsingHeader::new(group).id_salt((kind_label(kind), group)).default_open(gi == 0 || !filter.is_empty()).show(ui, |ui| {
            for d in shown {
                let is_toggle = d.kind == ParamKind::Toggle;
                if !is_toggle && toggle_on == Some(false) && filter.is_empty() {
                    continue;
                }
                param_row(ui, state, d, objects, edits);
                if d.name == "fill_method" && effective(objects, d) == Some("tartan_fill") {
                    tartan::panel(ui, state, objects, edits);
                }
            }
        });
    }
}

/// A "Thread…" button that opens the thread palettes as grids of swatches.
/// Returns the colour clicked, if any.
fn thread_menu(ui: &mut egui::Ui, palette: &mut usize, current: Option<[u8; 3]>) -> Option<[u8; 3]> {
    let palettes = crate::palettes::all();
    let mut picked = None;
    ui.menu_button("Thread…", |ui| {
        *palette = (*palette).min(palettes.len().saturating_sub(1));
        egui::ComboBox::from_id_salt("thread_palette").selected_text(palettes[*palette].name).width(260.0).show_ui(ui, |ui| {
            for (i, p) in palettes.iter().enumerate() {
                ui.selectable_value(palette, i, format!("{} ({})", p.name, p.swatches.len()));
            }
        });
        ui.add_space(4.0);
        egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
            egui::Grid::new("thread_swatches").spacing([3.0, 3.0]).show(ui, |ui| {
                for (k, s) in palettes[*palette].swatches.iter().enumerate() {
                    let fill = egui::Color32::from_rgb(s.rgb[0], s.rgb[1], s.rgb[2]);
                    let chosen = current == Some(s.rgb);
                    let button = egui::Button::new("").fill(fill).min_size(egui::vec2(22.0, 22.0)).stroke(if chosen {
                        egui::Stroke::new(2.0, ui.visuals().strong_text_color())
                    } else {
                        egui::Stroke::new(0.5, ui.visuals().weak_text_color())
                    });
                    if ui.add(button).on_hover_text(&s.name).clicked() {
                        picked = Some(s.rgb);
                        ui.close();
                    }
                    if k % 9 == 8 {
                        ui.end_row();
                    }
                }
            });
        });
    })
    .response
    .on_hover_text("Pick a thread from your palettes");
    picked
}

// ---------------------------------------------------------------- lettering

/// A font's preview picture, loaded once.
fn font_preview(ui: &egui::Ui, state: &mut InspectorState, font: &svg_input::lettering::Font) -> Option<egui::TextureHandle> {
    if let Some(t) = state.previews.get(&font.id) {
        return t.clone();
    }
    let texture = font.preview_image().and_then(|path| {
        let file = std::fs::File::open(path).ok()?;
        let mut decoder = png::Decoder::new(std::io::BufReader::new(file));
        decoder.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
        let mut reader = decoder.read_info().ok()?;
        let mut buf = vec![0; reader.output_buffer_size()];
        let info = reader.next_frame(&mut buf).ok()?;
        let (w, h) = (info.width as usize, info.height as usize);
        let rgba: Vec<u8> = match info.color_type {
            png::ColorType::Rgba => buf[..w * h * 4].to_vec(),
            png::ColorType::GrayscaleAlpha => buf[..w * h * 2].chunks(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
            _ => return None,
        };
        let image = egui::ColorImage::from_rgba_unmultiplied([w, h], &rgba);
        Some(ui.ctx().load_texture(format!("font preview {}", font.id), image, egui::TextureOptions::LINEAR))
    });
    state.previews.insert(font.id.clone(), texture.clone());
    texture
}

fn show_preview(ui: &mut egui::Ui, texture: &egui::TextureHandle, max_width: f32) {
    let size = texture.size_vec2();
    let k = (max_width / size.x).min(1.0);
    // the pictures are dark lines on a transparent ground
    egui::Frame::new().fill(egui::Color32::from_gray(235)).corner_radius(4.0).inner_margin(4.0).show(ui, |ui| {
        ui.image((texture.id(), size * k));
    });
}

/// The lettering settings of the selected objects (all of which carry lettering).
pub fn lettering_panel(ui: &mut egui::Ui, state: &mut InspectorState, objects: &[&SourceObject], edits: &mut Vec<Edit>) {
    use svg_input::lettering as l;
    let value = |k: &str| shared(objects, k).flatten().map(str::to_string);
    let fonts = l::font_list();
    if fonts.is_empty() {
        ui.colored_label(egui::Color32::from_rgb(230, 170, 40), "No Ink/Stitch fonts found. Lettering uses the fonts of your Ink/Stitch installation.");
        return;
    }

    // the text
    ui.label("Text");
    let buf = state.buffers.entry(l::TEXT.to_string()).or_insert_with(|| value(l::TEXT).unwrap_or_default());
    let edit = ui.add(egui::TextEdit::multiline(buf).desired_rows(2).desired_width(f32::INFINITY).hint_text("Type the text to sew"));
    if edit.changed() {
        edits.push((l::TEXT.into(), (!buf.is_empty()).then(|| buf.clone())));
    }
    if !edit.has_focus() && !edit.changed() {
        let want = value(l::TEXT).unwrap_or_default();
        if *buf != want {
            *buf = want;
        }
    }

    // the font
    let current = value(l::FONT).and_then(|k| l::find_font(&k));
    ui.horizontal(|ui| {
        ui.label("Font");
        let text = current.as_ref().map(|f| f.name.clone()).unwrap_or_else(|| "Choose a font".into());
        egui::ComboBox::from_id_salt("lettering font").selected_text(text).width(220.0).height(420.0).show_ui(ui, |ui| {
            ui.add(egui::TextEdit::singleline(&mut state.font_filter).hint_text("Search: name, monogram, script…").desired_width(260.0));
            let needle = state.font_filter.trim().to_lowercase();
            for font in fonts.iter() {
                if !needle.is_empty() && !font.name.to_lowercase().contains(&needle) && !font.keywords.iter().any(|k| k.to_lowercase().contains(&needle)) {
                    continue;
                }
                let range = format!("{:.0}–{:.0} mm", font.size * font.min_scale, font.size * font.max_scale);
                let label = format!("{}  ·  {range}{}", font.name, if font.is_cross_stitch() { "  ·  cross stitch" } else { "" });
                let selected = current.as_ref().is_some_and(|c| c.id == font.id);
                let r = ui.add(egui::Button::selectable(selected, label));
                let r = if r.hovered() {
                    match font_preview(ui, state, font) {
                        Some(t) => r.on_hover_ui(|ui| {
                            show_preview(ui, &t, 360.0);
                            if !font.description.is_empty() {
                                ui.label(&font.description);
                            }
                        }),
                        None => r,
                    }
                } else {
                    r
                };
                if r.clicked() {
                    edits.push((l::FONT.into(), Some(font.id.clone())));
                }
            }
        });
    });
    let Some(font) = current else {
        return;
    };
    if let Some(t) = font_preview(ui, state, &font) {
        show_preview(ui, &t, ui.available_width().min(320.0));
    }

    // size, within the font's range
    let (lo, hi) = (font.min_scale * 100.0, font.max_scale * 100.0);
    let mut scale: f64 = value(l::SCALE).and_then(|v| v.parse().ok()).unwrap_or(100.0);
    ui.horizontal(|ui| {
        ui.label("Size");
        if ui.add(egui::DragValue::new(&mut scale).range(lo.min(hi)..=hi.max(lo)).speed(1.0).suffix(" %")).changed() {
            edits.push((l::SCALE.into(), Some(format!("{scale:.0}"))));
        }
        ui.label(egui::RichText::new(format!("letters {:.1} mm tall", font.size * scale.clamp(lo.min(hi), hi.max(lo)) / 100.0)).weak());
    });

    // alignment along the line
    let align = value(l::ALIGN).unwrap_or_else(|| "left".into());
    ui.horizontal_wrapped(|ui| {
        ui.label("Align");
        for (id, name, tip) in [
            ("left", "Left", "The text starts at the line's start"),
            ("center", "Centre", "The text is centred on the line's middle"),
            ("right", "Right", "The text ends at the line's end"),
            ("block", "Justify", "Every line as wide as the widest, by spacing the words"),
        ] {
            if ui.selectable_label(align == id, name).on_hover_text(tip).clicked() && align != id {
                edits.push((l::ALIGN.into(), (id != "left").then(|| id.to_string())));
            }
        }
    });

    // trims
    let trim = value(l::TRIM).unwrap_or_else(|| "off".into());
    ui.horizontal_wrapped(|ui| {
        ui.label("Trim after each");
        for (id, name) in [("off", "None"), ("line", "Line"), ("word", "Word"), ("glyph", "Letter")] {
            if ui.selectable_label(trim == id, name).clicked() && trim != id {
                edits.push((l::TRIM.into(), (id != "off").then(|| id.to_string())));
            }
        }
    });

    // ours: the underlay pass first, then the satins back
    let first = value(l::UNDERLAY_FIRST).unwrap_or_else(|| "off".into());
    ui.horizontal_wrapped(|ui| {
        ui.label("Underlay first");
        for (id, name, tip) in [
            ("off", "Off", "Each letter's underlay just before its satin, as the font's author digitized it"),
            (
                "word",
                "Each word",
                "Pin each word first: the underlay of all its letters, then the satins back from the last letter. Letters the font sews apart (a capital standing off, say) get their own pass, so it adds no trims",
            ),
            ("text", "Whole text", "Pin the whole text first, then sew the satins back from the last letter. Gaps between words are crossed twice, so it adds a trim or jump per gap"),
        ] {
            if ui.selectable_label(first == id, name).on_hover_text(tip).clicked() && first != id {
                edits.push((l::UNDERLAY_FIRST.into(), (id != "off").then(|| id.to_string())));
            }
        }
    });

    // colours
    let by_font = value(l::COLORS).as_deref() == Some("font");
    ui.horizontal_wrapped(|ui| {
        ui.label("Thread");
        if ui.selectable_label(!by_font, "The line's colour").on_hover_text("Every letter in the line's stroke colour").clicked() && by_font {
            edits.push((l::COLORS.into(), None));
        }
        if ui.selectable_label(by_font, "The font's colours").on_hover_text("The colours the font was drawn in (for fonts with several colours)").clicked() && !by_font {
            edits.push((l::COLORS.into(), Some("font".into())));
        }
    });

    let mut back = value(l::BACK_AND_FORTH).map(|v| truthy(&v)).unwrap_or(false);
    if ui.checkbox(&mut back, "Sew every other line backwards").on_hover_text("Saves a long jump back to the start of each line").changed() {
        edits.push((l::BACK_AND_FORTH.into(), back.then(|| "True".to_string())));
    }

    // spacing
    for (key, label) in [(l::LETTER_SPACING, "Letter spacing"), (l::WORD_SPACING, "Word spacing"), (l::LINE_HEIGHT, "Line spacing")] {
        let mut v: f64 = value(key).and_then(|v| v.parse().ok()).unwrap_or(0.0);
        ui.horizontal(|ui| {
            ui.label(label);
            if ui.add(egui::DragValue::new(&mut v).range(-20.0..=50.0).speed(0.05).suffix(" mm")).changed() {
                edits.push((key.into(), (v != 0.0).then(|| format!("{v:.2}"))));
            }
        });
    }
    ui.label(egui::RichText::new(format!("Font: {} ({}).", font.name, font.license)).small().weak());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_show_with_their_fill_method_only() {
        let s = schema();
        let defs = s.for_kind(ElementKind::Fill);
        let by_name: BTreeMap<&str, &ParamDef> = defs.iter().map(|d| (d.name.as_str(), d)).collect();
        let shown = |method: &str| -> Vec<&str> {
            let svg = format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkstitch="http://inkstitch.org/namespace" width="99" height="99"><path d="M 9,9 H 90 V 90 Z" style="fill:#00aa00" inkstitch:fill_method="{method}"/></svg>"##
            );
            let design = svg_input::load_svg(&svg, "t").unwrap();
            defs.iter().filter(|d| visible(d, &[&design.objects[0]], &by_name)).map(|d| d.name.as_str()).collect()
        };
        for (method, with, without) in [
            ("tartan_fill", vec!["tartan_angle", "rows_per_thread", "herringbone_width_mm", "row_spacing_mm", "stop_at_ending_point"], vec!["guided_fill_angle", "pattern_size_mm"]),
            ("cross_stitch", vec!["cross_stitch_method", "cross_thread_count", "pattern_size_mm", "cross_offset_mm", "cross_rotation", "fill_coverage", "canvas_grid_origin", "max_cross_stitch_length_mm"], vec!["guided_fill_angle", "row_spacing_mm", "tartan_angle"]),
            ("guided_fill", vec!["guided_fill_angle", "guided_fill_strategy"], vec!["tartan_angle"]),
        ] {
            let shown = shown(method);
            assert!(with.iter().all(|p| shown.contains(p)) && !without.iter().any(|p| shown.contains(p)), "{method}: {shown:?}");
        }
    }
}
