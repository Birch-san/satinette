//! Helpers shared by the integration tests.
#![allow(dead_code)]

use emb_formats::{JefDate, WriteSettings};
use inkstitch_core::{Color, ColorBlock, Design, Point, Stitch, StitchPlan, PIXELS_PER_MM};
use std::path::{Path, PathBuf};

pub fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures")
}

/// The date `pystitch_oracle.py` pins in the JEF header.
pub fn oracle_date() -> JefDate {
    JefDate::new(2024, 2, 29, 12, 34, 56)
}

pub struct Case {
    pub plan: StitchPlan,
    pub design: Design,
    pub settings: WriteSettings,
}

fn xy(rest: &str) -> (f64, f64) {
    let mut it = rest.split_whitespace().map(|v| v.parse::<f64>().expect("number"));
    (it.next().expect("x"), it.next().expect("y"))
}

/// Parse the plan format documented in `fixtures/pystitch_oracle.py`.
pub fn parse_plan(text: &str) -> Case {
    let mut plan = StitchPlan::default();
    let mut design = Design::default();
    let mut settings = WriteSettings { date: Some(oracle_date()), ..WriteSettings::default() };
    for line in text.lines() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (key, rest) = line.split_once(' ').unwrap_or((line, ""));
        match key {
            "name" => design.name = rest.to_string(),
            "origin" => {
                let (x, y) = xy(rest);
                design.origin = Some(Point::new(x, y));
            }
            "stop_position" => {
                let (x, y) = xy(rest);
                design.stop_position = Some(Point::new(x, y));
            }
            "rotate" => design.metadata.rotate_on_export = rest.parse().expect("rotate"),
            "set" => {
                let (k, v) = rest.split_once(' ').expect("set key value");
                let b = || v == "True";
                let f = || if v == "inf" { f64::INFINITY } else { v.parse::<f64>().expect("float") };
                match k {
                    "trims" => settings.trims = b(),
                    "trim_at" => settings.trim_at = v.parse().expect("int"),
                    "full_jump" => settings.full_jump = b(),
                    "max_stitch" => settings.max_stitch = Some(f()),
                    "max_jump" => settings.max_jump = Some(f()),
                    "explicit_trim" => settings.explicit_trim = Some(b()),
                    "round" => settings.round = Some(b()),
                    "tie_on" => settings.tie_on = b(),
                    "tie_off" => settings.tie_off = b(),
                    "long_stitch_contingency" => settings.long_stitch_contingency = Some(v.parse().expect("int")),
                    other => panic!("unknown setting {other}"),
                }
            }
            "block" => plan.color_blocks.push(ColorBlock::new(Color::from_hex(rest).expect("colour"))),
            "s" | "j" | "t" | "c" | "p" => {
                let (x, y) = xy(rest);
                let mut s = Stitch::new(x, y);
                match key {
                    "j" => s.jump = true,
                    "t" => s.trim = true,
                    "c" => s.color_change = true,
                    "p" => s.stop = true,
                    _ => {}
                }
                plan.color_blocks.last_mut().expect("block before stitches").stitches.push(s);
            }
            other => panic!("unknown plan line {other}"),
        }
    }
    Case { plan, design, settings }
}

/// One `*` row of a pystitch CSV.
#[derive(Clone, Debug, PartialEq)]
pub struct CsvRow {
    pub command: String,
    pub x: f64,
    pub y: f64,
}

pub struct OracleCsv {
    pub name: Option<String>,
    pub threads: Vec<Color>,
    pub rows: Vec<CsvRow>,
}

fn fields(line: &str) -> Vec<&str> {
    // pystitch quotes every field and never escapes; none of ours contain `","`.
    line.trim_end_matches(['\r', '\n']).trim_start_matches('"').trim_end_matches('"').split("\",\"").collect()
}

pub fn parse_csv(text: &str) -> OracleCsv {
    let mut out = OracleCsv { name: None, threads: Vec::new(), rows: Vec::new() };
    for line in text.lines() {
        let f = fields(line);
        match f.first().copied() {
            Some("@") if f.get(1) == Some(&"name") => out.name = Some(f[2].to_string()),
            Some("$") => out.threads.push(Color::from_hex(f[2]).expect("thread colour")),
            Some("*") => out.rows.push(CsvRow { command: f[2].to_string(), x: f[3].parse().expect("x"), y: f[4].parse().expect("y") }),
            _ => {}
        }
    }
    out
}

/// The lines of a CSV that are not thread table rows (`$`): those carry
/// catalogue names from Ink/Stitch's thread palettes, which the engine does
/// not have.
pub fn without_thread_rows(text: &str) -> Vec<&str> {
    text.lines().filter(|l| !l.starts_with("\"$\"")).collect()
}

/// Rebuild the stitch plan an Ink/Stitch CSV dump was written from.
///
/// With the settings Ink/Stitch uses for CSV (no stitch/jump length limit, no
/// rounding, no explicit trims) the encoder passes the plan through 1:1:
/// every plan stitch becomes one row with its command, at
/// `(px - origin) * 10 / PIXELS_PER_MM`. The only rows it can add are a JUMP
/// in front of a block's first stitch when the plan had none (`full_jump`;
/// Ink/Stitch's own plans always have that jump) and the jump to the
/// `stop_position`; reading those as plan jumps encodes identically. END is
/// not part of the plan.
///
/// `snap` maps a recovered px coordinate to the exact value when the fixture
/// was drawn on a known grid (pass the identity otherwise).
pub fn plan_from_csv(csv: &OracleCsv, offset: (f64, f64), snap: impl Fn(f64) -> f64) -> StitchPlan {
    let scale = 10.0 / PIXELS_PER_MM;
    let mut plan = StitchPlan::default();
    let mut threads = csv.threads.iter().copied();
    let mut block = ColorBlock::new(threads.next().unwrap_or(Color::BLACK));
    for row in &csv.rows {
        let mut s = Stitch::new(snap(row.x / scale + offset.0), snap(row.y / scale + offset.1));
        let command = row.command.split(' ').next().unwrap_or("");
        match command {
            "STITCH" => {}
            "JUMP" => s.jump = true,
            "TRIM" => s.trim = true,
            "STOP" => s.stop = true,
            "COLOR_CHANGE" => s.color_change = true,
            "END" => break,
            other => panic!("unexpected command {other} in an Ink/Stitch CSV"),
        }
        block.stitches.push(s);
        if command == "COLOR_CHANGE" {
            plan.color_blocks.push(std::mem::replace(&mut block, ColorBlock::new(threads.next().unwrap_or(Color::BLACK))));
        }
    }
    if !block.stitches.is_empty() {
        plan.color_blocks.push(block);
    }
    plan
}

/// A JEF with the 14 date bytes blanked.
pub fn mask_date(bytes: &[u8]) -> Vec<u8> {
    let mut b = bytes.to_vec();
    if b.len() >= 22 {
        b[8..22].fill(b'0');
    }
    b
}

/// Human-readable first difference of two byte strings.
pub fn first_diff(ours: &[u8], reference: &[u8]) -> Option<String> {
    if ours == reference {
        return None;
    }
    let at = ours.iter().zip(reference).position(|(a, b)| a != b).unwrap_or(ours.len().min(reference.len()));
    let ctx = |b: &[u8]| -> String {
        let lo = at.saturating_sub(8);
        let hi = (at + 8).min(b.len());
        b.get(lo..hi).unwrap_or(&[]).iter().map(|v| format!("{v:02x}")).collect::<Vec<_>>().join(" ")
    };
    Some(format!(
        "lengths {} vs {}, first difference at byte {at:#x}: ours [{}] reference [{}]",
        ours.len(),
        reference.len(),
        ctx(ours),
        ctx(reference)
    ))
}
