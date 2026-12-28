//! Bit-exact parity with inkex 1.4 (as bundled in Ink/Stitch v3.3.0) for
//! transformed paths, and whole stitch plans of the same documents against
//! the real Ink/Stitch.
//!
//! Fixtures (`tests/fixtures`):
//! * private designs (not in the repository): `INKSTITCH_PRIVATE_FIXTURES`
//!   names a folder with `NAME.svg`, `NAME.inkex.json` and, for the stitch
//!   plan, `NAME.oracle.csv`; every design there is checked. Real artwork
//!   found coordinates 1 ulp off inkex's (it composes and applies transforms
//!   with complex arithmetic), which changed fill stitch plans after
//!   Ink/Stitch's `set_precision(1e-10)`.
//! * `k_complex_transforms.svg`: rotate/skew/matrix chains, a viewBox with
//!   an offset and non-unit scale, shapes, arcs, smooth curves.
//! * `l_quadratics.svg`: inkex's rules for the control point a following
//!   `S`/`T` reflects after `q`, `t` and `T`.
//!
//! `*.inkex.json`: for each embroidered node in document order, its id and
//! `EmbroideryElement.parse_path()` (every handle and node, Python `repr`),
//! dumped with Ink/Stitch's own modules. (The dump ran under a Python whose
//! complex product uses fused multiply-adds, unlike the Python in the
//! Ink/Stitch bundle; inkex's `Transform` was patched to plain products for
//! the dump.)
//! `*.oracle.csv`: the `*` rows of `tools/oracle.sh csv FILE.svg`.

use inkstitch_core::design::Design;

fn private_fixtures() -> Option<std::path::PathBuf> {
    std::env::var_os("INKSTITCH_PRIVATE_FIXTURES").map(Into::into)
}

fn fixture_path(name: &str) -> std::path::PathBuf {
    let ours = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name);
    match private_fixtures() {
        Some(dir) if !ours.exists() => dir.join(name),
        _ => ours,
    }
}

fn read(name: &str) -> String {
    let path = fixture_path(name);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn load(name: &str) -> Design {
    svg_input::load_svg_file(&fixture_path(&format!("{name}.svg"))).expect("fixture loads")
}

fn check_coordinates(name: &str) {
    let design = load(name);
    let expected: serde_json::Value = serde_json::from_str(&read(&format!("{name}.inkex.json"))).unwrap();
    let expected = expected.as_array().unwrap();
    let objects: Vec<_> = design.objects.iter().filter(|o| !o.path.is_empty() && (o.fill.is_some() || o.stroke.is_some())).collect();
    assert_eq!(objects.len(), expected.len(), "{name}: number of objects");
    let mut differ = Vec::new();
    let mut total = 0;
    for (o, e) in objects.iter().zip(expected) {
        if let Some(id) = e["id"].as_str() {
            assert_eq!(o.id, id, "{name}: object order");
        }
        let subpaths = e["path"].as_array().unwrap();
        assert_eq!(o.path.len(), subpaths.len(), "{name} {}: subpaths", o.id);
        for (si, (sp, esp)) in o.path.iter().zip(subpaths).enumerate() {
            let nodes = esp.as_array().unwrap();
            assert_eq!(sp.nodes.len(), nodes.len(), "{name} {} subpath {si}: nodes", o.id);
            for (ni, (n, en)) in sp.nodes.iter().zip(nodes).enumerate() {
                let ours = [n[0].x, n[0].y, n[1].x, n[1].y, n[2].x, n[2].y];
                for (k, (v, ev)) in ours.iter().zip(en.as_array().unwrap()).enumerate() {
                    total += 1;
                    let ev: f64 = ev.as_str().unwrap().parse().unwrap();
                    if v.to_bits() != ev.to_bits() {
                        differ.push(format!("{} subpath {si} node {ni} value {k}: ours {v:?} inkex {ev:?}", o.id));
                    }
                }
            }
        }
    }
    assert!(differ.is_empty(), "{name}: {} of {total} values differ from inkex:\n{}", differ.len(), differ[..differ.len().min(20)].join("\n"));
}

/// `(command, x, y)` of the `*` rows of an Ink/Stitch CSV.
fn star_rows(csv: &str) -> Vec<(String, f64, f64)> {
    csv.lines()
        .filter(|l| l.starts_with("\"*\""))
        .map(|l| {
            let f: Vec<&str> = l.split("\",\"").map(|f| f.trim_matches('"')).collect();
            (f[2].to_string(), f[3].parse().unwrap(), f[4].parse().unwrap())
        })
        .collect()
}

fn check_stitch_plan(name: &str) {
    let design = load(name);
    let (plan, _) = inkstitch_core::generate_stitch_plan(&design);
    let bytes = emb_formats::write_plan(&plan, &design, emb_formats::Format::Csv, &emb_formats::WriteSettings::default()).expect("csv");
    let ours = star_rows(&String::from_utf8(bytes).unwrap());
    let reference = star_rows(&read(&format!("{name}.oracle.csv")));
    let first_bad = ours
        .iter()
        .zip(&reference)
        .position(|(a, b)| a.0 != b.0 || (a.1 - b.1).abs() > 1e-6 || (a.2 - b.2).abs() > 1e-6);
    assert!(
        first_bad.is_none() && ours.len() == reference.len(),
        "{name}: {} rows vs oracle {}; first difference at row {:?}: ours {:?} oracle {:?}",
        ours.len(),
        reference.len(),
        first_bad,
        first_bad.map(|i| &ours[i]),
        first_bad.map(|i| &reference[i]),
    );
}

macro_rules! cases {
    ($($name:ident: $file:literal, $plan:literal;)*) => {
        mod coordinates {
            $(#[test] fn $name() { super::check_coordinates($file); })*
        }
        mod stitch_plan {
            $(#[test] fn $name() { if $plan { super::check_stitch_plan($file); } })*
        }
    };
}

cases! {
    complex_transforms: "k_complex_transforms", true;
    quadratics: "l_quadratics", true;
}

#[test]
fn private_designs() {
    let Some(dir) = private_fixtures() else {
        eprintln!("skipped: INKSTITCH_PRIVATE_FIXTURES is not set");
        return;
    };
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .expect("INKSTITCH_PRIVATE_FIXTURES")
        .filter_map(|e| e.ok()?.file_name().to_str()?.strip_suffix(".inkex.json").map(str::to_string))
        .collect();
    names.sort();
    assert!(!names.is_empty(), "no designs in {}", dir.display());
    for name in &names {
        check_coordinates(name);
        if dir.join(format!("{name}.oracle.csv")).exists() {
            check_stitch_plan(name);
        }
    }
}
