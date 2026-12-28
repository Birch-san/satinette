//! The tartan editor: palette code, how it repeats and where it lies, written
//! as the JSON that Ink/Stitch keeps in its `tartan` attribute.

use super::{shared, Edit, InspectorState};
use inkstitch_core::design::{Color, SourceObject};
use inkstitch_core::tartan::colors::REGISTER_COLORS;
use inkstitch_core::tartan::palette::{Palette, Render, Stripe};
use inkstitch_core::tartan::{TartanSettings, TARTAN};

/// Patterns to start from. They are made up here and are nobody's tartan.
const EXAMPLES: [(&str, &str); 8] = [
    ("Two-colour check", "DB/12 W/12"),
    ("Harbour", "DB/16 LB8 W4 LB8 DG/10"),
    ("Bramble", "DP/14 DG10 R4 DG10 LP/6"),
    ("Ember", "DN/14 O6 DR12 Y1 DR12 K/8"),
    ("Meadow", "G/16 LY4 LG10 W1 LG10 DG/12"),
    ("Oatmeal", "LT/18 W6 T8 W6 DT/4"),
    ("Plain stripes that repeat", "...R10 W4 B10 W4..."),
    ("Different warp and weft", "(#00008c)/8.0 (#ffffff)/3.0 | (#004028)/8.0 (#ffffff)0.5 (#880000)/5.0"),
];

fn example(code: &str) -> TartanSettings {
    TartanSettings { palette: code.into(), symmetry: Palette::from_code(code).symmetry, ..Default::default() }
}

const CODE: &str = "tartan palette";

/// The editor's rows. Every change is one edit of the `tartan` parameter.
pub fn panel(ui: &mut egui::Ui, state: &mut InspectorState, objects: &[&SourceObject], edits: &mut Vec<Edit>) {
    let common = shared(objects, TARTAN);
    let json = match common {
        Some(v) => v,
        None => objects.iter().find_map(|o| o.params.get(TARTAN)).map(String::as_str),
    };
    let warn = ui.visuals().warn_fg_color;
    let parsed = TartanSettings::parse(json);
    let mut settings = parsed.clone().unwrap_or_default();
    let before = settings.clone();

    ui.group(|ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.strong("Tartan");
            let mut picked = None;
            ui.menu_button("Examples…", |ui| {
                for (name, code) in EXAMPLES {
                    ui.horizontal(|ui| {
                        swatch(ui, &Palette::from_code(code), &example(code), 24.0);
                        if ui.button(name).on_hover_text(code).clicked() {
                            picked = Some(code);
                            ui.close();
                        }
                    });
                }
            })
            .response
            .on_hover_text("Patterns to start from");
            if let Some(code) = picked {
                settings.palette = code.to_string();
                settings.symmetry = Palette::from_code(code).symmetry;
                state.buffers.insert(CODE.into(), code.to_string());
            }
        });
        if common.is_none() {
            ui.colored_label(warn, "These objects have different tartans. A change gives them all this one.");
        } else if parsed.is_none() {
            ui.colored_label(warn, "The tartan stored here cannot be read. A change replaces it.");
        } else if json.is_none() {
            ui.weak("None set yet: this is Ink/Stitch's default.");
        }

        ui.label("Stripes").on_hover_text(
            "A thread count, as tartans are written down: a colour and a number of threads for each stripe, \
             e.g. B/24 W4 B24 R2 K24 G24 W/2 (one thread is 0.5 mm; use the scale to change that).\n\n\
             Or Ink/Stitch's own notation, with any colour and widths in mm: (#0000ff)/12.0 (#ffffff)2.0.\n\n\
             The page of a tartan at the Scottish Register of Tartans can be pasted whole.\n\n\
             ? before a width (after a letter) leaves a gap, * lets the stripe before it go on. \
             ... at both ends repeats the stripes instead of mirroring them. | parts warp and weft, in Ink/Stitch's notation.",
        );
        let buf = state.buffers.entry(CODE.into()).or_insert_with(|| settings.palette.clone());
        let edit = ui.add(egui::TextEdit::multiline(buf).desired_rows(2).desired_width(f32::INFINITY).hint_text("B/24 W4 B24 R2 K24 G24 W/2"));
        if edit.changed() {
            let was = Palette::from_code(&settings.palette).symmetry;
            let now = Palette::from_code(buf).symmetry;
            settings.palette = buf.trim().to_string();
            if was != now {
                settings.symmetry = now;
            }
        } else if !edit.has_focus() && buf.trim() != settings.palette.trim() {
            // follow changes made elsewhere
            *buf = settings.palette.clone();
        }

        let palette = Palette::from_code(&settings.palette);
        ui.horizontal(|ui| {
            swatch(ui, &palette, &settings, 96.0);
            ui.vertical(|ui| {
                stripe_chips(ui, if palette.equal_warp_weft { "" } else { "Warp" }, &palette.warp, settings.scale);
                if !palette.equal_warp_weft {
                    stripe_chips(ui, "Weft", &palette.weft, settings.scale);
                }
                ui.menu_button("Colour letters", |ui| {
                    egui::Grid::new("tartan_letters").num_columns(6).show(ui, |ui| {
                        for (i, (letter, name, color)) in REGISTER_COLORS.iter().enumerate() {
                            chip(ui, Some(*color), 14.0);
                            ui.monospace(*letter);
                            ui.label(*name);
                            if i % 2 == 1 {
                                ui.end_row();
                            }
                        }
                    });
                });
            });
        });

        ui.checkbox(&mut settings.symmetry, "Mirror the stripes").on_hover_text("On: the stripes run to the last one and back again, as in most tartans. Off: they start over from the first.");
        number(ui, state, "Scale (%)", "Of all stripes. At 100 %, one thread of a thread count is 0.5 mm.", &mut settings.scale);
        number(ui, state, "Rotate (deg)", "Turns the stripes about the middle of the shape.", &mut settings.rotate);
        number(ui, state, "Offset X (mm)", "Moves the pattern to the left.", &mut settings.offset_x);
        number(ui, state, "Offset Y (mm)", "Moves the pattern up.", &mut settings.offset_y);
        number(ui, state, "Thinnest filled stripe (mm)", "Stripes up to this width are sewn as a line of running stitch on top, instead of being filled.", &mut settings.min_stripe_width);
    });

    if settings != before {
        // (keeping what else Ink/Stitch's dialog stores there)
        edits.push((TARTAN.to_string(), Some(settings.to_json(json))));
    }
}

/// A number, typed; nothing changes while it is incomplete.
fn number(ui: &mut egui::Ui, state: &mut InspectorState, label: &str, tooltip: &str, value: &mut f64) {
    ui.horizontal(|ui| {
        ui.label(label).on_hover_text(tooltip);
        let buf = state.buffers.entry(format!("tartan {label}")).or_insert_with(|| value.to_string());
        let edit = ui.add(egui::TextEdit::singleline(buf).desired_width(70.0));
        let typed = buf.trim().parse::<f64>().ok().filter(|v| v.is_finite());
        if edit.changed() {
            if let Some(v) = typed {
                *value = v;
            }
        } else if !edit.has_focus() && typed != Some(*value) {
            *buf = value.to_string();
        }
    });
}

fn chip(ui: &mut egui::Ui, color: Option<Color>, size: f32) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    let outline = egui::Stroke::new(0.5, ui.visuals().weak_text_color());
    match color {
        Some(c) => ui.painter().rect_filled(rect, 1.0, egui::Color32::from_rgb(c.r, c.g, c.b)),
        // a gap
        None => ui.painter().line_segment([rect.left_bottom(), rect.right_top()], outline),
    };
    ui.painter().rect_stroke(rect, 1.0, outline, egui::StrokeKind::Inside);
    response
}

/// The stripes in order, with their widths as sewn.
fn stripe_chips(ui: &mut egui::Ui, title: &str, stripes: &[Stripe], scale: f64) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        if !title.is_empty() {
            ui.weak(title);
        }
        if stripes.is_empty() {
            ui.colored_label(ui.visuals().warn_fg_color, "no stripes");
        }
        let mut last = None;
        for s in stripes {
            let (color, what) = match s.render {
                Render::Sewn => (Some(s.color), s.color.hex()),
                Render::Gap => (None, "a gap (or a colour that is not known)".into()),
                Render::Continue => (last, "the stripe before it goes on".into()),
            };
            last = color;
            chip(ui, color, 14.0).on_hover_text(format!("{what}, {:.1} mm", s.width * scale / 100.0));
        }
    });
}

/// A picture of the weave: one repeat and a little more.
fn swatch(ui: &mut egui::Ui, palette: &Palette, settings: &TartanSettings, size: f32) {
    // colour, width, and whether it is sewn as a line, on top of the fills
    type Band = (Option<Color>, f64, bool);
    let n = (size / 2.0) as i32;
    let total = |stripes: &[Stripe]| {
        let inner: f64 = if settings.symmetry && stripes.len() > 2 { stripes[1..stripes.len() - 1].iter().map(|s| s.width).sum() } else { 0.0 };
        stripes.iter().map(|s| s.width).sum::<f64>() + inner
    };
    let span = total(&palette.warp).max(total(&palette.weft)) * 1.25;
    let sett = |stripes: &[Stripe]| -> Vec<Band> {
        let mut last = None;
        let mut out: Vec<Band> = stripes
            .iter()
            .map(|s| {
                let line = s.render == Render::Sewn && s.width * settings.scale / 100.0 <= settings.min_stripe_width;
                last = match s.render {
                    Render::Sewn => Some(s.color),
                    Render::Gap => None,
                    Render::Continue => last,
                };
                // a line is at least wide enough to be seen
                (last, if line { s.width.max(span / n as f64 * 1.4) } else { s.width }, line)
            })
            .collect();
        if settings.symmetry && out.len() > 2 {
            let back: Vec<_> = out[1..out.len() - 1].iter().rev().cloned().collect();
            out.extend(back);
        }
        out
    };
    let (warp, weft) = (sett(&palette.warp), sett(&palette.weft));
    let width = |s: &[Band]| s.iter().map(|b| b.1).sum::<f64>();
    let (warp_width, weft_width) = (width(&warp), width(&weft));
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    let painter = ui.painter_at(rect);
    if span > 0.0 {
        let at = |bands: &[Band], total: f64, x: f64| -> (Option<Color>, bool) {
            let mut x = if total > 0.0 { x.rem_euclid(total) } else { return (None, false) };
            for (color, w, line) in bands {
                if x < *w {
                    return (*color, *line);
                }
                x -= w;
            }
            (None, false)
        };
        let cell = size / n as f32;
        let (sin, cos) = (-settings.rotate).to_radians().sin_cos();
        let mut mesh = egui::Mesh::default();
        for j in 0..n {
            for i in 0..n {
                let (x, y) = ((i as f64 + 0.5) / n as f64 * span, (j as f64 + 0.5) / n as f64 * span);
                let (u, v) = (cos * x - sin * y, sin * x + cos * y);
                // twill: two threads over, two under, one further along each row
                let color = match (at(&warp, warp_width, u), at(&weft, weft_width, v)) {
                    (_, (line, true)) | ((line, true), _) => line,
                    ((warp, _), (weft, _)) => if (i + j).rem_euclid(4) < 2 { warp } else { weft },
                };
                if let Some(c) = color {
                    let min = rect.min + egui::vec2(i as f32 * cell, j as f32 * cell);
                    mesh.add_colored_rect(egui::Rect::from_min_size(min, egui::vec2(cell, cell)), egui::Color32::from_rgb(c.r, c.g, c.b));
                }
            }
        }
        painter.add(mesh);
    }
    painter.rect_stroke(rect, 2.0, egui::Stroke::new(0.5, ui.visuals().weak_text_color()), egui::StrokeKind::Inside);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn examples_can_be_sewn() {
        for (name, code) in EXAMPLES {
            let (warp, weft) = example(code).stripes();
            assert!(warp.len() >= 2 && weft.len() >= 2, "{name}");
            assert!(warp.iter().chain(&weft).all(|s| s.render == Render::Sewn), "{name}: every colour is known");
        }
    }
}
