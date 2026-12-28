//! Which object sews the stitch nearest a CSV position (1/10 mm from the design's centre):
//!   cargo run -p svg-input --example which_object -- file.svg X Y
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let mut d = svg_input::load_svg_file(std::path::Path::new(&a[1])).unwrap();
    svg_input::lettering::attach(&mut d);
    let (x, y): (f64, f64) = (a[2].parse().unwrap(), a[3].parse().unwrap());
    let (plan, _, prepared) = inkstitch_core::prepare::generate(&d);
    let pts: Vec<_> = plan.color_blocks.iter().flat_map(|b| b.stitches.iter()).collect();
    let (x0, x1) = pts.iter().fold((f64::MAX, f64::MIN), |a, s| (a.0.min(s.point().x), a.1.max(s.point().x)));
    let (y0, y1) = pts.iter().fold((f64::MAX, f64::MIN), |a, s| (a.0.min(s.point().y), a.1.max(s.point().y)));
    let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    let px = inkstitch_core::PIXELS_PER_MM;
    let best = pts.iter().min_by(|p, q| {
        let dp = ((p.point().x - cx) / px * 10.0 - x).hypot((p.point().y - cy) / px * 10.0 - y);
        let dq = ((q.point().x - cx) / px * 10.0 - x).hypot((q.point().y - cy) / px * 10.0 - y);
        dp.total_cmp(&dq)
    }).unwrap();
    let o = &d.objects[best.source as usize];
    println!("source {} label {:?} params {:?}", best.source, o.label, o.params);
    let _ = prepared;
}
