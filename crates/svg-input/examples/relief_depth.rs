//! The depth a relief fill follows, as a picture: `relief_depth design.json [metadata.json] INDEX out.png`
//! (`DEPTH=path.png@ID` as for `review`). Grey: the smoothed depth, stretched to its range;
//! cells left out under objects on top and filled in are tinted red; contours every 1/24 of the range.
use inkstitch_core::design::{Design, Metadata};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut design: Design = serde_json::from_str(&std::fs::read_to_string(&args[0]).expect("design")).expect("design json");
    let rest = if args.len() >= 4 && args[1].ends_with(".json") {
        design.metadata = serde_json::from_str::<Metadata>(&std::fs::read_to_string(&args[1]).expect("meta")).expect("meta json");
        &args[2..]
    } else {
        &args[1..]
    };
    let index: usize = rest[0].parse().expect("object index");
    let out = &rest[1];
    add_depth_image(&mut design);
    let attached = inkstitch_core::prepare::attach_density_images(&design).unwrap_or(design);
    let obj = &attached.objects[index];
    let img = obj.density_image.as_ref().expect("no depth image attached");
    let shape = inkstitch_core::prepare::fill_polygon(&obj.path).expect("a fill");
    let ignore = obj.density_mask.as_deref().and_then(|m| inkstitch_core::prepare::density_mask_geometry(m));
    let params = inkstitch_core::stitches::relief_fill::ReliefParams {
        row_spacing: 0.25 * inkstitch_core::PIXELS_PER_MM,
        stitch_length: 3.0 * inkstitch_core::PIXELS_PER_MM,
        staggers: 4.0,
        running_stitch_length: 1.5 * inkstitch_core::PIXELS_PER_MM,
        running_stitch_tolerance: 0.2,
        smoothing: obj.params.get("relief_smoothing_mm").and_then(|v| v.parse::<f64>().ok()).unwrap_or(1.5) * inkstitch_core::PIXELS_PER_MM,
        keep_edges: obj.params.get("relief_keep_edges").is_some_and(|v| v == "True"),
        skip_last: false,
        starting_point: None,
        ending_point: None,
        underpath: true,
    };
    let g = inkstitch_core::stitches::relief_fill::relief_depth(&shape, img, ignore.as_ref(), &params).expect("depth");
    let (lo, hi) = g.depth.iter().filter(|v| v.is_finite()).fold((f64::MAX, f64::MIN), |a, &v| (a.0.min(v), a.1.max(v)));
    let s = 4u32;
    let mut im = image::RgbImage::from_pixel(g.nx as u32 * s, g.ny as u32 * s, image::Rgb([255, 255, 255]));
    for j in 0..g.ny {
        for i in 0..g.nx {
            let k = j * g.nx + i;
            let v = g.depth[k];
            if !v.is_finite() {
                continue;
            }
            let t = (v - lo) / (hi - lo).max(1e-9);
            let band = (t * 24.0).floor();
            let right = (i + 1 < g.nx).then(|| g.depth[k + 1]).filter(|x| x.is_finite()).map(|x| ((x - lo) / (hi - lo).max(1e-9) * 24.0).floor());
            let down = (j + 1 < g.ny).then(|| g.depth[k + g.nx]).filter(|x| x.is_finite()).map(|x| ((x - lo) / (hi - lo).max(1e-9) * 24.0).floor());
            let edge = right.is_some_and(|b| b != band) || down.is_some_and(|b| b != band);
            let grey = 40.0 + 200.0 * t;
            let c = if edge {
                [20, 20, 20]
            } else if g.ignored[k] {
                [(grey * 0.6 + 100.0).min(255.0) as u8, (grey * 0.6) as u8, (grey * 0.6) as u8]
            } else {
                [grey as u8; 3]
            };
            for dy in 0..s {
                for dx in 0..s {
                    im.put_pixel(i as u32 * s + dx, j as u32 * s + dy, image::Rgb(c));
                }
            }
        }
    }
    im.save(out).expect("png");
}

/// `DEPTH=path.png@ID`, as in `review`.
fn add_depth_image(design: &mut Design) {
    let Ok(spec) = std::env::var("DEPTH") else { return };
    let (path, id) = spec.split_once('@').expect("DEPTH=path.png@image-id");
    let img = image::open(path).expect("depth image").to_rgb8();
    let like = design.images.iter().find(|i| i.id == id).expect("no image with that id").clone();
    let name = std::path::Path::new(path).file_stem().unwrap().to_string_lossy().to_string();
    let (w, h) = (img.width() as usize, img.height() as usize);
    let t = like.transform;
    let s = (like.width as f64 / w as f64, like.height as f64 / h as f64);
    let transform = inkstitch_core::geom::Affine { a: t.a * s.0, b: t.b * s.0, c: t.c * s.1, d: t.d * s.1, e: t.e, f: t.f };
    design.images.push(inkstitch_core::design::RasterImage { id: format!("{id}-depth"), name, hidden: true, width: w, height: h, rgb: std::sync::Arc::new(img.into_raw()), transform });
}
