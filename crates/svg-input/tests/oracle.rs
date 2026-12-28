//! Regression tests against Ink/Stitch v3.3.0 itself.
//!
//! Each fixture SVG was run through the real Ink/Stitch
//! (`inkstitch --extension=output --format=csv`); the `*.oracle.csv` files
//! keep the stitch (`*`) and thread (`$`) rows of its output. The geometry
//! fixtures use `stroke_method="manual_stitch"`, for which Ink/Stitch emits
//! exactly the nodes of the transformed path, so the comparison checks
//! traversal, style resolution, shape → path conversion, arcs and the whole
//! transform chain down to floating point noise.

use inkstitch_core::design::{Design, Paint};
use inkstitch_core::geom::{Point, PIXELS_PER_MM};

fn fixture(name: &str) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn load(name: &str) -> Design {
    svg_input::load_svg(&fixture(&format!("{name}.svg")), name).expect("fixture loads")
}

fn csv_rows(name: &str) -> Vec<Vec<String>> {
    fixture(&format!("{name}.oracle.csv"))
        .lines()
        .map(|l| l.split("\",\"").map(|f| f.trim_matches('"').to_string()).collect())
        .collect()
}

fn oracle_stitches(name: &str) -> Vec<Point> {
    csv_rows(name).iter().filter(|r| r[0] == "*" && r[2] == "STITCH").map(|r| Point::new(r[3].parse().unwrap(), r[4].parse().unwrap())).collect()
}

fn oracle_threads(name: &str) -> Vec<String> {
    csv_rows(name).iter().filter(|r| r[0] == "$").map(|r| r[2].clone()).collect()
}

fn collapse(points: Vec<Point>) -> Vec<Point> {
    let mut out: Vec<Point> = Vec::new();
    for p in points {
        if out.last().is_some_and(|l| (l.x - p.x).abs() < 1e-7 && (l.y - p.y).abs() < 1e-7) {
            continue;
        }
        out.push(p);
    }
    out
}

/// What Ink/Stitch stitches for a document made of manual-stitch strokes, in
/// its CSV frame (1/10 mm, relative to the `origin` command or else the
/// centre of the bounding box).
fn manual_stitches(design: &Design) -> Vec<Point> {
    let scale = 10.0 / PIXELS_PER_MM;
    let mut pts = Vec::new();
    for o in &design.objects {
        if o.stroke.is_none() {
            continue;
        }
        for sp in &o.path {
            if sp.nodes.len() > 1 {
                pts.extend(sp.nodes.iter().map(|n| n[1] * scale));
            }
        }
    }
    let centre = match design.origin {
        Some(o) => o * scale,
        None => {
            let (lo, hi) = inkstitch_core::geom::bounding_box(pts.iter().copied()).expect("has points");
            (lo + hi) * 0.5
        }
    };
    collapse(pts.into_iter().map(|p| p - centre).collect())
}

fn assert_geometry(name: &str) {
    let ours = manual_stitches(&load(name));
    let theirs = collapse(oracle_stitches(name));
    assert_eq!(ours.len(), theirs.len(), "{name}: number of path nodes");
    for (i, (a, b)) in ours.iter().zip(&theirs).enumerate() {
        assert!((a.x - b.x).abs() < 1e-8 && (a.y - b.y).abs() < 1e-8, "{name}: node {i}: ours {a:?} oracle {b:?}");
    }
}

#[test]
fn transforms_match_oracle() {
    // nested matrix/rotate/scale/skew chains with many digits (exercising
    // inkex's 6-significant-digit transform strings), viewBox in mm with an
    // offset origin, <a>, <switch> and nested <svg> parents
    assert_geometry("a_transforms");
}

#[test]
fn shapes_and_path_data_match_oracle() {
    // rect (plain, rounded, units), circle, ellipse, line, polyline, polygon,
    // arcs with all flag combinations, S/T shorthands after unrelated
    // commands, drawing after Z, closing-line snapping
    assert_geometry("b_shapes");
}

#[test]
fn style_cascade_and_visibility_match_oracle() {
    let design = load("c_style");
    assert_geometry("c_style");
    let ids: Vec<&str> = design.objects.iter().map(|o| o.id.as_str()).collect();
    // which of the test elements are embroidered at all
    assert_eq!(ids, ["s1", "s2", "s3", "byid", "s10", "s14", "s16", "s19", "s20", "s21", "s24", "s27", "s28", "s30", "s31", "s32"]);
}

#[test]
fn commands_match_oracle() {
    // origin command under nested transforms (same code path as a command's
    // target point), ignore_object command, ignore_layer inside and outside
    // of a layer, connectors
    let design = load("d_commands");
    assert!(design.origin.is_some());
    assert_geometry("d_commands");
    let ids: Vec<&str> = design.objects.iter().map(|o| o.id.as_str()).collect();
    assert_eq!(ids, ["p1", "p4", "p5"]);
}

#[test]
fn clones_match_oracle() {
    let design = load("e_clones");
    assert_geometry("e_clones");
    let ids: Vec<&str> = design.objects.iter().map(|o| o.id.as_str()).collect();
    // resolved clones get the source id with "-1" appended, like inkex does
    assert_eq!(ids, ["src", "src-1", "g1", "g2", "g1-1", "g2-1", "g1-1", "g2-1", "g1-1", "g1-1"]);
}

fn collapse_colors(colors: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for c in colors {
        if out.last() != Some(&c) {
            out.push(c);
        }
    }
    out
}

#[test]
fn stroke_colours_match_oracle() {
    let design = load("f_colors");
    let ours = collapse_colors(design.objects.iter().filter_map(|o| o.stroke.as_ref().map(|p| p.color().hex())).collect());
    assert_eq!(ours, oracle_threads("f_colors"));
}

#[test]
fn fill_presence_and_colours_match_oracle() {
    let design = load("g_fills");
    let mut ours = Vec::new();
    for o in &design.objects {
        if let Some(f) = &o.fill {
            ours.push(f.color().hex());
        }
        if let Some(s) = &o.stroke {
            ours.push(s.color().hex());
        }
    }
    assert_eq!(collapse_colors(ours), oracle_threads("g_fills"));
    let filled: Vec<&str> = design.objects.iter().filter(|o| o.fill.is_some()).map(|o| o.id.as_str()).collect();
    assert_eq!(filled, ["f_b", "f_c", "f_d", "f_e", "f_f", "f_g", "f_h", "f_j", "f_m", "f_n", "f_o", "f_p", "f_q", "f_r", "f_t"]);
    let gradient = design.objects.iter().find(|o| o.id == "f_m").unwrap();
    assert!(matches!(&gradient.fill, Some(Paint::LinearGradient { stops, .. }) if stops.len() == 2));
}

#[test]
fn stroke_widths_match_oracle() {
    // widths measured from the oracle's zig-zag output (1/10 mm)
    let design = load("h_widths");
    let expected = [15.000002, 18.897640, 12.500001, 20.000002, 5.000001, 13.333335, 15.481329];
    assert_eq!(design.objects.len(), expected.len());
    for (o, e) in design.objects.iter().zip(expected) {
        let w = o.stroke_width * 10.0 / PIXELS_PER_MM;
        assert!((w - e).abs() < 2e-6, "{}: {w} vs {e}", o.id);
    }
}

/// Oracle stitches per colour block, in document pixels (the fixtures put
/// an `origin` command at 0,0).
fn oracle_blocks_px(name: &str) -> Vec<Vec<Point>> {
    let mut blocks: Vec<Vec<Point>> = vec![Vec::new()];
    for r in csv_rows(name).iter().filter(|r| r[0] == "*") {
        if r[2].starts_with("COLOR") || r[2] == "END" {
            blocks.push(Vec::new());
        } else if r[2] == "STITCH" {
            blocks.last_mut().unwrap().push(Point::new(r[3].parse().unwrap(), r[4].parse().unwrap()) * (PIXELS_PER_MM / 10.0));
        }
    }
    blocks.retain(|b| !b.is_empty());
    blocks
}

fn dist_to_outline(p: Point, outline: &[inkstitch_core::geom::SubPath]) -> f64 {
    fn dist_to_segment(p: Point, a: Point, b: Point) -> f64 {
        let d = b - a;
        let l = d.dot(d);
        let t = if l == 0.0 { 0.0 } else { ((p - a).dot(d) / l).clamp(0.0, 1.0) };
        p.distance(a + d * t)
    }
    inkstitch_core::geom::flatten(outline).iter().flat_map(|r| r.windows(2).map(|w| dist_to_segment(p, w[0], w[1])).collect::<Vec<_>>()).fold(f64::INFINITY, f64::min)
}

#[test]
fn clip_outlines_match_oracle() {
    // The oracle's clipped manual stitches must start and end on our clip
    // outline (or at an end of the path itself).
    let design = load("i_clip");
    let blocks = oracle_blocks_px("i_clip");
    assert_eq!(blocks.len(), design.objects.len());
    let mut clipped = 0;
    for (o, block) in design.objects.iter().zip(&blocks) {
        let Some(clip) = &o.clip else { continue };
        clipped += 1;
        let ends = [o.path[0].nodes[0][1], o.path[0].nodes.last().unwrap()[1]];
        for p in block {
            let d = dist_to_outline(*p, clip).min(p.distance(ends[0])).min(p.distance(ends[1]));
            // 1e-4: the oracle transforms true arcs where we transform their cubic approximation
            assert!(d < 1e-4, "{}: oracle stitch {p:?} is {d} px away from our clip outline", o.id);
        }
    }
    assert_eq!(clipped, 4);
    // nested clips (own clip inside a clipped group) are intersected
    assert!(design.objects.iter().find(|o| o.id == "k4").unwrap().clip.as_ref().unwrap().iter().all(|sp| sp.closed));
    // marker paths are not embroidered themselves but attached to their siblings
    let m1 = design.objects.last().unwrap();
    assert_eq!(m1.id, "m1");
    assert_eq!(m1.markers.len(), 2);
    assert_eq!(m1.markers[0].kind, "anchor-line");
    assert_eq!(m1.markers[1].kind, "guide-line");
}

#[test]
fn clip_path_with_several_children_matches_oracle() {
    // A clipPath with a circle and a path starting with a relative `m`:
    // inkex positions the second child relative to the end of the first, and
    // Ink/Stitch clips accordingly. Thirty scan lines probe the clip region.
    let design = load("j_clipscan");
    let mut n = 0;
    for block in oracle_blocks_px("j_clipscan") {
        for p in block {
            let d = dist_to_outline(p, design.objects[0].clip.as_ref().unwrap());
            assert!(d < 1e-9, "oracle stitch {p:?} is {d} px away from our clip outline");
            n += 1;
        }
    }
    assert_eq!(n, 28);
}
