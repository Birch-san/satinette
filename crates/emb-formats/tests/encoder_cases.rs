//! Differential tests of the encoder alone against pystitch 1.0.1.
//!
//! `fixtures/encoder/*.pat` are raw command lists with encoder settings (see
//! `fixtures/pystitch_oracle.py`, mode `encode`). They reach the parts of the
//! encoder that Ink/Stitch's own stitch plans never use (STITCH / SEW_TO and
//! the long stitch contingencies, sequins, COLOR_BREAK, NEEDLE_SET and thread
//! change sequences, tie-on / tie-off, matrix and option commands, …). The
//! `.csv` is pystitch's dump of the encoded pattern and must match byte for
//! byte; without one, pystitch raised and the port must return an error. The
//! `.jef` is the JEF writer's output for the encoded pattern (absent when the
//! writer raises).
//!
//! `EMB_FORMATS_EXTRA_ENCODER_CASES` names further directories to run.

mod common;

use common::*;
use emb_formats::jef::JefWriteSettings;
use emb_formats::{constants, csv, jef, EmbPattern, EmbThread, EncoderSettings};
use std::path::Path;

fn parse_pat(text: &str) -> (EmbPattern, EncoderSettings) {
    let mut pattern = EmbPattern::new();
    let mut enc = EncoderSettings::default();
    for line in text.lines() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (key, rest) = line.split_once(' ').unwrap_or((line, ""));
        match key {
            "enc" => {
                let (k, v) = rest.split_once(' ').expect("enc key value");
                let b = || v == "True";
                let f = |s: &str| if s == "inf" { f64::INFINITY } else { s.parse::<f64>().expect("float") };
                let pair = || {
                    let mut it = v.split_whitespace().map(f);
                    (it.next().unwrap(), it.next().unwrap())
                };
                match k {
                    "max_stitch" => enc.max_stitch = f(v),
                    "max_jump" => enc.max_jump = f(v),
                    "full_jump" => enc.full_jump = b(),
                    "round" => enc.round = b(),
                    "explicit_trim" => enc.explicit_trim = b(),
                    "writes_speeds" => enc.writes_speeds = b(),
                    "tie_on" => {
                        enc.tie_on = if b() { constants::CONTINGENCY_TIE_ON_THREE_SMALL } else { constants::CONTINGENCY_TIE_ON_NONE }
                    }
                    "tie_off" => {
                        enc.tie_off = if b() { constants::CONTINGENCY_TIE_OFF_THREE_SMALL } else { constants::CONTINGENCY_TIE_OFF_NONE }
                    }
                    "needle_count" => enc.needle_count = v.parse().unwrap(),
                    "thread_change_command" => enc.thread_change_command = v.parse().unwrap(),
                    "sequin_contingency" => enc.sequin_contingency = v.parse().unwrap(),
                    "long_stitch_contingency" => enc.long_stitch_contingency = v.parse().unwrap(),
                    "translate" => enc.translate = Some(pair()),
                    "scale" => enc.scale = Some(pair()),
                    "rotate" => enc.rotate = Some(f(v)),
                    other => panic!("unknown encoder setting {other}"),
                }
            }
            "thread" => pattern.add_thread(EmbThread::from_color(u32::from_str_radix(rest, 16).unwrap())),
            "c" => {
                let mut it = rest.split_whitespace();
                let cmd: u32 = it.next().unwrap().parse().unwrap();
                let x: f64 = it.next().unwrap().parse().unwrap();
                let y: f64 = it.next().unwrap().parse().unwrap();
                pattern.add_stitch_absolute(cmd, x, y);
            }
            other => panic!("unknown pattern line {other}"),
        }
    }
    (pattern, enc)
}

/// The references were made on a Mac. Other systems' sines and cosines can differ in the last bit, and so can the CSV's
/// full-length numbers; the machine files, in whole tenths of a millimetre, are compared byte for byte everywhere.
fn same_but_for_last_digits(ours: &[u8], reference: &[u8]) -> bool {
    let (o, r) = (String::from_utf8_lossy(ours), String::from_utf8_lossy(reference));
    let (o, r): (Vec<&str>, Vec<&str>) = (o.split(['"', '\n']).collect(), r.split(['"', '\n']).collect());
    o.len() == r.len()
        && o.iter().zip(&r).all(|(a, b)| {
            a == b || matches!((a.parse::<f64>(), b.parse::<f64>()), (Ok(a), Ok(b)) if (a - b).abs() <= 1e-12 * a.abs().max(b.abs()).max(1.0))
        })
}

fn run_dir(dir: &Path) -> (usize, Vec<String>) {
    let mut failures = Vec::new();
    let mut pats: Vec<_> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().map(|e| e == "pat").unwrap_or(false))
        .collect();
    pats.sort();
    for path in &pats {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let (pattern, enc) = parse_pat(&std::fs::read_to_string(path).unwrap());
        let ref_csv = std::fs::read(path.with_extension("csv")).ok();
        let ref_jef = std::fs::read(path.with_extension("jef")).ok();
        let mut encoded = match (pattern.get_normalized_pattern(&enc), &ref_csv) {
            (Err(_), None) => continue,
            (Ok(_), None) => {
                failures.push(format!("{name}: pystitch fails to encode this, we do not"));
                continue;
            }
            (Err(e), Some(_)) => {
                failures.push(format!("{name}: encoding failed: {e}"));
                continue;
            }
            (Ok(p), Some(_)) => p,
        };
        let ours = csv::write(&encoded);
        let reference = ref_csv.unwrap();
        if ours != reference && (cfg!(target_os = "macos") || !same_but_for_last_digits(&ours, &reference)) {
            let (o, r) = (String::from_utf8_lossy(&ours), String::from_utf8_lossy(&reference));
            let line = o.lines().zip(r.lines()).position(|(a, b)| a != b).unwrap_or(o.lines().count().min(r.lines().count()));
            failures.push(format!(
                "{name}: CSV differs at line {}: ours {:?} reference {:?}",
                line + 1,
                o.lines().nth(line),
                r.lines().nth(line)
            ));
            continue;
        }
        let settings = JefWriteSettings { trims: true, date: Some(oracle_date()), ..JefWriteSettings::default() };
        match (jef::write(&mut encoded, &settings), ref_jef) {
            (Ok(ours), Some(reference)) => {
                if let Some(d) = first_diff(&ours, &reference) {
                    failures.push(format!("{name}: JEF differs: {d}"));
                }
            }
            (Err(_), None) => {}
            (Ok(_), None) => failures.push(format!("{name}: pystitch fails to write this as JEF, we do not")),
            (Err(e), Some(_)) => failures.push(format!("{name}: JEF failed: {e}")),
        }
    }
    (pats.len(), failures)
}

#[test]
fn encoder_cases_match_byte_for_byte() {
    let (count, failures) = run_dir(&fixtures_dir().join("encoder"));
    assert!(count > 0, "no fixtures found");
    assert!(failures.is_empty(), "{} of {count} cases differ:\n{}", failures.len(), failures.join("\n"));
}

#[test]
fn extra_encoder_cases_match_byte_for_byte() {
    let Ok(dirs) = std::env::var("EMB_FORMATS_EXTRA_ENCODER_CASES") else {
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
