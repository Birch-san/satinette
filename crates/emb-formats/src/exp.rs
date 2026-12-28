//! Melco / Bernina EXP writer (port of pystitch `ExpWriter.py`). No header and
//! no thread colours, only the points where the machine stops for a change.

use crate::constants::*;
use crate::pattern::EmbPattern;
use crate::write_helper::*;

pub const SEQUIN_CONTINGENCY: u32 = CONTINGENCY_SEQUIN_JUMP;
pub const FULL_JUMP: bool = true;
pub const ROUND: bool = true;
pub const MAX_JUMP_DISTANCE: f64 = 127.0;
pub const MAX_STITCH_DISTANCE: f64 = 127.0;

/// `ExpWriter.write`
pub fn write(pattern: &EmbPattern) -> Vec<u8> {
    let mut f = Vec::with_capacity(pattern.stitches.len() * 2);
    let (mut xx, mut yy) = (0, 0);
    for stitch in &pattern.stitches {
        let (dx, dy) = step(stitch.x, stitch.y, &mut xx, &mut yy);
        match stitch.flags() {
            STITCH => {
                write_int_8(&mut f, dx);
                write_int_8(&mut f, -dy);
            }
            JUMP => {
                f.extend_from_slice(b"\x80\x04");
                write_int_8(&mut f, dx);
                write_int_8(&mut f, -dy);
            }
            TRIM => f.extend_from_slice(b"\x80\x80\x07\x00"),
            COLOR_CHANGE | STOP => f.extend_from_slice(b"\x80\x01\x00\x00"),
            _ => {}
        }
    }
    f
}
