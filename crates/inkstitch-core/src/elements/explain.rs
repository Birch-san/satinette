//! Plain-language account of how each object is interpreted: which kind of
//! stitching it gets and why, how a satin's rails and rungs were found, and
//! which trims and stops it causes. Not part of Ink/Stitch; it exists so the
//! app can show what is otherwise only visible after simulating.

use super::satin::{self, RungSource, SatinInfo};
use super::{kinds_for_object, Element, ElementKind};
use crate::design::{Design, SourceObject};
use crate::geom::PIXELS_PER_MM;
use crate::params::ParamAccess;

#[derive(Clone, Debug)]
pub struct ElementReport {
    pub kind: ElementKind,
    /// One line, e.g. "Satin between two drawn rails".
    pub title: String,
    pub notes: Vec<String>,
    pub warnings: Vec<String>,
    pub satin: Option<SatinInfo>,
}

#[derive(Clone, Debug)]
pub struct ObjectReport {
    pub id: String,
    pub elements: Vec<ElementReport>,
    /// Notes that concern the object as a whole (ignored, trims, stops, commands).
    pub notes: Vec<String>,
}

fn mm(px: f64) -> f64 {
    px / PIXELS_PER_MM
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn fill_method_label(method: &str) -> &str {
    match method {
        "auto_fill" => "tatami",
        "contour_fill" => "contour",
        "circular_fill" => "circular",
        "linear_gradient_fill" => "linear gradient",
        "guided_fill" => "guided",
        "meander_fill" => "meander",
        "pooled_edge_fill" => "pooled edge (watercolour)",
        "legacy_fill" => "legacy",
        "tartan_fill" => "tartan",
        "cross_stitch" => "cross stitch",
        other => other,
    }
}

fn stroke_report(obj: &SourceObject, threshold_px: f64) -> ElementReport {
    let method = obj.get_str_param("stroke_method", "running_stitch");
    let mut title = match method {
        "ripple_stitch" => "Ripple stitch".to_string(),
        "zigzag_stitch" => "Zig-zag stitch along the line".to_string(),
        "manual_stitch" => "Manual stitch: one stitch per node".to_string(),
        _ => "Running stitch along the line".to_string(),
    };
    let repeats = obj.get_str_param("bean_stitch_repeats", "0");
    if method == "running_stitch" && repeats.split_whitespace().any(|r| r.parse::<i64>().map(|n| n > 0).unwrap_or(false)) {
        title = format!("Bean stitch along the line (repeats {repeats})");
    }
    let mut notes = Vec::new();
    if obj.get_boolean_param("satin_column", false) && obj.path.len() <= 1 {
        notes.push(format!(
            "Marked as a satin column, but the line is {:.2} mm wide, not wider than the {:.2} mm satin threshold (a design setting), \
             so it is sewn as a line instead. Two rails have no such limit.",
            mm(obj.stroke_width),
            mm(threshold_px)
        ));
    }
    ElementReport { kind: ElementKind::Stroke, title, notes, warnings: Vec::new(), satin: None }
}

fn satin_report(el: &Element) -> ElementReport {
    let mut notes = Vec::new();
    let mut warnings = Vec::new();
    let info = match satin::info(el) {
        Ok(info) => info,
        Err(e) => {
            return ElementReport { kind: el.kind, title: "Satin column".into(), notes, warnings: vec![e.to_string()], satin: None };
        }
    };
    let title = if let Some(shape) = &info.shape {
        let flat = |a: f64, b: f64| (b - a).rem_euclid(1.0) * shape.outline_length > 0.5;
        let describe = |flat: bool| if flat { "a flat end" } else { "a point" };
        notes.push(format!(
            "The outline is split into two rails at end A ({}) and end B ({}){}.",
            describe(flat(shape.ends[0], shape.ends[1])),
            describe(flat(shape.ends[2], shape.ends[3])),
            if shape.stored { ", placed by you" } else { ", found automatically at the ends of the shape's long axis" }
        ));
        "Satin across the filled shape".to_string()
    } else if info.from_stroke {
        use crate::elements::satin::stroke_to_satin::LineCap;
        let open = el.obj.path.len() == 1 && !el.obj.path[0].closed;
        match LineCap::from_style(el.get_param("svg:stroke-linecap")) {
            LineCap::Round if open => notes.push("Both ends are rounded off, as the stroke's round caps draw them: the satin carries on round a half circle as wide as the satin there.".into()),
            LineCap::Square if open => notes.push("Both ends carry on by half the satin's width, as the stroke's square caps draw them.".into()),
            _ => {}
        }
        if let Some(profile) = &el.obj.stroke_pressure {
            let floor = crate::elements::satin::stroke_to_satin::MIN_PRESSURE_WIDTH_MM;
            let narrowest = (mm(el.stroke_width()) * profile.min()).max(floor);
            notes.push(format!(
                "The width follows the stroke's pressure curve, {:.2} mm at its widest and {:.2} mm at its narrowest{}.",
                mm(el.stroke_width()),
                narrowest,
                if mm(el.stroke_width()) * profile.min() < floor { " (held at the narrowest satin that can be sewn)" } else { "" }
            ));
            format!("Satin from a line up to {:.2} mm wide", mm(el.stroke_width()))
        } else {
            notes.push(format!("Rails are built {:.2} mm either side of the line (half its width).", mm(el.stroke_width()) / 2.0));
            format!("Satin from a {:.2} mm wide line", mm(el.stroke_width()))
        }
    } else {
        "Satin between two drawn rails".to_string()
    };
    if info.rails.len() != 2 {
        warnings.push("Ink/Stitch could not find two rails here.".into());
    }
    let count = |f: &dyn Fn(RungSource) -> bool| info.rungs.iter().filter(|r| f(r.source)).count();
    let drawn = count(&|s| s == RungSource::Drawn);
    let synthesized = count(&|s| s == RungSource::Synthesized);
    let converted = count(&|s| s == RungSource::Converted);
    let data = count(&|s| matches!(s, RungSource::Data(_)));
    if drawn > 0 {
        notes.push(format!("{} drawn in the artwork.", plural(drawn, "rung is", "rungs are")));
    }
    if synthesized > 0 || (info.shape.is_none() && !info.from_stroke && drawn == 0 && data == 0) {
        notes.push(format!(
            "No rungs are drawn, so the rails' nodes are paired up in order ({}). Add rungs if the stitch angle twists.",
            plural(synthesized, "rung", "rungs")
        ));
    }
    if converted > 0 {
        notes.push(format!("{} made at the line's nodes.", plural(converted, "rung was", "rungs were")));
    }
    if data > 0 {
        notes.push(format!("{} set here (stored on the object, not drawn).", plural(data, "rung is", "rungs are")));
    } else if info.shape.is_some() {
        notes.push("No rungs: the two rails are matched up evenly along their length.".into());
    }
    let ignored = info.rungs.iter().filter(|r| r.ignored).count();
    if ignored > 0 {
        warnings.push(format!("{} a rail more than once and {} ignored.", plural(ignored, "rung crosses", "rungs cross"), if ignored == 1 { "is" } else { "are" }));
    }
    match info.reversed {
        (true, true) => notes.push("Both rails run in reverse (stitching starts at the other end).".into()),
        (false, true) | (true, false) => notes.push(format!(
            "Rail {} was drawn in the other direction and is reversed for stitching.",
            if info.reversed.0 { 1 } else { 2 }
        )),
        _ => {}
    }
    let ring = info.rails.len() == 2 && info.rails.iter().all(|r| r.len() > 3 && r[0].distance(r[r.len() - 1]) < 0.01);
    if ring && el.uses_previous_stitch() || ring && el.has_command("starting_point") {
        if el.obj.get_boolean_param(crate::elements::satin::SATIN_RING_START_HERE, false) {
            notes.push(format!(
                "A ring: its stitches begin right where it starts ({}), so no running stitch leads round under it to its first node.",
                if el.has_command("starting_point") { "at the start position" } else { "nearest the stitch before it" }
            ));
        } else {
            notes.push(
                "A ring: as in Ink/Stitch, its stitches begin at its first node, reached by a running stitch along its centre from where it starts, \
                 which the satin then sews over. Tick “Rings start right there” to begin where it starts instead."
                    .into(),
            );
        }
    }
    if el.obj.get_boolean_param(crate::elements::satin::SATIN_TWO_TONE, false) {
        match &el.obj.two_tone {
            Some(t) => {
                let least = el.obj.float_param(crate::elements::satin::SATIN_TWO_TONE_LEAST, 0.0).clamp(0.0, 50.0);
                notes.push(format!(
                    "Two threads from the fill it borders: each V of the satin (across and back) is sewn in {} or {}, whichever the \
                     fill shows just inside the satin's inner edge (at least 1 mm inside the outline; the painting where the fill \
                     is not sewn before it){}. Where the fill shows less than {:.0}% of a \
                     thread, only the other is used. The light V's go first, with the underlay, travelling down the middle of the \
                     satin where the dark V's cover it; the dark V's follow, running along the outer edge across short gaps and \
                     cutting the thread across gaps over {:.1} mm.",
                    t.light.hex(),
                    t.dark.hex(),
                    if least > 0.0 { format!(", each thread keeping at least {least:.0}% of the V's") } else { ", so a stretch may be all one thread".to_string() },
                    el.obj.float_param(crate::elements::satin::SATIN_TWO_TONE_SNAP, 15.0).clamp(0.0, 50.0),
                    el.obj.get_float_param(crate::elements::satin::SATIN_TWO_TONE_CUT, None).map(|v| v / crate::PIXELS_PER_MM).unwrap_or(2.0)
                ))
            }
            None => warnings.push(
                "\"Two threads from the fill\" is on, but no pooled-edge fill that takes its density from an image lies along this satin, so it is sewn in its own colour.".into(),
            ),
        }
    }
    ElementReport { kind: el.kind, title, notes, warnings, satin: Some(info) }
}

fn fill_report(obj: &SourceObject, el: &Element, images: &[crate::design::RasterImage]) -> ElementReport {
    if crate::prepare::is_applique(obj) {
        // the sequence itself is described by the preparation step's note
        return ElementReport { kind: ElementKind::Fill, title: "Appliqué".into(), notes: Vec::new(), warnings: Vec::new(), satin: None };
    }
    let method = obj.get_str_param("fill_method", "auto_fill");
    let mut notes = Vec::new();
    let bare = method == crate::elements::fill::POOLED_EDGE_FILL && obj.get_boolean_param(crate::elements::fill::POOLED_CENTRE_UNSEWN, false);
    // (Ink/Stitch gives cross stitch no underlay, whatever the setting)
    if obj.get_boolean_param("fill_underlay", true) && !bare && method != "cross_stitch" {
        notes.push("With fill underlay.".into());
    }
    if method == crate::elements::fill::POOLED_EDGE_FILL {
        let set = obj.params.get(crate::elements::fill::POOLED_EDGE_COLOR).and_then(|v| crate::design::Color::from_hex(v));
        let rim = match set {
            Some(c) => format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b),
            None => "not set, so a darker shade of the fill colour".into(),
        };
        if obj.get_boolean_param(crate::elements::fill::POOLED_CENTRE_UNSEWN, false) {
            let faintest = obj.params.get("pooled_faintest_percent").and_then(|v| v.parse::<f64>().ok()).unwrap_or(30.0);
            notes.push(format!(
                "Rings following the outline, in the rim colour ({rim}) only: it gathers towards the edge and thins out towards the \
                 middle, where the fabric shows instead of the fill colour. Nowhere is thinner than {faintest:.0}% of a full fill; \
                 below half of that the fabric is left bare. No underlay, and the thread is cut where it would jump across bare fabric."
            ));
        } else {
            notes.push(format!(
                "Rings following the outline, every one sewn once: the rim colour ({rim}) gathers towards the edge and is mixed thinly \
                 through the middle in blotches; the fill colour makes up the rest. The rim colour is sewn first (with the underlay), \
                 travelling under where the fill colour will cover it, so the fill colour adds one colour change."
            ));
        }
    }
    let mut warnings = Vec::new();
    if let Some(w) = rows_merge_warning(obj, el, method) {
        warnings.push(w);
    }
    if method == crate::elements::fill::POOLED_EDGE_FILL && crate::prepare::wants_density_image(obj) {
        image_density_notes(obj, el, images, &mut notes, &mut warnings);
    }
    if method == crate::elements::fill::RELIEF_FILL {
        relief_notes(obj, images, &mut notes, &mut warnings);
    }
    match method {
        "cross_stitch" => cross_stitch_notes(el, &mut notes, &mut warnings),
        "tartan_fill" => tartan_notes(obj, el, &mut notes, &mut warnings),
        _ => {}
    }
    if crate::prepare::has_satin_edge(obj) {
        let e = crate::prepare::SatinEdge::of(obj, el.metadata.satin_threshold_px());
        let px = crate::PIXELS_PER_MM;
        notes.push(format!(
            "Satin edge: a {:.1} mm satin {}, in {}, sewn after the fill. Its outer side is smooth; its inner ends \
             {} {:.2} {} {:.1} mm in from there, and the fill stops {}, under the shortest of them, so satin and fill \
             interlock instead of piling up.{}{}{}",
            e.width / px,
            if e.outside <= 0.0 {
                "just inside the outline".to_string()
            } else {
                format!("where the stroke is drawn, reaching {:.2} mm outside the outline", e.outside / px)
            },
            if e.two_tone { "the fill's two threads".to_string() } else { e.color.hex() },
            if e.long_and_short { "alternate long and short (long and short stitch), between" } else { "stop anywhere from" },
            e.width * (1.0 - e.feather) / px,
            if e.long_and_short { "and" } else { "to" },
            e.width / px,
            {
                let inset = e.fill_inset() / px;
                format!("{:.2} mm {} the outline", inset.abs(), if inset < 0.0 { "past" } else { "inside" })
            },
            if obj.stroke.is_some() { " The stroke gives it its colour and width and is not sewn on its own." } else { "" },
            match obj.params.get("fill_satin_edge_pull_compensation_mm").map(|v| v.trim()).filter(|v| !v.is_empty()) {
                Some(v) if v.split_whitespace().count() > 1 => format!(" Pull compensation {} mm (outer, inner).", v.split_whitespace().collect::<Vec<_>>().join(", ")),
                Some(v) => format!(" Pull compensation {v} mm on each side."),
                None => " No pull compensation.".to_string(),
            },
            {
                let names = ["centre-walk", "contour", "zig-zag"];
                let on: Vec<&str> = crate::prepare::SATIN_EDGE_UNDERLAY.iter().zip(names).filter(|(k, _)| obj.get_boolean_param(k, false)).map(|(_, n)| n).collect();
                match on.len() {
                    0 => " No underlay under the edge.".to_string(),
                    _ => format!(
                        " Under it, {} underlay, kept to the outer {:.2} mm that every satin stitch covers.",
                        match on.as_slice() {
                            [a] => a.to_string(),
                            [a, b] => format!("{a} and {b}"),
                            _ => format!("{}, {} and {}", on[0], on[1], on[2]),
                        },
                        e.width * (1.0 - e.feather) / px
                    ),
                }
            }
        ));
    }
    ElementReport { kind: ElementKind::Fill, title: format!("Fill: {}", fill_method_label(method)), notes, warnings, satin: None }
}

/// The grid of a cross stitch fill, and shapes it finds no room in.
fn cross_stitch_notes(el: &Element, notes: &mut Vec<String>, warnings: &mut Vec<String>) {
    use crate::elements::fill::{cross_stitch_params, cross_stitch_shapes};
    let p = cross_stitch_params(el);
    let half = p.method.starts_with("half_cross");
    let (w, h) = (mm(p.pattern_size.0), mm(p.pattern_size.1));
    let Ok(shapes) = cross_stitch_shapes(el, None) else { return };
    // Ink/Stitch's own check (`CrossPatternCoverageWarning`)
    let counts: Vec<usize> = shapes.iter().filter_map(|s| crate::stitches::cross_stitch::cross_count(&p, s).ok()).collect();
    let total: usize = counts.iter().sum();
    notes.push(format!(
        "Crosses on a grid of {w:.1} \u{d7} {h:.1} mm{}, {}. A square is sewn where the shape covers at least {:.0}% of it: {}.",
        if p.rotation != 0.0 { format!(", turned by {}\u{b0}", p.rotation) } else { String::new() },
        if p.canvas_grid_origin {
            "lined up with the page, so that neighbouring cross stitch fills share it (and moving the object can change its crosses)"
        } else {
            "lined up with this object, so that it is sewn the same wherever it lies"
        },
        p.coverage,
        plural(total, "square", "squares"),
    ));
    if !half {
        let threads = p.thread_count.abs();
        if threads < 2 {
            notes.push("The thread count is taken as 2, the least a whole cross can have.".into());
        } else if threads % 2 == 1 {
            notes.push(format!("A whole cross takes an even thread count, so {threads} is sewn as {}.", threads - 1));
        }
    }
    let empty = counts.iter().filter(|&&n| n == 0).count();
    if empty > 0 {
        warnings.push(format!(
            "{} too small for a single cross, so nothing is sewn there. Try a smaller pattern size, a lower fill coverage, or expand the shape.",
            if counts.len() == 1 { "The shape is".to_string() } else { format!("{empty} of the {} parts of this shape are", counts.len()) }
        ));
    }
}

/// The stripes of a tartan, and tartans with nothing to sew.
fn tartan_notes(obj: &SourceObject, el: &Element, notes: &mut Vec<String>, warnings: &mut Vec<String>) {
    use crate::tartan::palette::{Render, Stripe};
    use crate::tartan::TARTAN;
    let Ok(s) = crate::elements::fill::tartan_settings(el) else {
        // stitching says so as well
        warnings.push("The tartan settings of this object cannot be read.".into());
        return;
    };
    let (warp, weft) = s.stripes();
    if warp.is_empty() && weft.is_empty() {
        warnings.push("This tartan has no stripes to sew. Write some under \u{201c}Tartan\u{201d}, or start from an example there.".into());
        return;
    }
    if obj.params.get(TARTAN).map_or(true, |t| t.trim().is_empty()) {
        warnings.push("No tartan is set, so Ink/Stitch's default is sewn: dark stripes with gaps between them.".into());
    }
    let thin = |stripe: &Stripe| stripe.width * s.scale / 100.0 <= s.min_stripe_width;
    let mut colors = Vec::new();
    for stripe in warp.iter().chain(&weft).filter(|s| s.render == Render::Sewn) {
        if !colors.contains(&stripe.color) {
            colors.push(stripe.color);
        }
    }
    let lines = warp.iter().chain(&weft).any(|s| s.render == Render::Sewn && thin(s));
    let (warp_width, weft_width) = s.widths();
    let same = warp == weft;
    let sizes = |n: usize, width: f64| format!("{}, {width:.1} mm together", plural(n, "stripe", "stripes"));
    notes.push(format!(
        "{}{} in {}. Warp and weft are each sewn in half of the rows, so where they cross, both threads show; each colour is sewn once across the whole shape.",
        if same { sizes(warp.len(), warp_width) } else { format!("Warp: {}; weft: {}", sizes(warp.len(), warp_width), sizes(weft.len(), weft_width)) },
        if s.symmetry { ", mirrored and repeated across the shape," } else { ", repeated across the shape," },
        plural(colors.len(), "colour", "colours"),
    ));
    if lines {
        notes.push(format!("Stripes up to {} mm wide are lines of running stitch, sewn after the fills so that they lie on top.", s.min_stripe_width));
    }
    let herringbone = mm(el.float_param("herringbone_width_mm", 0.0));
    if herringbone > 0.0 {
        notes.push(format!("Herringbone: the slope of the rows turns every {herringbone:.1} mm."));
    }
}

/// Rows no further apart than the minimum stitch length: the step from one row's end to the next
/// row's start is that short, so the plan drops it (as Ink/Stitch does: `length <= min`) and each
/// row starts from the last one's end hole. Rows then pair up into Vs at every edge, with a gap
/// beside each.
fn rows_merge_warning(obj: &SourceObject, el: &Element, method: &str) -> Option<String> {
    let rows_end_at_edges = matches!(method, "auto_fill" | "tatami_fill" | "legacy_fill" | "guided_fill" | "linear_gradient_fill")
        // (rows of one direction lie side by side only within a thread)
        || (method == "tartan_fill" && obj.int_param("rows_per_thread", 2) > 1)
        || method == crate::elements::fill::RELIEF_FILL;
    if !rows_end_at_edges {
        return None;
    }
    // px, as the fill reads them
    let spacing = obj.float_param("row_spacing_mm", 0.25).max(0.1 * PIXELS_PER_MM);
    let spacing = match obj.get_float_param("end_row_spacing_mm", None) {
        Some(end) if end > 0.0 && matches!(method, "auto_fill" | "tatami_fill") => spacing.min(end),
        _ => spacing,
    };
    // `stitch.min_stitch_length or min_stitch_len`: 0 on the object means the design's
    let own = obj.get_float_param("min_stitch_length_mm", None).filter(|v| *v != 0.0);
    let min = own.unwrap_or(el.metadata.min_stitch_len_mm * PIXELS_PER_MM);
    if spacing > min {
        return None;
    }
    let (spacing, min) = (mm(spacing), mm(min));
    let whose = if own.is_some() {
        "this object's own minimum stitch length (under \u{201c}Lock stitches, trims and stops\u{201d})"
    } else {
        "the design's minimum stitch length (in Design settings), or give this fill its own under \u{201c}Lock stitches, trims and stops\u{201d}"
    };
    Some(format!(
        "Rows are {spacing:.2} mm apart, no more than the minimum stitch length ({min:.2} mm), so the short step from each row's end \
         to the next row's start is dropped: each row starts from the last one's end, and they pair up in Vs at the edges with gaps \
         beside them. Set {whose} below {spacing:.2} mm."
    ))
}

/// What a pooled-edge fill found in the image it takes its density from.
fn image_density_notes(obj: &SourceObject, el: &Element, images: &[crate::design::RasterImage], notes: &mut Vec<String>, warnings: &mut Vec<String>) {
    use crate::elements::fill::FillParams;
    use crate::stitches::image_density::{density_map, DensityParams};
    let Some(img) = crate::prepare::density_image_for(obj, images) else {
        warnings.push("\"Density from an image\" is on, but no image layer lies under this shape (or none has the name given), so the edge and wash settings are used.".into());
        return;
    };
    if img.rgb.is_empty() {
        notes.push(format!("Density from the image \u{201c}{}\u{201d} (its pixels are read when the fill is stitched).", img.name));
        return;
    }
    let p = FillParams::read(el);
    let light = el.fill_color();
    let dark = p.pooled_edge_color.unwrap_or_else(|| crate::elements::fill::darker(light));
    let Some(outline) = crate::prepare::fill_polygon(obj.knockout_original.as_deref().unwrap_or(&obj.path)) else { return };
    let shape = crate::prepare::fill_polygon(&obj.path).unwrap_or_else(|| outline.clone());
    let params = DensityParams {
        light,
        dark,
        detail: p.pooled_image_detail,
        contrast: p.pooled_image_contrast,
        lightness: p.pooled_image_lightness,
        overlap: if p.pooled_centre_unsewn { 0.0 } else { crate::elements::fill::thread_overlap(&p) },
        light_is_paper: p.pooled_centre_unsewn,
    };
    let ignore = obj.density_mask.as_deref().and_then(|m| crate::prepare::density_mask_geometry(m));
    let asked = obj.get_boolean_param(crate::elements::fill::POOLED_IMAGE_IGNORE_ABOVE, false);
    match density_map(img, &outline, &shape, ignore.as_ref(), &params) {
        Ok(Some(map)) => {
            let s = &map.stats;
            let hex = |c: [u8; 3]| format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2]);
            let pct = |v: f64| (v * 100.0).round();
            notes.push(format!(
                "Density from the image \u{201c}{}\u{201d}: paper {}, pigment about {}. {:.0}% of the image under the shape was left out as another colour (eyes, cheeks…). \
                 Rim colour: {}% on average, {}–{}% across most of the shape.",
                img.name,
                hex(s.paper),
                hex(s.pigment),
                100.0 * s.ignored as f64 / (s.used + s.ignored).max(1) as f64,
                pct(s.mean),
                pct(s.low),
                pct(s.high)
            ));
            if asked {
                let under = s.used + s.ignored + s.masked;
                notes.push(if s.masked > 0 {
                    format!(
                        "{:.0}% of the image under the shape lies under objects sewn on top (and {:.1} mm around them), so it is not read: those spots take the painting around them.",
                        100.0 * s.masked as f64 / under.max(1) as f64,
                        obj.float_param(crate::elements::fill::POOLED_IMAGE_IGNORE_MARGIN, 0.5).max(0.0) / crate::PIXELS_PER_MM
                    )
                } else {
                    "\"Ignore the image under objects on top\" is on, but no object sewn after this fill lies over it (objects along its outline, \
                     such as a border, do not count)."
                        .to_string()
                });
            }
        }
        Ok(None) => warnings.push(format!("Could not read a density from the image \u{201c}{}\u{201d} (too little of it lies under the shape), so the edge and wash settings are used.", img.name)),
        Err(e) => warnings.push(format!("Reading the image failed: {e}")),
    }
}

/// Reports for every object of the design, in stitching order.
/// What a relief fill reads, and how its rows come out.
fn relief_notes(obj: &SourceObject, images: &[crate::design::RasterImage], notes: &mut Vec<String>, warnings: &mut Vec<String>) {
    use crate::elements::fill::{RELIEF_IMAGE, RELIEF_SMOOTHING};
    let Some(img) = crate::prepare::image_for(obj, images) else {
        let named = obj.get_str_param(RELIEF_IMAGE, "").trim().to_string();
        warnings.push(if named.is_empty() {
            "Relief fill: no image layer with \"depth\" in its name was found, so this is sewn as a tatami fill. Place a depth map over the artwork (a hidden image layer, nearer is brighter) and name it so, or give its name.".into()
        } else {
            format!("Relief fill: no image layer is called \u{201c}{named}\u{201d}, so this is sewn as a tatami fill.")
        });
        return;
    };
    let smoothing = obj.float_param(RELIEF_SMOOTHING, 1.5).max(0.0) / crate::PIXELS_PER_MM;
    let Some(shape) = crate::prepare::fill_polygon(&obj.path) else { return };
    let params = crate::stitches::relief_fill::ReliefParams {
        row_spacing: obj.float_param("row_spacing_mm", 0.25).max(0.05),
        stitch_length: obj.float_param("max_stitch_length_mm", 3.0).max(0.1),
        staggers: obj.float_param("staggers", 4.0),
        running_stitch_length: obj.float_param("running_stitch_length_mm", 1.5).max(0.1),
        running_stitch_tolerance: 0.2,
        smoothing: obj.float_param(RELIEF_SMOOTHING, 1.5).max(0.0),
        keep_edges: obj.get_boolean_param(crate::elements::fill::RELIEF_KEEP_EDGES, false),
        skip_last: false,
        starting_point: None,
        ending_point: None,
        underpath: true,
    };
    let ignore = obj.density_mask.as_deref().and_then(|m| crate::prepare::density_mask_geometry(m));
    let field = crate::stitches::relief_fill::relief_field(&shape, img, ignore.as_ref(), &params);
    notes.push(format!(
        "Relief: rows wrap round the form the depth image \u{201c}{}\u{201d} shows (smoothed over {smoothing:.1} mm{}), following lines of equal depth but kept evenly spaced, rather than running straight across.",
        img.name,
        if params.keep_edges { ", keeping its steps sharp" } else { "" }
    ));
    if let Some(info) = field {
        let px = crate::PIXELS_PER_MM;
        notes.push(format!(
            "Rows are {:.2}–{:.2} mm apart over most of the shape (asked: {:.2} mm).{}",
            info.spacing.0 / px,
            info.spacing.1 / px,
            params.row_spacing / px,
            match (info.spirals, info.cuts) {
                (0, 0) => String::new(),
                (0, c) => format!(" Rows that close round a top start and end at {c} short {} to the edge.", if c == 1 { "cut" } else { "cuts" }),
                (sp, c) => format!(
                    " The rings round {} {} are sewn as a double spiral, in and back out, so no seam shows; {} short {} to the edge {} {} ends.",
                    if sp == 1 { "the" } else { "each" },
                    if sp == 1 { "top".to_string() } else { format!("of {sp} tops") },
                    c,
                    if c == 1 { "cut" } else { "cuts" },
                    if c == 1 { "gives" } else { "give" },
                    if sp == 1 { "its" } else { "their" }
                ),
            }
        ));
        if info.short_rows > 0 {
            notes.push(if info.short_rows == 1 {
                "Where the rows fan apart (more than 1.25 times the spacing), a short row fills in between, sewn out and back from the row beside it.".to_string()
            } else {
                format!(
                    "Where the rows fan apart (more than 1.25 times the spacing), {} short rows fill in between, each sewn out and back from the row beside it.",
                    info.short_rows
                )
            });
        }
        if obj.get_boolean_param(crate::elements::fill::RELIEF_IGNORE_ABOVE, false) {
            let margin = obj.float_param(crate::elements::fill::RELIEF_IGNORE_MARGIN, 1.0).max(0.0) / px;
            notes.push(if info.ignored > 0.0 {
                format!(
                    "The depth under objects sewn on top (and {margin:.1} mm round them), {:.0}% of the shape, is left out and filled in smoothly from the depth around it, so the rows do not dip where the linework is.",
                    (info.ignored * 100.0).max(1.0)
                )
            } else {
                "The depth under objects on top is to be left out, but nothing sewn after this fill lies over it (borders along the outline are not counted).".into()
            });
        }
        if info.covered < 0.98 {
            warnings.push(format!("The depth image covers only {:.0}% of the shape; where it does not, the rows run on from where it does.", info.covered * 100.0));
        }
    }
}

pub fn explain_design(design: &Design) -> Vec<ObjectReport> {
    // link image-led fills to their images and two-tone satins to their fills, as stitching does
    let attached = crate::prepare::attach_density_images(design);
    let design = attached.as_ref().unwrap_or(design);
    let threshold = design.metadata.satin_threshold_px();
    design
        .objects
        .iter()
        .enumerate()
        .map(|(index, obj)| {
            let mut notes = Vec::new();
            if obj.get_boolean_param("ignore_object", false) || obj.commands.iter().any(|c| c.name == "ignore_object") {
                notes.push("Not stitched (\"Don't stitch\" is on).".into());
                return ObjectReport { id: obj.id.clone(), elements: Vec::new(), notes };
            }
            if obj.get_boolean_param(crate::prepare::LETTERING_PARAM, false) {
                let (title, mut notes, warnings) = match &obj.lettering {
                    Some(l) => (l.notes.first().cloned().unwrap_or_else(|| "Lettering".into()), l.notes.iter().skip(1).cloned().collect(), l.warnings.clone()),
                    None => ("Lettering".to_string(), Vec::new(), vec!["The lettering has not been laid out (no font here).".to_string()]),
                };
                notes.push("The line itself is not sewn: it only places the text, which starts at its start and runs along it.".into());
                let element = ElementReport { kind: ElementKind::Stroke, title, notes, warnings, satin: None };
                let mut object_notes = Vec::new();
                if obj.get_boolean_param("trim_after", false) {
                    object_notes.push("Trims the thread after the lettering (\"Trim after\" is on).".into());
                }
                if obj.get_boolean_param("stop_after", false) {
                    object_notes.push("The machine stops after the lettering.".into());
                }
                return ObjectReport { id: obj.id.clone(), elements: vec![element], notes: object_notes };
            }
            let mut elements = if obj.path.is_empty() {
                Vec::new()
            } else {
                kinds_for_object(obj, threshold)
                    .into_iter()
                    .map(|kind| {
                        let el = Element { index: index as u32, obj, kind, metadata: &design.metadata };
                        match kind {
                            ElementKind::Fill => fill_report(obj, &el, &design.images),
                            ElementKind::Stroke => stroke_report(obj, threshold),
                            ElementKind::Satin | ElementKind::ShapeSatin => satin_report(&el),
                        }
                    })
                    .collect()
            };
            if let Some(w) = crate::prepare::warp_warning(obj) {
                match elements.first_mut() {
                    Some(e) => e.warnings.insert(0, w),
                    None => notes.push(w),
                }
            }
            if obj.get_boolean_param("trim_after", false) {
                notes.push("Trims the thread after this object (\"Trim after\" is on).".into());
            }
            if obj.commands.iter().any(|c| c.name == "trim") {
                notes.push("Trims the thread after this object (a trim command is attached).".into());
            }
            if obj.get_boolean_param("stop_after", false) || obj.commands.iter().any(|c| c.name == "stop") {
                notes.push("The machine stops after this object.".into());
            }
            for (name, what) in [("starting_point", "start point"), ("ending_point", "end point"), ("target_point", "target point")] {
                if obj.commands.iter().any(|c| c.name == name) {
                    notes.push(format!("Has a {what}."));
                }
            }
            ObjectReport { id: obj.id.clone(), elements, notes }
        })
        .collect()
}
