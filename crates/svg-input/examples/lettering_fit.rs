//! Which fonts fit a text into a hoop: `lettering_fit "text" [hoop_mm] [out.html]`.
//!
//! For each installed font, the text is broken into 1–8 lines (the breaks that
//! keep the longest line shortest), centred, and the layout that allows the
//! largest letters inside the hoop (less a 5 mm margin on each side, within
//! the font's size range) is stitched. Prints a table; with `out.html`, also
//! writes a page with a picture of each layout's stitches.
use inkstitch_core::design::{Color, Design, Paint, SourceObject};
use inkstitch_core::geom::{Point, SubPath, PIXELS_PER_MM};
use std::fmt::Write as _;


fn lettering_object(font: &str, text: &str, scale: f64) -> SourceObject {
    let a = Point::new(-500.0, 0.0);
    let b = Point::new(500.0, 0.0);
    let mut obj = SourceObject {
        id: "t".into(),
        path: vec![SubPath { nodes: vec![[a, a, a], [b, b, b]], closed: false, closed_absolute: false }],
        stroke: Some(Paint::Solid(Color::new(40, 40, 40))),
        stroke_width: 1.0,
        ..Default::default()
    };
    let scale = format!("{scale:.2}");
    for (k, v) in [
        ("lettering", "True"),
        ("lettering_text", text),
        ("lettering_font", font),
        ("lettering_scale", scale.as_str()),
        ("lettering_align", "center"),
        ("lettering_back_and_forth", "True"),
        ("lettering_colors", "font"),
        ("lettering_trim", "off"),
    ] {
        obj.params.insert(k.into(), v.into());
    }
    obj
}

/// The laid-out glyphs' outline size (mm) and the warnings.
fn measure(font: &str, text: &str, scale: f64) -> Option<(f64, f64, Vec<String>)> {
    let mut design = Design { objects: vec![lettering_object(font, text, scale)], ..Default::default() };
    svg_input::lettering::attach(&mut design);
    let l = design.objects[0].lettering.as_deref()?;
    let pts = l.objects.iter().flat_map(|o| o.path.iter().flat_map(|sp| sp.nodes.iter().map(|n| n[1])));
    let (lo, hi) = inkstitch_core::geom::bounding_box(pts)?;
    Some(((hi.x - lo.x) / PIXELS_PER_MM, (hi.y - lo.y) / PIXELS_PER_MM, l.warnings.clone()))
}

/// Break words into `k` lines keeping the widest line narrowest.
fn best_breaks(words: &[&str], k: usize, width: &dyn Fn(usize, usize) -> f64) -> Option<(f64, Vec<usize>)> {
    let n = words.len();
    if k > n {
        return None;
    }
    // best[j][i]: (max width, previous break) for the first i words in j lines
    let mut best = vec![vec![(f64::INFINITY, 0usize); n + 1]; k + 1];
    best[0][0] = (0.0, 0);
    for j in 1..=k {
        for i in j..=n {
            for p in (j - 1)..i {
                let w = best[j - 1][p].0.max(width(p, i));
                if w < best[j][i].0 {
                    best[j][i] = (w, p);
                }
            }
        }
    }
    let mut cuts = Vec::new();
    let mut i = n;
    for j in (1..=k).rev() {
        cuts.push(i);
        i = best[j][i].1;
    }
    cuts.reverse();
    Some((best[k][n].0, cuts))
}

struct Fit {
    name: String,
    id: String,
    scale: f64,
    height_mm: f64,
    size: (f64, f64),
    lines: usize,
    jumps: usize,
    long_jumps: usize,
    trims: usize,
    colours: usize,
    svg: String,
    warnings: Vec<String>,
}

/// A picture of the stitches on the hoop (`px` square), as a PNG data URI,
/// and the stitches' size in mm.
fn stitch_png(plan: &inkstitch_core::plan::StitchPlan, hoop: f64, px: u32) -> (String, (f64, f64)) {
    use base64::Engine as _;
    let all = plan.color_blocks.iter().flat_map(|b| b.stitches.iter());
    let (lo, hi) = inkstitch_core::geom::bounding_box(all.map(|s| s.point())).unwrap_or_default();
    let c = Point::new((lo.x + hi.x) / 2.0, (lo.y + hi.y) / 2.0);
    let k = px as f64 / (hoop * PIXELS_PER_MM);
    let mut img = image::RgbaImage::from_pixel(px, px, image::Rgba([244, 239, 230, 255]));
    // thread about 0.4 mm wide
    let r = (0.2 * PIXELS_PER_MM * k).max(0.45);
    let to = |p: Point| ((p.x - c.x) * k + px as f64 / 2.0, (p.y - c.y) * k + px as f64 / 2.0);
    for b in &plan.color_blocks {
        let col = [b.color.r as f64, b.color.g as f64, b.color.b as f64];
        for w in b.stitches.windows(2) {
            if w[1].jump || w[1].trim || w[1].stop || w[1].color_change || w[0].trim || w[0].color_change {
                continue;
            }
            let (a, e) = (to(w[0].point()), to(w[1].point()));
            let (x0, x1) = ((a.0.min(e.0) - r - 1.0).floor().max(0.0) as u32, (a.0.max(e.0) + r + 1.0).ceil().min(px as f64 - 1.0) as u32);
            let (y0, y1) = ((a.1.min(e.1) - r - 1.0).floor().max(0.0) as u32, (a.1.max(e.1) + r + 1.0).ceil().min(px as f64 - 1.0) as u32);
            let (dx, dy) = (e.0 - a.0, e.1 - a.1);
            let len2 = dx * dx + dy * dy;
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let (qx, qy) = (x as f64 + 0.5, y as f64 + 0.5);
                    let t = if len2 > 0.0 { (((qx - a.0) * dx + (qy - a.1) * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
                    let d = ((qx - a.0 - t * dx).powi(2) + (qy - a.1 - t * dy).powi(2)).sqrt();
                    let alpha = (r + 0.5 - d).clamp(0.0, 1.0) * 0.85;
                    if alpha > 0.0 {
                        let p = img.get_pixel_mut(x, y);
                        for i in 0..3 {
                            p.0[i] = (p.0[i] as f64 * (1.0 - alpha) + col[i] * alpha).round() as u8;
                        }
                    }
                }
            }
        }
    }
    let mut bytes = Vec::new();
    image::DynamicImage::ImageRgba8(img).write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).expect("png");
    (format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes)), ((hi.x - lo.x) / PIXELS_PER_MM, (hi.y - lo.y) / PIXELS_PER_MM))
}

fn main() {
    let mut args = std::env::args().skip(1);
    let text = args.next().expect("text");
    let hoop: f64 = args.next().and_then(|v| v.parse().ok()).unwrap_or(140.0);
    let out = args.next();
    let room = hoop - 10.0;
    let words: Vec<&str> = text.split_whitespace().collect();
    let mut fits: Vec<Fit> = Vec::new();
    let mut misses: Vec<(String, String)> = Vec::new();
    for font in svg_input::lettering::font_list().iter() {
        let lo = font.min_scale.min(font.max_scale) * 100.0;
        let hi = font.max_scale.max(font.min_scale) * 100.0;
        // widths of each run of words, at the smallest size
        let n = words.len();
        let mut widths = vec![vec![f64::INFINITY; n + 1]; n + 1];
        let mut warnings = Vec::new();
        let mut ok = true;
        for p in 0..n {
            for i in (p + 1)..=n {
                match measure(&font.id, &words[p..i].join(" "), lo) {
                    Some((w, _, warn)) => {
                        widths[p][i] = w;
                        for x in warn {
                            if !warnings.contains(&x) {
                                warnings.push(x);
                            }
                        }
                    }
                    None => ok = false,
                }
            }
        }
        if !ok {
            misses.push((font.name.clone(), "nothing to sew (cross-stitch or empty)".into()));
            continue;
        }
        // the layout allowing the largest letters
        let mut best: Option<(f64, String, usize)> = None;
        for k in 1..=8 {
            let Some((_, cuts)) = best_breaks(&words, k, &|p, i| widths[p][i]) else { break };
            let mut start = 0;
            let lines: Vec<String> = cuts.iter().map(|&c| { let l = words[start..c].join(" "); start = c; l }).collect();
            let joined = lines.join("\n");
            let Some((w, h, _)) = measure(&font.id, &joined, lo) else { continue };
            let s = (lo * (room / w).min(room / h)).min(hi);
            if best.as_ref().is_none_or(|(b, _, _)| s > *b + 0.5) {
                best = Some((s, joined, k));
            }
        }
        let Some((scale, joined, lines)) = best else { continue };
        if scale < lo {
            misses.push((font.name.clone(), format!("needs {:.0}% (smallest allowed {lo:.0}%)", scale.floor())));
            continue;
        }
        let scale = scale.floor();
        let mut design = Design { objects: vec![lettering_object(&font.id, &joined, scale)], ..Default::default() };
        svg_input::lettering::attach(&mut design);
        let (plan, _, _) = inkstitch_core::prepare::generate(&design);
        if plan.color_blocks.iter().all(|b| b.stitches.is_empty()) {
            misses.push((font.name.clone(), "nothing to sew".into()));
            continue;
        }
        let (mut jumps, mut long_jumps, mut trims) = (0, 0, 0);
        for b in &plan.color_blocks {
            trims += b.num_trims();
            for w in b.stitches.windows(2) {
                if w[1].jump {
                    jumps += 1;
                    if w[0].point().distance(w[1].point()) > 3.0 * PIXELS_PER_MM {
                        long_jumps += 1;
                    }
                }
            }
        }
        let (svg, size) = stitch_png(&plan, hoop, 420);
        if let Some(w) = warnings.iter().find(|w| w.contains(" has no ")) {
            misses.push((font.name.clone(), w.clone()));
            continue;
        }
        // letters that come out as nothing here (cross-stitch glyphs)
        let outline = measure(&font.id, &joined, scale).map(|(w, h, _)| (w, h)).unwrap_or(size);
        if size.0 < 0.6 * outline.0 || size.1 < 0.6 * outline.1 {
            misses.push((font.name.clone(), "most letters are not sewn here (cross-stitch letters)".into()));
            continue;
        }
        fits.push(Fit {
            name: font.name.clone(),
            id: font.id.clone(),
            scale,
            height_mm: font.size * scale / 100.0,
            size,
            lines,
            jumps,
            long_jumps,
            trims,
            colours: plan.color_blocks.len(),
            svg,
            warnings,
        });
    }
    fits.sort_by(|a, b| (a.long_jumps + a.trims, a.name.to_lowercase()).partial_cmp(&(b.long_jumps + b.trims, b.name.to_lowercase())).unwrap());
    println!("font\tid\tscale\tletter_mm\tlines\tsize_mm\tjumps>3mm\tjumps\ttrims\tcolours\twarnings");
    for f in &fits {
        println!(
            "{}\t{}\t{:.0}%\t{:.1}\t{}\t{:.0}x{:.0}\t{}\t{}\t{}\t{}\t{}",
            f.name, f.id, f.scale, f.height_mm, f.lines, f.size.0, f.size.1, f.long_jumps, f.jumps, f.trims, f.colours, f.warnings.join(" ")
        );
    }
    println!("-- does not fit:");
    for (n, why) in &misses {
        println!("{n}\t{why}");
    }
    if let Some(out) = out {
        let mut html = String::from(
            r#"<!DOCTYPE html><html><head><meta charset="utf-8"><title>Fonts that fit</title><style>
body{font:14px -apple-system,sans-serif;margin:16px;background:#fff;color:#222}
.grid{display:flex;flex-wrap:wrap;gap:14px}.card{width:300px}.card h3{margin:6px 0 2px;font-size:15px}
.meta{color:#555;font-size:12px}.warn{color:#b35c00;font-size:12px}img{display:block;border-radius:6px}
</style></head><body>"#,
        );
        let _ = write!(
            html,
            "<h2>{} fonts that fit a {hoop:.0} × {hoop:.0} mm hoop</h2><p class=meta>“{}” — each at the largest size that fits (5 mm margin), centred, lines sewn back and forth, no trims; sorted by jumps longer than 3 mm. Each picture is the whole hoop.</p><div class=grid>",
            fits.len(),
            text.replace('<', "&lt;")
        );
        for f in &fits {
            let _ = write!(
                html,
                "<div class=card><img src=\"{}\" width=300 height=300 title=\"the hoop, {hoop:.0} mm square\"><h3>{}</h3><div class=meta>{:.0}% · letters {:.1} mm · {} line{} · {:.0} × {:.0} mm<br>{} jumps over 3 mm ({} in all) · {} colour{}</div>{}</div>",
                f.svg,
                f.name,
                f.scale,
                f.height_mm,
                f.lines,
                if f.lines == 1 { "" } else { "s" },
                f.size.0,
                f.size.1,
                f.long_jumps,
                f.jumps,
                f.colours,
                if f.colours == 1 { "" } else { "s" },
                if f.warnings.is_empty() { String::new() } else { format!("<div class=warn>{}</div>", f.warnings.join(" ")) }
            );
            let _ = &f.id;
        }
        html.push_str("</div><h3>Do not fit</h3><ul class=meta>");
        for (n, why) in &misses {
            let _ = write!(html, "<li>{n}: {why}</li>");
        }
        html.push_str("</ul></body></html>");
        std::fs::write(&out, html).expect("write");
    }
}
