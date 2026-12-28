//! A design's stitch plan, object by object, for reviewing its settings:
//! `review design.json [metadata.json]` (a `Design` as `probe snapshot`
//! prints it; the metadata replaces its design settings). Per object: how it
//! is sewn and the explanation's notes and warnings, then stitch counts,
//! stitch lengths and jumps; per colour block: stitches and trims.
//! `JUMPS=N` lists object N's jumps and trims; `PARTS=a-b` lists the
//! prepared objects a..b (satin parts, running stitches). `TOPLEN=1` gives each
//! object's fill-top thread (rows and travel) apart from the rest; `TOPDUMP=N`
//! also lists object N's stitches. `DUMPALL=path` writes every needle point
//! there (x y in mm, source, jump, trim, tags; a blank line between colour blocks).
use inkstitch_core::design::{Design, Metadata};
use inkstitch_core::geom::PIXELS_PER_MM;
use inkstitch_core::plan::Stitch;
use std::collections::BTreeMap;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut design: Design = serde_json::from_str(&std::fs::read_to_string(&args[0]).expect("design")).expect("design json");
    if let Some(m) = args.get(1) {
        design.metadata = serde_json::from_str::<Metadata>(&std::fs::read_to_string(m).expect("meta")).expect("meta json");
    }
    add_depth_image(&mut design);
    svg_input::lettering::attach(&mut design);
    let (plan, issues, prepared) = inkstitch_core::prepare::generate(&design);
    for i in &issues {
        println!("ISSUE {i:?}");
    }
    if std::env::var_os("PARTS").is_some() {
        for (k, o) in prepared.design.objects.iter().enumerate() {
            let (lo_k, hi_k): (usize, usize) = std::env::var("PARTS").ok().and_then(|v| { let mut it = v.split('-').filter_map(|x| x.parse().ok()); Some((it.next()?, it.next()?)) }).unwrap_or((10, 45));
            if k >= lo_k && k < hi_k { let v = o.params.get("_satin_part").cloned().unwrap_or_else(|| format!("- {:?} {:?} dashed={} len_nodes={}", o.fill.is_some(), o.stroke.is_some(), o.stroke_dashed, o.path.iter().map(|s| s.nodes.len()).sum::<usize>()));
                let a = o.path.first().and_then(|sp| sp.nodes.first()).map(|n| n[1]).unwrap_or_default();
                println!("PART {k} {v} at ({:.1},{:.1}) {}", a.x / PIXELS_PER_MM, a.y / PIXELS_PER_MM, o.label.clone().unwrap_or_default());
            }
        }
    }
    for n in &prepared.design_notes {
        println!("DESIGN {n}");
    }
    let reports = inkstitch_core::elements::explain::explain_design(&design);
    // per object: stitches, lengths
    #[derive(Default)]
    struct S {
        n: usize,
        short: usize,
        tiny: usize,
        long: usize,
        total: f64,
        jumps: usize,
        trims: usize,
    }
    let mut per: BTreeMap<u32, S> = BTreeMap::new();
    for b in &plan.color_blocks {
        for w in b.stitches.windows(2) {
            let s = per.entry(w[1].source).or_default();
            if w[1].trim {
                s.trims += 1;
            }
            if w[1].jump {
                s.jumps += 1;
                continue;
            }
            if w[1].trim || w[1].color_change || w[1].stop {
                continue;
            }
            let l = w[0].point().distance(w[1].point()) / PIXELS_PER_MM;
            if l <= 0.0 {
                continue;
            }
            s.n += 1;
            s.total += l;
            if l < 1.0 {
                s.short += 1;
            }
            if l < 0.5 {
                s.tiny += 1;
            }
            if l > 7.0 {
                s.long += 1;
            }
        }
    }
    if std::env::var_os("TOPLEN").is_some() {
        use inkstitch_core::plan::Tags;
        let mut by: BTreeMap<u32, (f64, f64)> = BTreeMap::new();
        for b in &plan.color_blocks {
            for w in b.stitches.windows(2) {
                if w[1].jump || w[1].trim || w[0].source != w[1].source { continue; }
                let l = w[0].point().distance(w[1].point()) / PIXELS_PER_MM;
                let e = by.entry(w[1].source).or_default();
                if w[1].tags.has(Tags::AUTO_FILL_TOP) && w[0].tags.has(Tags::AUTO_FILL_TOP) { e.0 += l } else { e.1 += l }
            }
        }
        for (k, (t, o)) in by { println!("TOPLEN {k} top {t:.0} mm, other {o:.0} mm"); }
        if let Ok(w) = std::env::var("TOPDUMP") {
            let w: u32 = w.parse().unwrap_or(0);
            for b in &plan.color_blocks {
                for s in &b.stitches {
                    if s.source == w { println!("TS {:.3} {:.3} {} {}", s.x / PIXELS_PER_MM, s.y / PIXELS_PER_MM, s.tags.has(Tags::AUTO_FILL_TOP) as u8, s.tags.0); }
                }
            }
        }
    }
    if let Ok(path) = std::env::var("DUMPALL") {
        // every needle point: x y (mm) source jump trim tags, one block after another (a blank line between)
        let mut out = String::new();
        for b in &plan.color_blocks {
            for s in &b.stitches {
                out.push_str(&format!("{:.4} {:.4} {} {} {} {}\n", s.x / PIXELS_PER_MM, s.y / PIXELS_PER_MM, s.source, s.jump as u8, s.trim as u8, s.tags.0));
            }
            out.push('\n');
        }
        std::fs::write(path, out).expect("DUMPALL");
    }
    if let Ok(which) = std::env::var("JUMPS") {
        let which: u32 = which.parse().unwrap_or(0);
        for b in &plan.color_blocks {
            for w in b.stitches.windows(2) {
                if w[1].source == which && (w[1].jump || w[1].trim) {
                    println!(
                        "{} ({:.1},{:.1}) -> ({:.1},{:.1}) {:.1} mm",
                        if w[1].trim { "TRIM" } else { "JUMP" },
                        w[0].x / PIXELS_PER_MM,
                        w[0].y / PIXELS_PER_MM,
                        w[1].x / PIXELS_PER_MM,
                        w[1].y / PIXELS_PER_MM,
                        w[0].point().distance(w[1].point()) / PIXELS_PER_MM
                    );
                }
            }
        }
    }
    for (i, obj) in design.objects.iter().enumerate() {
        println!("\n== object {i} ({}) {}", obj.id, obj.label.clone().unwrap_or_default());
        if let Some(r) = reports.iter().find(|r| r.id == obj.id) {
            for e in &r.elements {
                println!("  [{}]", e.title);
                for n in &e.notes {
                    println!("    - {n}");
                }
                for w in &e.warnings {
                    println!("    ! {w}");
                }
            }
            for n in &r.notes {
                println!("  - {n}");
            }
        }
        for n in prepared.notes.get(&i).into_iter().flatten() {
            println!("  * {n}");
        }
        if let Some(s) = per.get(&(i as u32)) {
            println!(
                "  stitches {}, mean {:.2} mm, under 1 mm {} ({}%), under 0.5 mm {}, over 7 mm {}, jumps {}, trims {}",
                s.n,
                s.total / s.n.max(1) as f64,
                s.short,
                100 * s.short / s.n.max(1),
                s.tiny,
                s.long,
                s.jumps,
                s.trims
            );
        }
    }
    if let Some(s) = per.get(&Stitch::NO_SOURCE) {
        println!("\n== basting: stitches {}, mean {:.2} mm, trims {}", s.n, s.total / s.n.max(1) as f64, s.trims);
    }
    println!();
    for (k, b) in plan.color_blocks.iter().enumerate() {
        println!("block {k} {} stitches {} trims {}", b.color.hex(), b.stitches.len(), b.num_trims());
    }
}

/// `DEPTH=path.png@ID`: add the PNG as an image layer named after its file, placed like image `ID`
/// (a depth map made for the artwork's reference picture, which a snapshot has no pixels for).
fn add_depth_image(design: &mut inkstitch_core::design::Design) {
    let Ok(spec) = std::env::var("DEPTH") else { return };
    let (path, id) = spec.split_once('@').expect("DEPTH=path.png@image-id");
    let img = image::open(path).expect("depth image").to_rgb8();
    let like = design.images.iter().find(|i| i.id == id).expect("no image with that id").clone();
    let name = std::path::Path::new(path).file_stem().unwrap().to_string_lossy().to_string();
    let (w, h) = (img.width() as usize, img.height() as usize);
    let t = like.transform;
    // keep the placement when the sizes differ
    let s = (like.width as f64 / w as f64, like.height as f64 / h as f64);
    let transform = inkstitch_core::geom::Affine { a: t.a * s.0, b: t.b * s.0, c: t.c * s.1, d: t.d * s.1, e: t.e, f: t.f };
    design.images.push(inkstitch_core::design::RasterImage { id: format!("{id}-depth"), name, hidden: true, width: w, height: h, rgb: std::sync::Arc::new(img.into_raw()), transform });
}
