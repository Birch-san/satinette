//! Husqvarna Viking / Pfaff VP3 writer (port of pystitch `Vp3Writer.py`).
//! Holds thread colours as RGB. It has no jump command: a move longer than a
//! short stitch is written as a long one, and the machine works out the rest.

use crate::constants::*;
use crate::pattern::{EmbPattern, EmbStitch};
use crate::thread::EmbThread;
use crate::write_helper::*;
use crate::FormatError;

pub const SEQUIN_CONTINGENCY: u32 = CONTINGENCY_SEQUIN_JUMP;
pub const FULL_JUMP: bool = false;
pub const MAX_JUMP_DISTANCE: f64 = 3200.0;
pub const MAX_STITCH_DISTANCE: f64 = 255.0;

const PRODUCER: &str = "Produced by     Software Ltd";

fn write_string_8(f: &mut Vec<u8>, s: &str) {
    write_int_16be(f, s.chars().count() as i64);
    f.extend_from_slice(s.as_bytes());
}

fn write_string_16(f: &mut Vec<u8>, s: &str) {
    write_int_16be(f, s.chars().count() as i64 * 2);
    f.extend(s.encode_utf16().flat_map(u16::to_be_bytes));
}

/// A 32-bit length to be filled in by [`close_block`].
fn open_block(f: &mut Vec<u8>, tag: &[u8]) -> usize {
    f.extend_from_slice(tag);
    write_int_32be(f, 0);
    f.len() - 4
}

fn close_block(f: &mut [u8], at: usize) {
    let length = (f.len() - at - 4) as u32;
    patch(f, at, &length.to_be_bytes());
}

/// `get_as_colorblocks`: a block starts with the colour change that opens it.
fn color_blocks(pattern: &EmbPattern) -> Vec<(&[EmbStitch], EmbThread)> {
    let mut blocks = Vec::new();
    let mut start = 0;
    for (i, s) in pattern.stitches.iter().enumerate() {
        if s.flags() == COLOR_CHANGE {
            blocks.push((&pattern.stitches[start..i], pattern.get_thread_or_filler(blocks.len())));
            start = i;
        }
    }
    blocks.push((&pattern.stitches[start..], pattern.get_thread_or_filler(blocks.len())));
    blocks
}

/// `Vp3Writer.write`
pub fn write(pattern: &mut EmbPattern) -> Result<Vec<u8>, FormatError> {
    pattern.fix_color_count();
    let bounds = pattern.bounds();
    if pattern.stitches.is_empty() || ![bounds.0, bounds.1, bounds.2, bounds.3].iter().all(|v| v.is_finite()) {
        return Err(FormatError::Write("the pattern is empty or has non-finite coordinates".to_string()));
    }
    let blocks = color_blocks(pattern);
    if blocks.len() > 255 {
        return Err(FormatError::TooManyColorChanges(blocks.len()));
    }

    let mut f = Vec::with_capacity(pattern.stitches.len() * 3 + 1024);
    f.extend_from_slice(b"%vsm%\0");
    write_string_16(&mut f, PRODUCER);
    let file_block = open_block(&mut f, b"\x00\x02\x00");
    write_string_16(&mut f, "");
    write_int_32be(&mut f, (bounds.2 * 100.0) as i64); // right
    write_int_32be(&mut f, (bounds.1 * -100.0) as i64); // -top
    write_int_32be(&mut f, (bounds.0 * 100.0) as i64); // left
    write_int_32be(&mut f, (bounds.3 * -100.0) as i64); // -bottom
    write_int_32be(&mut f, (pattern.count_stitches() - pattern.count_stitch_commands(END)) as i64);
    f.extend_from_slice(&[0, blocks.len() as u8, 12, 0, 1]); // last: one design

    // write_design_block
    let design_block = open_block(&mut f, b"\x00\x03\x00");
    let (width, height) = (bounds.2 - bounds.0, bounds.3 - bounds.1);
    let (half_width, half_height) = (width / 2.0, height / 2.0);
    let (cx, cy) = (bounds.2 - half_width, bounds.3 - half_height);
    write_int_32be(&mut f, cx as i64 * 100);
    write_int_32be(&mut f, cy as i64 * -100);
    f.extend_from_slice(&[0, 0, 0]);
    write_int_32be(&mut f, half_width as i64 * -100);
    write_int_32be(&mut f, half_width as i64 * 100);
    write_int_32be(&mut f, half_height as i64 * -100);
    write_int_32be(&mut f, half_height as i64 * 100);
    write_int_32be(&mut f, width as i64 * 100);
    write_int_32be(&mut f, height as i64 * 100);
    write_string_16(&mut f, "");
    f.extend_from_slice(b"\x64\x64");
    write_int_32be(&mut f, 4096);
    write_int_32be(&mut f, 0);
    write_int_32be(&mut f, 0);
    write_int_32be(&mut f, 4096);
    f.extend_from_slice(b"xxPP\x01\x00");
    write_string_16(&mut f, PRODUCER);
    write_int_16be(&mut f, blocks.len() as i64);
    for (i, (stitches, thread)) in blocks.iter().enumerate() {
        write_color_block(&mut f, i == 0, (cx, cy), stitches, thread);
    }
    close_block(&mut f, design_block);
    close_block(&mut f, file_block);
    Ok(f)
}

fn write_color_block(f: &mut Vec<u8>, first: bool, center: (f64, f64), stitches: &[EmbStitch], thread: &EmbThread) {
    let block = open_block(f, b"\x00\x05\x00");
    let ends = stitches.first().zip(stitches.last());
    let last_pos = ends.map_or((0.0, 0.0), |(_, l)| (l.x, l.y));
    let first_pos = if first { (0.0, 0.0) } else { ends.map_or((0.0, 0.0), |(s, _)| (s.x, s.y)) };
    write_int_32be(f, (first_pos.0 - center.0) as i64 * 100);
    write_int_32be(f, -(first_pos.1 - center.1) as i64 * 100);

    // vp3_write_thread: one colour, no transition; no parts, no length, rayon 40
    f.extend_from_slice(b"\x01\x00");
    write_int_24be(f, thread.color as i64);
    f.extend_from_slice(b"\x00\x00\x00\x05\x28");
    write_string_8(f, thread.catalog_number.as_deref().unwrap_or(""));
    write_string_8(f, &thread.description.clone().unwrap_or_else(|| thread.hex_color()));
    write_string_8(f, thread.brand.as_deref().unwrap_or(""));

    write_int_32be(f, (last_pos.0 - first_pos.0) as i64 * 100);
    write_int_32be(f, -(last_pos.1 - first_pos.1) as i64 * 100);
    write_stitches(f, stitches, first_pos);
    write_int_8(f, 0);
    close_block(f, block);
}

fn write_stitches(f: &mut Vec<u8>, stitches: &[EmbStitch], start: (f64, f64)) {
    let block = open_block(f, b"\x00\x01\x00");
    f.extend_from_slice(b"\x0A\xF6\x00");
    let (mut last_x, mut last_y) = start;
    for stitch in stitches {
        match stitch.flags() {
            // The machine does not trim by itself, so the end is a trim too.
            END => {
                f.extend_from_slice(b"\x80\x03");
                break;
            }
            TRIM => f.extend_from_slice(b"\x80\x03"),
            STITCH => {
                let dx = py_round(stitch.x - last_x);
                let dy = py_round(stitch.y - last_y);
                last_x += dx as f64;
                last_y += dy as f64;
                if dx.abs() <= 127 && dy.abs() <= 127 && stitch.command & FLAGS_MASK == 0 {
                    write_int_8(f, dx);
                    write_int_8(f, dy);
                } else {
                    f.extend_from_slice(b"\x80\x01");
                    write_int_16be(f, dx);
                    write_int_16be(f, dy);
                    f.extend_from_slice(b"\x80\x02");
                }
            }
            _ => {}
        }
    }
    close_block(f, block);
}
