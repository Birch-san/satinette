//! Singer XXX writer (port of pystitch `XxxWriter.py`). Holds thread colours
//! as RGB.

use crate::constants::*;
use crate::pattern::EmbPattern;
use crate::write_helper::*;
use crate::FormatError;

pub const FULL_JUMP: bool = false;
pub const ROUND: bool = true;
pub const MAX_JUMP_DISTANCE: f64 = 124.0;
pub const MAX_STITCH_DISTANCE: f64 = 124.0;

fn zeros(f: &mut Vec<u8>, count: usize) {
    f.resize(f.len() + count, 0);
}

/// `XxxWriter.write`
pub fn write(pattern: &EmbPattern) -> Result<Vec<u8>, FormatError> {
    let bounds = pattern.bounds();
    let Some(last) = pattern.stitches.last() else {
        return Err(FormatError::Write("the pattern is empty".to_string()));
    };
    let mut f = Vec::with_capacity(0x100 + pattern.stitches.len() * 2 + 100);
    // write_xxx_header_b
    zeros(&mut f, 0x17);
    write_int_32le(&mut f, pattern.stitches.len() as i64 - 1); // END is not counted
    zeros(&mut f, 0x0C);
    write_int_32le(&mut f, pattern.threadlist.len() as i64);
    write_int_16le(&mut f, 0);
    write_int_16le(&mut f, (bounds.2 - bounds.0) as i64);
    write_int_16le(&mut f, (bounds.3 - bounds.1) as i64);
    write_int_16le(&mut f, last.x as i64);
    write_int_16le(&mut f, -last.y as i64);
    write_int_16le(&mut f, -bounds.0 as i64);
    write_int_16le(&mut f, bounds.3 as i64);
    zeros(&mut f, 0x42 + 2 + 2 + 0x73);
    write_int_16le(&mut f, 0x20);
    zeros(&mut f, 0x08);

    let end_of_stitches = f.len();
    write_int_32le(&mut f, 0);
    let (mut xx, mut yy) = (0, 0);
    for stitch in &pattern.stitches {
        let (dx, dy) = step(stitch.x, stitch.y, &mut xx, &mut yy);
        let command = match stitch.flags() {
            END => break,
            STITCH if dx.abs() < 124 && dy.abs() < 124 => {
                write_int_8(&mut f, dx);
                write_int_8(&mut f, -dy);
                continue;
            }
            STITCH => {
                write_int_8(&mut f, 0x7D);
                write_int_16le(&mut f, dx);
                write_int_16le(&mut f, -dy);
                continue;
            }
            COLOR_CHANGE | STOP => 0x08,
            TRIM => 0x03,
            JUMP => 0x01,
            _ => continue,
        };
        f.extend_from_slice(&[0x7F, command]);
        write_int_8(&mut f, dx);
        write_int_8(&mut f, -dy);
    }
    let end = (f.len() as u32).to_le_bytes();
    patch(&mut f, end_of_stitches, &end);
    f.extend_from_slice(&[0x7F, 0x7F, 0x02, 0x14]);
    // write_xxx_colors
    zeros(&mut f, 2);
    for t in &pattern.threadlist {
        f.extend_from_slice(&[0, t.red(), t.green(), t.blue()]);
    }
    zeros(&mut f, 4 * 21usize.saturating_sub(pattern.threadlist.len()));
    write_int_32le(&mut f, 0xFFFF_FF00);
    f.extend_from_slice(&[0, 1]);
    Ok(f)
}
