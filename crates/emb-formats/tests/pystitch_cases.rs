//! Differential tests against pystitch 1.0.1 itself.
//!
//! `fixtures/pystitch/*.plan` are stitch plans (hand-written ones named after
//! what they exercise, plus random ones); the `.jef` / `.csv` next to each
//! were produced by `fixtures/pystitch_oracle.py`, which replays Ink/Stitch's
//! `write_embroidery_file` on the plan with the real pystitch. Output must be
//! identical byte for byte. A plan without a `.jef` is one pystitch fails to
//! write; the port must fail as well.
//!
//! Set `EMB_FORMATS_EXTRA_CASES` to a directory (or several, `:`-separated)
//! of further cases to run them too.

mod common;

use common::*;
use emb_formats::{write_plan, Format};
use std::path::Path;

fn run_dir(dir: &Path) -> (usize, Vec<String>) {
    let mut failures = Vec::new();
    let mut count = 0;
    let mut plans: Vec<_> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().map(|e| e == "plan").unwrap_or(false))
        .collect();
    plans.sort();
    for path in plans {
        count += 1;
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let case = parse_plan(&std::fs::read_to_string(&path).unwrap());

        let ref_csv = std::fs::read(path.with_extension("csv")).ok();

        if let Some(ref_csv) = ref_csv {
            match write_plan(&case.plan, &case.design, Format::Csv, &case.settings) {
                Ok(ours) => {
                    if ours != ref_csv {
                        let (o, r) = (String::from_utf8_lossy(&ours), String::from_utf8_lossy(&ref_csv));
                        let line = o.lines().zip(r.lines()).position(|(a, b)| a != b).unwrap_or(0);
                        failures.push(format!(
                            "{name}: CSV differs at line {}: ours {:?} reference {:?}",
                            line + 1,
                            o.lines().nth(line),
                            r.lines().nth(line)
                        ));
                    }
                }
                Err(e) => failures.push(format!("{name}: CSV failed: {e}")),
            }
        }
        for format in Format::ALL.iter().copied().filter(|f| *f != Format::Csv) {
            let ext = format.extension();
            let reference = std::fs::read(path.with_extension(ext)).ok();
            match (write_plan(&case.plan, &case.design, format, &case.settings), reference) {
                (Ok(ours), Some(reference)) => {
                    if let Some(d) = first_diff(&ours, &reference) {
                        failures.push(format!("{name}: {ext} differs: {d}"));
                    }
                }
                (Err(_), None) => {}
                (Ok(_), None) => failures.push(format!("{name}: pystitch fails to write this as {ext}, we do not")),
                (Err(e), Some(_)) => failures.push(format!("{name}: {ext} failed: {e}")),
            }
        }
    }
    (count, failures)
}

#[test]
fn pystitch_cases_match_byte_for_byte() {
    let (count, failures) = run_dir(&fixtures_dir().join("pystitch"));
    assert!(count > 0, "no fixtures found");
    assert!(failures.is_empty(), "{} of {count} cases differ:\n{}", failures.len(), failures.join("\n"));
}

#[test]
fn extra_cases_match_byte_for_byte() {
    let Ok(dirs) = std::env::var("EMB_FORMATS_EXTRA_CASES") else {
        return;
    };
    for dir in dirs.split(':').filter(|d| !d.is_empty()) {
        let (count, failures) = run_dir(Path::new(dir));
        eprintln!("{dir}: {count} cases, {} differ", failures.len());
        assert!(
            failures.is_empty(),
            "{dir}: {} of {count} cases differ:\n{}",
            failures.len(),
            failures.iter().take(40).cloned().collect::<Vec<_>>().join("\n")
        );
    }
}
