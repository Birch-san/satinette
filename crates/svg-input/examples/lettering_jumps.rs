//! Jumps and trims a text needs in each font: `lettering_jumps "text" [trim] font…`
//! (trim: off, line, word or glyph; fonts by folder name). `SCALE=80` sets the
//! scale (percent); lines are sewn back and forth; `JUMPS=1` prints each jump's length.
use inkstitch_core::design::{Design, Paint, SourceObject, Color};
use inkstitch_core::geom::{Point, SubPath, PIXELS_PER_MM};

fn main() {
    let mut args = std::env::args().skip(1);
    let text = args.next().expect("text");
    let trim = args.next().expect("trim");
    for font in args {
        let a = Point::new(0.0, 0.0);
        let b = Point::new(2000.0, 0.0);
        let mut obj = SourceObject {
            id: "t".into(),
            path: vec![SubPath { nodes: vec![[a, a, a], [b, b, b]], closed: false, closed_absolute: false }],
            stroke: Some(Paint::Solid(Color::BLACK)),
            stroke_width: 1.0,
            ..Default::default()
        };
        for (k, v) in [("lettering", "True"), ("lettering_text", text.as_str()), ("lettering_font", font.as_str()), ("lettering_trim", trim.as_str())] {
            obj.params.insert(k.into(), v.into());
        }
        let scale = std::env::var("SCALE").unwrap_or_else(|_| "100".into());
        for (k, v) in [("lettering_scale", scale.as_str()), ("lettering_back_and_forth", "True")] {
            obj.params.insert(k.into(), v.into());
        }
        let mut design = Design { objects: vec![obj], ..Default::default() };
        svg_input::lettering::attach(&mut design);
        let (plan, _, _) = inkstitch_core::prepare::generate(&design);
        let mut jumps = 0;
        let mut long = 0;
        let mut trims = 0;
        for block in &plan.color_blocks {
            trims += block.num_trims();
            for w in block.stitches.windows(2) {
                if w[1].jump {
                    jumps += 1;
                    if std::env::var_os("JUMPS").is_some() {
                        eprint!("{:.1} ", w[0].point().distance(w[1].point()) / PIXELS_PER_MM);
                    }
                    if w[0].point().distance(w[1].point()) > 3.0 * PIXELS_PER_MM {
                        long += 1;
                    }
                }
            }
        }
        let height = plan.color_blocks.iter().flat_map(|b| b.stitches.iter().map(|s| s.y)).fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), y| (lo.min(y), hi.max(y)));
        let width = plan.color_blocks.iter().flat_map(|b| b.stitches.iter().map(|s| s.x)).fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| (lo.min(x), hi.max(x)));
        println!("{font:20} colours {:2}  jumps {jumps:3}  (>3mm {long:3})  trims {trims:3}  size {:.0} × {:.0} mm", plan.color_blocks.len(), (width.1 - width.0) / PIXELS_PER_MM, (height.1 - height.0) / PIXELS_PER_MM);
    }
}
