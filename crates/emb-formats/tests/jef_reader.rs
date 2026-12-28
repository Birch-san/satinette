//! The JEF reader against pystitch's `JefReader`.
//!
//! For every `NAME.jef` in the fixture directories with a `NAME.read.csv`
//! beside it (pystitch's `read()` of that file dumped with its CSV writer, see
//! `fixtures/pystitch_oracle.py read`), `read_jef` + the CSV writer must give
//! the same bytes: same commands, positions and thread table. JEFs without a
//! dump are ones pystitch cannot read or dump (a colour change beyond the
//! palette, an unconsumed palette index 0); the port only has to not panic.
//!
//! `EMB_FORMATS_EXTRA_READ_CASES` names further directories (`:`-separated).

mod common;

use common::*;
use emb_formats::{csv, read_jef};
use std::path::Path;

fn run_dir(dir: &Path) -> (usize, Vec<String>) {
    let mut failures = Vec::new();
    let mut count = 0;
    let Ok(rd) = std::fs::read_dir(dir) else { return (0, failures) };
    let mut jefs: Vec<_> =
        rd.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().map(|e| e == "jef").unwrap_or(false)).collect();
    jefs.sort();
    for path in jefs {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let bytes = std::fs::read(&path).unwrap();
        let ours = read_jef(&bytes);
        let Ok(reference) = std::fs::read(path.with_extension("read.csv")) else { continue };
        count += 1;
        match ours {
            Ok(pattern) => {
                let ours = csv::write(&pattern);
                if ours != reference {
                    let (o, r) = (String::from_utf8_lossy(&ours), String::from_utf8_lossy(&reference));
                    let line = o.lines().zip(r.lines()).position(|(a, b)| a != b).unwrap_or(o.lines().count().min(r.lines().count()));
                    failures.push(format!(
                        "{name}: differs at line {}: ours {:?} reference {:?}",
                        line + 1,
                        o.lines().nth(line),
                        r.lines().nth(line)
                    ));
                }
            }
            Err(e) => failures.push(format!("{name}: read failed: {e}")),
        }
    }
    (count, failures)
}

#[test]
fn reads_like_pystitch() {
    let mut total = 0;
    for sub in ["inkstitch", "pystitch", "encoder"] {
        let (count, failures) = run_dir(&fixtures_dir().join(sub));
        assert!(failures.is_empty(), "{sub}: {} of {count} differ:\n{}", failures.len(), failures.join("\n"));
        total += count;
    }
    assert!(total > 0, "no fixtures found");
}

#[test]
fn extra_reads_like_pystitch() {
    let Ok(dirs) = std::env::var("EMB_FORMATS_EXTRA_READ_CASES") else {
        return;
    };
    for dir in dirs.split(':').filter(|d| !d.is_empty()) {
        let (count, failures) = run_dir(Path::new(dir));
        eprintln!("{dir}: {count} files, {} differ", failures.len());
        assert!(
            failures.is_empty(),
            "{dir}: {} of {count} differ:\n{}",
            failures.len(),
            failures.iter().take(30).cloned().collect::<Vec<_>>().join("\n")
        );
    }
}

#[test]
fn malformed_input_is_an_error_or_a_pattern_never_a_panic() {
    let sample = std::fs::read(fixtures_dir().join("inkstitch").join("colors.jef")).unwrap();
    for len in 0..sample.len().min(400) {
        let _ = read_jef(&sample[..len]);
    }
    let mut junk = sample.clone();
    for i in 0..junk.len().min(200) {
        junk[i] = junk[i].wrapping_mul(31).wrapping_add(i as u8);
        let _ = read_jef(&junk);
    }
}
