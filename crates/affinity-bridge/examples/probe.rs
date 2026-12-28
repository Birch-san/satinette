//! Diagnostic tool for the live connection to Affinity.
//!
//!   cargo run -p affinity-bridge --example probe -- tools
//!   cargo run -p affinity-bridge --example probe -- call list_sdk_documentation '{}'
//!   cargo run -p affinity-bridge --example probe -- js path/to/script.js     (raw script, raw output)
//!   cargo run -p affinity-bridge --example probe -- poll
//!   cargo run -p affinity-bridge --example probe -- snapshot                 (Design as JSON)

use affinity_bridge::Affinity;
use std::time::Duration;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let affinity = match Affinity::connect() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    };
    let result: Result<(), Box<dyn std::error::Error>> = (|| {
        match args.first().map(String::as_str) {
            Some("tools") => {
                for t in affinity.list_tools()? {
                    println!("{}", serde_json::to_string_pretty(&t)?);
                }
            }
            Some("call") => {
                let name = args.get(1).ok_or("tool name")?;
                let a: serde_json::Value = serde_json::from_str(args.get(2).map(String::as_str).unwrap_or("{}"))?;
                let (text, is_error) = affinity.call_tool(name, a)?;
                println!("{text}");
                if is_error {
                    eprintln!("(tool reported an error)");
                }
            }
            Some("js") => {
                let script = std::fs::read_to_string(args.get(1).ok_or("script path")?)?;
                let (text, is_error) = affinity.run_raw(&script, Duration::from_secs(60))?;
                println!("{text}");
                if is_error {
                    eprintln!("(tool reported an error)");
                }
            }
            Some("set") => {
                // set ID KEY [VALUE]   (no VALUE clears the tag)
                let id = args.get(1).ok_or("object id")?.clone();
                let key = args.get(2).ok_or("key")?.clone();
                affinity.set_params(&[id], &[(key, args.get(3).cloned())])?;
            }
            Some("select") => affinity.select(&args[1..])?,
            Some("poll") => println!("{:#?}", affinity.poll()?),
            Some("images") => {
                // images [OUT.png [full]]: list image layers; save the first one's pixels as read
                let snap = affinity.snapshot()?;
                for img in &snap.design.images {
                    println!("{} {:?} hidden={} {}x{} {:?}", img.id, img.name, img.hidden, img.width, img.height, img.transform);
                }
                if let (Some(out), Some(first)) = (args.get(1), snap.design.images.first()) {
                    let mut img = first.clone();
                    let t0 = std::time::Instant::now();
                    // the area of the first object, as a fill using the image would ask for
                    // images OUT.png full: the whole image
                    let area = if args.get(2).map(String::as_str) == Some("full") { None } else { snap.design.objects.first().map(|o| {
                        let pts: Vec<_> = o.path.iter().flat_map(|sp| sp.nodes.iter().flat_map(|n| n.iter().copied())).collect();
                        [pts.iter().map(|p| p.x).fold(f64::INFINITY, f64::min), pts.iter().map(|p| p.y).fold(f64::INFINITY, f64::min), pts.iter().map(|p| p.x).fold(f64::NEG_INFINITY, f64::max), pts.iter().map(|p| p.y).fold(f64::NEG_INFINITY, f64::max)]
                    }) };
                    affinity.load_image_pixels(&mut img, area)?;
                    println!("read {}x{} in {:?}; pixel to document: {:?}", img.width, img.height, t0.elapsed(), img.transform);
                    image::save_buffer(out, &img.rgb, img.width as u32, img.height as u32, image::ExtendedColorType::Rgb8)?;
                }
            }
            Some("snapshot") => {
                let snap = affinity.snapshot()?;
                eprintln!("selection: {:?}\nhidden: {:?}\nwarnings: {:?}", snap.selection, snap.hidden, snap.warnings);
                println!("{}", serde_json::to_string_pretty(&snap.design)?);
            }
            Some("plan") => {
                // the live document's stitch plan, as the app would make it: summary, issues, report warnings
                let snap = affinity.snapshot()?;
                let d = &snap.design;
                let (plan, issues) = inkstitch_core::generate_stitch_plan(d);
                let px = inkstitch_core::PIXELS_PER_MM;
                let (mut n, mut jumps, mut trims, mut short, mut long) = (0, Vec::new(), 0, 0, 0);
                for b in &plan.color_blocks {
                    let short_here = b.stitches.windows(2).filter(|w| !w[1].jump && { let l = (w[1].point() - w[0].point()).length() / px; l > 0.0 && l < 0.3 }).count();
                    println!("block {} {} stitches, {} under 0.3 mm", b.color.hex(), b.stitches.len(), short_here);
                    let mut prev: Option<inkstitch_core::geom::Point> = None;
                    for st in &b.stitches {
                        if st.trim { trims += 1; }
                        if st.jump {
                            if let Some(p) = prev { jumps.push(((st.point() - p).length() / px * 10.0).round() / 10.0); }
                        } else {
                            n += 1;
                            if let Some(p) = prev {
                                let l = (st.point() - p).length() / px;
                                if l > 0.0 && l < 0.3 { short += 1; }
                                if l > 7.0 { long += 1; }
                            }
                        }
                        prev = Some(st.point());
                    }
                }
                let pts: Vec<_> = plan.color_blocks.iter().flat_map(|b| b.stitches.iter().map(|s| s.point())).collect();
                let (x0, x1) = pts.iter().fold((f64::MAX, f64::MIN), |a, p| (a.0.min(p.x), a.1.max(p.x)));
                let (y0, y1) = pts.iter().fold((f64::MAX, f64::MIN), |a, p| (a.0.min(p.y), a.1.max(p.y)));
                println!("size {:.2} x {:.2} mm", (x1 - x0) / px, (y1 - y0) / px);
                println!("stitches {n}, trims {trims}, jumps (mm) {jumps:?}, stitches under 0.3 mm {short}, over 7 mm {long}");
                for i in &issues { println!("issue: {i:?}"); }
                for r in inkstitch_core::elements::explain::explain_design(d) {
                    for e in &r.elements {
                        for w in &e.warnings { println!("warning {}: {w}", r.id); }
                        for note in e.notes.iter().filter(|t| t.contains("image") || t.contains("Two threads") || t.contains("pressure") || t.contains("caps")) { println!("note {}: {note}", r.id); }
                    }
                }
            }
            _ => return Err("usage: probe <tools|call NAME JSON|js FILE|poll|snapshot|plan|images [OUT.png [full]]>".into()),
        }
        Ok(())
    })();
    if let Err(e) = result {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
