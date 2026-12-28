//! Compare our lettering's objects with Ink/Stitch's rendered SVG:
//!   cargo run -p svg-input --example lettering_cmp -- ours.svg oracle.svg
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let mut ours = svg_input::load_svg_file(std::path::Path::new(&a[1])).unwrap();
    svg_input::lettering::attach(&mut ours);
    let mine = ours.objects[0].lettering.as_ref().unwrap().objects.clone();
    let theirs = svg_input::load_svg_file(std::path::Path::new(&a[2])).unwrap().objects;
    println!("objects: ours {} theirs {}", mine.len(), theirs.len());
    for (i, (m, t)) in mine.iter().zip(&theirs).enumerate() {
        let mut d: f64 = 0.0;
        let mut nodes = (0, 0);
        for (sm, st) in m.path.iter().zip(&t.path) {
            nodes.0 += sm.nodes.len();
            nodes.1 += st.nodes.len();
            for (nm, nt) in sm.nodes.iter().zip(&st.nodes) {
                for k in 0..3 {
                    d = d.max(nm[k].distance(nt[k]));
                }
            }
        }
        let cm: Vec<_> = m.commands.iter().map(|c| (c.name.clone(), (c.target_point.x * 10.0).round() / 10.0, (c.target_point.y * 10.0).round() / 10.0)).collect();
        let ct: Vec<_> = t.commands.iter().map(|c| (c.name.clone(), (c.target_point.x * 10.0).round() / 10.0, (c.target_point.y * 10.0).round() / 10.0)).collect();
        if cm != ct {
            println!("{i} {}: commands ours {cm:?} theirs {ct:?}", t.id);
        }
        let other = |o: &inkstitch_core::design::SourceObject| format!("{:?} {:?} {:?} {:?} {:?} {:?}", o.clip.as_ref().map(|c| c.len()), o.markers.len(), o.fill.as_ref().map(|p| p.color()), o.stroke.as_ref().map(|p| p.color()), o.stroke_dashed, o.path.iter().map(|sp| (sp.closed, sp.closed_absolute)).collect::<Vec<_>>());
        if other(m) != other(t) {
            println!("{i} {}: ours {} theirs {}", t.id, other(m), other(t));
        }
        let pd: Vec<_> = m.params.iter().filter(|(k, v)| t.params.get(*k) != Some(v)).collect();
        let pt: Vec<_> = t.params.iter().filter(|(k, v)| m.params.get(*k) != Some(v)).collect();
        if d > 1e-9 || !pd.is_empty() || !pt.is_empty() || nodes.0 != nodes.1 || (m.stroke_width - t.stroke_width).abs() > 1e-9 {
            if d > 0.01 {
                for (sm, st) in m.path.iter().zip(&t.path) {
                    for (nm, nt) in sm.nodes.iter().zip(&st.nodes) {
                        println!("   ours {:?}\n   them {:?}", nm, nt);
                    }
                }
            }
            println!("{i} {}: max {d:.2e} nodes {nodes:?} sw {} vs {} params ours-only {pd:?} theirs-only {pt:?}", t.id, m.stroke_width, t.stroke_width);
        }
    }
}
#[allow(dead_code)]
fn unused() {}
