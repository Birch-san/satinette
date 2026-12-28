//! List the Ink/Stitch fonts found, or load every font's glyphs to check them:
//!   cargo run -p svg-input --example fonts [-- check]
fn main() {
    let check = std::env::args().nth(1).as_deref() == Some("check");
    let list = svg_input::lettering::font_list();
    println!("{} fonts", list.len());
    for f in list.iter() {
        if !check {
            println!("{:<32} {:<28} {:>5.1} mm {:?}", f.id, f.name, f.size, f.variants());
            continue;
        }
        let t = std::time::Instant::now();
        let v = f.default_variant().and_then(|name| svg_input::lettering::font::variant(f, name));
        match v {
            Some(v) => println!("{:<32} ok {:>4} ms {} warnings {:?}", f.id, t.elapsed().as_millis(), v.warnings.len(), v.warnings.first()),
            None => println!("{:<32} FAILED", f.id),
        }
    }
}
