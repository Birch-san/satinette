//! Dump what the SVG loader makes of a document, as stable JSON.
//!
//! ```text
//! cargo run -p svg-input --example dump -- file.svg            # summary per object + flattened points
//! cargo run -p svg-input --example dump -- --nodes file.svg    # superpath nodes instead of flattened points
//! cargo run -p svg-input --example dump -- --handles file.svg  # superpath nodes with both handles
//! cargo run -p svg-input --example dump -- --brief file.svg    # no geometry
//! ```
//! Coordinates are document pixels, printed with 6 decimals (`--precise`:
//! shortest round-trip representation).

use inkstitch_core::design::{Design, Paint, SourceObject};
use inkstitch_core::params::ParamAccess;
use inkstitch_core::geom::{flatten, Point, SubPath};
use serde_json::{json, Value};

static PRECISE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn pt(p: Point) -> Value {
    if PRECISE.load(std::sync::atomic::Ordering::Relaxed) {
        json!([format!("{}", p.x), format!("{}", p.y)])
    } else {
        json!([format!("{:.6}", p.x), format!("{:.6}", p.y)])
    }
}

fn paint(p: &Option<Paint>) -> Value {
    match p {
        None => Value::Null,
        Some(Paint::Solid(c)) => json!(c.hex()),
        Some(Paint::LinearGradient { start, end, stops, angle_line }) => json!({
            "gradient": {
                "start": pt(*start),
                "end": pt(*end),
                "angle_line": angle_line.map(|l| json!([pt(l[0]), pt(l[1])])),
                "stops": stops.iter().map(|s| json!({"offset": s.offset, "color": s.color.hex(), "opacity": s.opacity})).collect::<Vec<_>>(),
            }
        }),
    }
}

fn geometry(path: &[SubPath], mode: &str) -> Value {
    match mode {
        "brief" => json!(path.iter().map(|sp| sp.nodes.len()).collect::<Vec<_>>()),
        "nodes" => json!(path.iter().map(|sp| sp.nodes.iter().map(|n| pt(n[1])).collect::<Vec<_>>()).collect::<Vec<_>>()),
        "handles" => json!(path.iter().map(|sp| sp.nodes.iter().map(|n| json!([pt(n[0]), pt(n[1]), pt(n[2])])).collect::<Vec<_>>()).collect::<Vec<_>>()),
        _ => json!(flatten(path).iter().map(|pl| pl.iter().map(|p| pt(*p)).collect::<Vec<_>>()).collect::<Vec<_>>()),
    }
}

/// Which elements Ink/Stitch's `node_to_elements` makes of the object (the
/// same rule as `inkstitch_core::elements::elements_for_object`, repeated
/// here so the dump does not depend on the engine's evolving API).
fn kinds(design: &Design, o: &SourceObject) -> Vec<&'static str> {
    let mut out = Vec::new();
    if o.get_boolean_param("ignore_object", false) || o.commands.iter().any(|c| c.name == "ignore_object") || o.path.is_empty() {
        return out;
    }
    if o.fill.is_some() {
        out.push("fill");
    }
    if o.stroke.is_some() {
        let satin = o.get_boolean_param("satin_column", false) && (o.path.len() > 1 || o.stroke_width > design.metadata.satin_threshold_px());
        out.push(if satin { "satin" } else { "stroke" });
    }
    if o.get_boolean_param("stroke_first", false) {
        out.reverse();
    }
    out
}

fn object(design: &Design, o: &SourceObject, mode: &str) -> Value {
    let kinds = kinds(design, o);
    json!({
        "id": o.id,
        "label": o.label,
        "kinds": kinds,
        "fill": paint(&o.fill),
        "stroke": paint(&o.stroke),
        "stroke_width": format!("{:.6}", o.stroke_width),
        "stroke_dashed": o.stroke_dashed,
        "closed": o.path.iter().map(|sp| sp.closed).collect::<Vec<_>>(),
        "params": o.params,
        "commands": o.commands.iter().map(|c| json!({"name": c.name, "target_point": pt(c.target_point)})).collect::<Vec<_>>(),
        "markers": o.markers.iter().map(|m| json!({"kind": m.kind, "has_fill": m.has_fill, "has_stroke": m.has_stroke, "params": m.params, "path": geometry(&m.path, mode)})).collect::<Vec<_>>(),
        "clip": o.clip.as_ref().map(|c| geometry(c, mode)),
        "transform": [o.transform.a, o.transform.b, o.transform.c, o.transform.d, o.transform.e, o.transform.f],
        "path": geometry(&o.path, mode),
    })
}

fn main() -> std::process::ExitCode {
    let mut mode = "flat";
    let mut file = None;
    for a in std::env::args().skip(1) {
        match a.as_str() {
            "--nodes" => mode = "nodes",
            "--handles" => mode = "handles",
            "--brief" => mode = "brief",
            "--precise" => PRECISE.store(true, std::sync::atomic::Ordering::Relaxed),
            _ => file = Some(a),
        }
    }
    let Some(file) = file else {
        eprintln!("usage: dump [--nodes|--handles|--brief] [--precise] FILE.svg");
        return std::process::ExitCode::from(2);
    };
    let path = std::path::Path::new(&file);
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("{file}: {e}");
            return std::process::ExitCode::FAILURE;
        }
    };
    let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let (design, report) = match svg_input::load_svg_with_report(&text, &name) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("{file}: {e}");
            return std::process::ExitCode::FAILURE;
        }
    };
    let out = json!({
        "name": design.name,
        "metadata": {
            "min_stitch_len_mm": design.metadata.min_stitch_len_mm,
            "collapse_len_mm": design.metadata.collapse_len_mm,
            "min_satin_stroke_width_mm": design.metadata.min_satin_stroke_width_mm,
            "rotate_on_export": design.metadata.rotate_on_export,
            "thread_palette": design.metadata.thread_palette,
        },
        "origin": design.origin.map(pt),
        "stop_position": design.stop_position.map(pt),
        "report": {
            "svg_version": report.svg_version,
            "legacy_update_applied": report.legacy_update_applied,
            "warnings": report.warnings,
            "clones": report.clones,
            "empty_paths": report.empty_paths,
            "unpainted": report.unpainted,
            "text_elements": report.text_elements,
            "image_elements": report.image_elements,
        },
        "objects": design.objects.iter().map(|o| object(&design, o, mode)).collect::<Vec<_>>(),
    });
    println!("{}", serde_json::to_string_pretty(&out).unwrap_or_default());
    std::process::ExitCode::SUCCESS
}
