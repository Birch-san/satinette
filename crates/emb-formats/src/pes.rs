//! Brother / Babylock PES writer (port of pystitch `PesWriter.py`,
//! `PecWriter.py` and the parts of `PecGraphics.py` they use).
//!
//! A PES file is two descriptions of one design. The PES part (version 1 here,
//! as Ink/Stitch writes: the one every machine and program reads) is what
//! PE-Design opens. The PEC part, whose offset is at byte 8, is what the
//! machine sews: a header with the name and thread numbers, the stitches, and
//! a 48 × 38 one-bit picture of the design and of each colour for its screen.
//!
//! Colours are numbers in Brother's own 64-thread table.

use crate::constants::*;
use crate::pattern::{EmbPattern, EmbStitch};
use crate::thread::{build_unique_palette, get_pec_thread_set, EmbThread};
use crate::write_helper::*;
use crate::FormatError;

pub const SEQUIN_CONTINGENCY: u32 = CONTINGENCY_SEQUIN_JUMP;
pub const FULL_JUMP: bool = true;
pub const ROUND: bool = true;
pub const MAX_JUMP_DISTANCE: f64 = 2047.0;
pub const MAX_STITCH_DISTANCE: f64 = 2047.0;

type Bounds = (f64, f64, f64, f64);

/// `PesWriter.write`, version 1.
pub fn write(pattern: &mut EmbPattern) -> Result<Vec<u8>, FormatError> {
    pattern.fix_color_count();
    pattern.interpolate_stop_as_duplicate_color();
    let bounds = pattern.bounds();
    if pattern.stitches.is_empty() || ![bounds.0, bounds.1, bounds.2, bounds.3].iter().all(|v| v.is_finite()) {
        return Err(FormatError::Write("the pattern is empty or has non-finite coordinates".to_string()));
    }

    let mut f = Vec::with_capacity(pattern.stitches.len() * 6 + 2048);
    f.extend_from_slice(b"#PES0001");
    write_int_32le(&mut f, 0); // offset of the PEC part, patched below
    write_int_16le(&mut f, 1); // scale to fit
    write_int_16le(&mut f, 1); // 0 = 100x100, 1 = 130x180 hoop
    write_int_16le(&mut f, 1); // distinct block objects
    write_int_16le(&mut f, 0xFFFF);
    write_int_16le(&mut f, 0);
    write_pes_blocks(&mut f, pattern, bounds);

    let pec = (f.len() as u32).to_le_bytes();
    patch(&mut f, 8, &pec);
    write_pec(&mut f, pattern, bounds)?;
    Ok(f)
}

/// `write_pes_string_16`: the 16 is the width of the length field.
fn write_string_16(f: &mut Vec<u8>, s: &str) {
    write_int_16le(f, s.len() as i64);
    f.extend_from_slice(s.as_bytes());
}

/// `write_pes_blocks`
fn write_pes_blocks(f: &mut Vec<u8>, pattern: &EmbPattern, (min_x, min_y, max_x, max_y): Bounds) {
    let (cx, cy) = ((max_x + min_x) / 2.0, (max_y + min_y) / 2.0);
    let (left, top, right, bottom) = (min_x - cx, min_y - cy, max_x - cx, max_y - cy);

    write_string_16(f, "CEmbOne");
    let sections_at = write_sew_segment_header(f, right - left, bottom - top);
    write_int_16le(f, 0xFFFF);
    write_int_16le(f, 0); // more blocks follow
    write_string_16(f, "CSewSeg");
    let sections = write_segments(f, pattern, left + cx, bottom + cy);
    patch(f, sections_at, &(sections as u16).to_le_bytes());
    write_int_16le(f, 0);
    write_int_16le(f, 0); // no more blocks
}

/// `write_pes_sewsegheader`; returns where the section count goes.
fn write_sew_segment_header(f: &mut Vec<u8>, width: f64, height: f64) -> usize {
    const HOOP_WIDTH: f64 = 1300.0;
    const HOOP_HEIGHT: f64 = 1800.0;
    for _ in 0..8 {
        write_int_16le(f, 0);
    }
    for v in [1.0, 0.0, 0.0, 1.0] {
        write_float_32le(f, v);
    }
    write_float_32le(f, 350.0 + HOOP_WIDTH / 2.0 + -width / 2.0);
    write_float_32le(f, 100.0 + height + HOOP_HEIGHT / 2.0 + -height / 2.0);
    write_int_16le(f, 1);
    write_int_16le(f, 0);
    write_int_16le(f, 0);
    write_int_16le(f, width as i64);
    write_int_16le(f, height as i64);
    f.extend_from_slice(&[0; 8]);
    write_int_16le(f, 0);
    f.len() - 2
}

/// `write_pes_embsewseg_segments`: each run of stitches or jumps with its
/// colour, then a list of where the colour changes. Returns the run count.
fn write_segments(f: &mut Vec<u8>, pattern: &EmbPattern, adjust_x: f64, adjust_y: f64) -> usize {
    let chart = get_pec_thread_set();
    let color_code = |index: usize| pattern.get_thread_or_filler(index).find_nearest_color_index(&chart).unwrap_or(0);
    let mut color_index = 0;
    let mut color = color_code(color_index);
    let mut color_log: Vec<(usize, usize)> = Vec::new();
    let mut stitched = (0.0, 0.0);
    let mut section = 0;
    let point = |f: &mut Vec<u8>, (x, y): (f64, f64)| {
        write_int_16le(f, (x - adjust_x) as i64);
        write_int_16le(f, (y - adjust_y) as i64);
    };
    for block in pattern.stitches.chunk_by(|a, b| a.flags() == b.flags()) {
        let command = block[0].flags();
        if command == COLOR_CHANGE {
            color_index += 1;
            color = color_code(color_index);
            continue;
        }
        if command != STITCH && command != JUMP {
            continue;
        }
        if section > 0 {
            write_int_16le(f, 0x8003); // end of the previous section
        }
        if color_log.last().map(|c| c.1) != Some(color) {
            color_log.push((section, color));
        }
        write_int_16le(f, if command == JUMP { 1 } else { 0 });
        write_int_16le(f, color as i64);
        if command == JUMP {
            write_int_16le(f, 2);
            point(f, stitched);
            let last = block[block.len() - 1];
            point(f, (last.x, last.y));
        } else {
            write_int_16le(f, block.len() as i64);
            for s in block {
                point(f, (s.x, s.y));
                stitched = (s.x, s.y);
            }
        }
        section += 1;
    }
    write_int_16le(f, color_log.len() as i64);
    for (section, color) in color_log {
        write_int_16le(f, section as i64);
        write_int_16le(f, color as i64);
    }
    section
}

// --- PEC ------------------------------------------------------------------

const ICON_STRIDE: usize = 6;
const ICON_HEIGHT: usize = 38;
type Icon = [u8; ICON_STRIDE * ICON_HEIGHT];

fn write_pec(f: &mut Vec<u8>, pattern: &EmbPattern, bounds: Bounds) -> Result<(), FormatError> {
    write_pec_header(f, pattern)?;
    write_pec_stitches(f, pattern, bounds);
    write_pec_icons(f, pattern, bounds);
    Ok(())
}

fn write_pec_header(f: &mut Vec<u8>, pattern: &EmbPattern) -> Result<(), FormatError> {
    let mut name: String = pattern.get_metadata("name").unwrap_or("Untitled").chars().filter(char::is_ascii_alphanumeric).take(8).collect();
    if name.is_empty() {
        name = "Untitled".to_string();
    }
    f.extend_from_slice(format!("LA:{name:<16}\r").as_bytes());
    f.extend_from_slice(&[0x20; 12]);
    f.extend_from_slice(&[0xFF, 0x00, ICON_STRIDE as u8, ICON_HEIGHT as u8]);

    let palette = build_unique_palette(get_pec_thread_set(), &pattern.threadlist);
    if palette.len() > 256 {
        return Err(FormatError::TooManyColorChanges(palette.len()));
    }
    if palette.is_empty() {
        f.extend_from_slice(b"\x20\x20\x20\x20\x64\x20\x00\x20\x00\x20\x20\x20\xFF");
    } else {
        f.extend_from_slice(&[0x20; 12]);
        f.push((palette.len() - 1) as u8);
        f.extend(palette.iter().map(|i| i.unwrap_or(0) as u8));
    }
    f.resize(f.len() + 463 - palette.len(), 0x20);
    Ok(())
}

fn write_pec_stitches(f: &mut Vec<u8>, pattern: &EmbPattern, (min_x, min_y, max_x, max_y): Bounds) {
    let start = f.len();
    f.extend_from_slice(&[0; 5]); // two zeros and the block's length
    f.extend_from_slice(b"\x31\xff\xf0");
    write_int_16le(f, py_round(max_x - min_x));
    write_int_16le(f, py_round(max_y - min_y));
    write_int_16le(f, 0x1E0);
    write_int_16le(f, 0x1B0);
    write_long(f, -py_round(min_x), JUMP_CODE);
    write_long(f, -py_round(min_y), JUMP_CODE);
    pec_encode(f, pattern);
    let length = ((f.len() - start) as u32).to_le_bytes();
    patch(f, start + 2, &length[..3]);
}

const JUMP_CODE: i64 = 0b0001_0000;
const TRIM_CODE: i64 = 0b0010_0000;

fn write_long(f: &mut Vec<u8>, value: i64, flag: i64) {
    let v = (value & 0x0FFF) | 0x8000 | (flag << 8);
    f.extend_from_slice(&[(v >> 8) as u8, v as u8]);
}

/// `write_value` for a stitch: one byte when it fits in seven bits, else two.
fn write_short(f: &mut Vec<u8>, value: i64) {
    if -64 < value && value < 63 {
        f.push((value & 0x7F) as u8);
    } else {
        write_long(f, value, 0);
    }
}

/// `pec_encode`
fn pec_encode(f: &mut Vec<u8>, pattern: &EmbPattern) {
    let mut color_two = true;
    let mut jumping = true;
    let mut init = true;
    let (mut xx, mut yy) = (0, 0);
    for stitch in &pattern.stitches {
        let (dx, dy) = step(stitch.x, stitch.y, &mut xx, &mut yy);
        match stitch.flags() {
            STITCH => {
                if jumping {
                    if dx != 0 && dy != 0 {
                        f.extend_from_slice(&[0, 0]);
                    }
                    jumping = false;
                }
                write_short(f, dx);
                write_short(f, dy);
            }
            JUMP => {
                jumping = true;
                let flag = if init { JUMP_CODE } else { TRIM_CODE };
                write_long(f, dx, flag);
                write_long(f, dy, flag);
            }
            COLOR_CHANGE => {
                if jumping {
                    f.extend_from_slice(&[0, 0]);
                    jumping = false;
                }
                f.extend_from_slice(&[0xFE, 0xB0, if color_two { 2 } else { 1 }]);
                color_two = !color_two;
            }
            END => {
                f.push(0xFF);
                break;
            }
            // STOP is a duplicate colour by now; every jump is a trim.
            _ => {}
        }
        init = false;
    }
}

/// `PecGraphics.blank`: a rounded frame.
fn blank_icon() -> Icon {
    let mut icon = [0u8; ICON_STRIDE * ICON_HEIGHT];
    let mut row = |y: usize, first: u8, middle: u8, last: u8| {
        let row = &mut icon[y * ICON_STRIDE..(y + 1) * ICON_STRIDE];
        row.fill(middle);
        row[0] = first;
        row[ICON_STRIDE - 1] = last;
    };
    for y in 4..34 {
        row(y, 0x02, 0, 0x40);
    }
    for (a, b, first, middle, last) in [(1, 36, 0xF0, 0xFF, 0x0F), (2, 35, 0x08, 0, 0x10), (3, 34, 0x04, 0, 0x20)] {
        row(a, first, middle, last);
        row(b, first, middle, last);
    }
    icon
}

/// `draw_scaled`: mark the needle points, fitted to the icon less `buffer` pixels.
fn draw_scaled<'a>(bounds: Bounds, stitches: impl Iterator<Item = &'a EmbStitch>, icon: &mut Icon, buffer: f64) {
    let (left, top, right, bottom) = bounds;
    let or_one = |v: f64| if v == 0.0 { 1.0 } else { v };
    let (w, h) = ((ICON_STRIDE * 8) as f64, ICON_HEIGHT as f64);
    let scale = ((w - buffer) / or_one(right - left)).min((h - buffer) / or_one(bottom - top));
    let translate_x = -((right + left) / 2.0) * scale + w / 2.0;
    let translate_y = -((bottom + top) / 2.0) * scale + h / 2.0;
    for s in stitches {
        let x = (s.x * scale + translate_x).floor();
        let y = (s.y * scale + translate_y).floor();
        if x >= 0.0 && y >= 0.0 && x < w && y < h {
            icon[y as usize * ICON_STRIDE + x as usize / 8] |= 1 << (x as usize % 8);
        }
    }
}

/// `write_pec_graphics`: the whole design, then each colour block.
fn write_pec_icons(f: &mut Vec<u8>, pattern: &EmbPattern, bounds: Bounds) {
    let mut icon = blank_icon();
    draw_scaled(bounds, pattern.stitches.iter().filter(|s| s.flags() == STITCH), &mut icon, 4.0);
    f.extend_from_slice(&icon);
    for block in pattern.stitches.split_inclusive(|s| s.flags() == COLOR_CHANGE) {
        let mut icon = blank_icon();
        draw_scaled(bounds, block.iter().filter(|s| s.command == STITCH), &mut icon, 5.0);
        f.extend_from_slice(&icon);
    }
}

/// The Brother colour a PES file will name for each thread, for display.
pub fn brother_threads(threads: &[EmbThread]) -> Vec<Option<EmbThread>> {
    let set = get_pec_thread_set();
    build_unique_palette(set.clone(), threads).into_iter().map(|i| i.and_then(|i| set[i].clone())).collect()
}
