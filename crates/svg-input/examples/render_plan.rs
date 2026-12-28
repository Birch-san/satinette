//! A picture of a design's stitch plan, basting (or with `UNDERLAY=1`, satin underlay) highlighted
//! (`THIN=px` draws the thread that thin and opaque; `ONLY=a,b` draws only those objects):
//! `render_plan design.json [metadata.json] out.png [px_per_mm]`.
//! `design.json` is a `Design` as `probe snapshot` prints it; `metadata.json`
//! (optional) replaces its design settings (the app keeps those per document).
use inkstitch_core::design::{Design, Metadata};
use inkstitch_core::geom::{Point, PIXELS_PER_MM};
use inkstitch_core::plan::Stitch;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut design: Design = serde_json::from_str(&std::fs::read_to_string(&args[0]).expect("design")).expect("design json");
    let (out, rest) = if args.len() >= 3 && args[1].ends_with(".json") {
        design.metadata = serde_json::from_str::<Metadata>(&std::fs::read_to_string(&args[1]).expect("meta")).expect("meta json");
        (&args[2], &args[3..])
    } else {
        (&args[1], &args[2..])
    };
    let scale: f64 = rest.first().and_then(|v| v.parse().ok()).unwrap_or(8.0);
    add_depth_image(&mut design);
    svg_input::lettering::attach(&mut design);
    let (plan, _, prepared) = inkstitch_core::prepare::generate(&design);
    for n in &prepared.design_notes {
        eprintln!("{n}");
    }
    let pts = plan.color_blocks.iter().flat_map(|b| b.stitches.iter().map(|s| s.point()));
    let (lo, hi) = inkstitch_core::geom::bounding_box(pts).expect("stitches");
    let k = scale / PIXELS_PER_MM;
    let margin = 20.0;
    let (w, h) = (((hi.x - lo.x) * k + 2.0 * margin) as u32, ((hi.y - lo.y) * k + 2.0 * margin) as u32);
    let mut img = image::RgbaImage::from_pixel(w, h, image::Rgba([250, 248, 244, 255]));
    let to = |p: Point| ((p.x - lo.x) * k + margin, (p.y - lo.y) * k + margin);
    let mut draw = |a: (f64, f64), e: (f64, f64), col: [f64; 3], r: f64, alpha0: f64| {
        let (x0, x1) = ((a.0.min(e.0) - r - 1.0).floor().max(0.0) as u32, (a.0.max(e.0) + r + 1.0).ceil().min(w as f64 - 1.0) as u32);
        let (y0, y1) = ((a.1.min(e.1) - r - 1.0).floor().max(0.0) as u32, (a.1.max(e.1) + r + 1.0).ceil().min(h as f64 - 1.0) as u32);
        let (dx, dy) = (e.0 - a.0, e.1 - a.1);
        let len2 = dx * dx + dy * dy;
        for y in y0..=y1 {
            for x in x0..=x1 {
                let (qx, qy) = (x as f64 + 0.5, y as f64 + 0.5);
                let t = if len2 > 0.0 { (((qx - a.0) * dx + (qy - a.1) * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
                let d = ((qx - a.0 - t * dx).powi(2) + (qy - a.1 - t * dy).powi(2)).sqrt();
                let alpha = (r + 0.5 - d).clamp(0.0, 1.0) * alpha0;
                if alpha > 0.0 {
                    let p = img.get_pixel_mut(x, y);
                    for i in 0..3 {
                        p.0[i] = (p.0[i] as f64 * (1.0 - alpha) + col[i] * alpha).round() as u8;
                    }
                }
            }
        }
    };
    // THIN=px: draw the thread that thin and opaque, to see the rows; ONLY=a,b: only those objects
    let thin: Option<f64> = std::env::var("THIN").ok().and_then(|v| v.parse().ok());
    let only: Option<Vec<u32>> = std::env::var("ONLY").ok().map(|v| v.split(',').filter_map(|x| x.parse().ok()).collect());
    let r = thin.unwrap_or((0.2 * scale).max(0.5));
    // the design faded, then the basting on top (jumps between basting parts dashed in grey)
    for pass in 0..2 {
        for b in &plan.color_blocks {
            let col = [b.color.r as f64, b.color.g as f64, b.color.b as f64];
            for wnd in b.stitches.windows(2) {
                // UNDERLAY=1: highlight satin underlay instead of basting
                let basting = if std::env::var_os("UNDERLAY").is_some() {
                    use inkstitch_core::plan::Tags;
                    [Tags::SATIN_CENTER_WALK, Tags::SATIN_CONTOUR_UNDERLAY, Tags::SATIN_ZIGZAG_UNDERLAY].iter().any(|t| wnd[1].tags.has(*t) && wnd[0].tags.has(*t))
                } else {
                    wnd[1].source == Stitch::NO_SOURCE
                };
                if only.as_ref().is_some_and(|o| !o.contains(&wnd[1].source)) {
                    continue;
                }
                if (pass == 1) != basting || wnd[1].trim || wnd[0].trim || wnd[1].color_change {
                    continue;
                }
                let (a, e) = (to(wnd[0].point()), to(wnd[1].point()));
                if wnd[1].jump {
                    if pass == 1 {
                        draw(a, e, [150.0, 150.0, 150.0], 0.6, 0.6);
                    }
                    continue;
                }
                if basting {
                    draw(a, e, [220.0, 0.0, 160.0], r * 1.3, 1.0);
                } else {
                    draw(a, e, col, r, if thin.is_some() { 1.0 } else { 0.35 });
                }
            }
        }
    }
    img.save(out).expect("png");
    eprintln!("{} x {} mm", (hi.x - lo.x) / PIXELS_PER_MM, (hi.y - lo.y) / PIXELS_PER_MM);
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
