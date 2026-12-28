//! Tajima DST writer (port of pystitch `DstWriter.py`).
//!
//! A 512-byte text header, then three bytes per record: moves of up to ±121
//! (1/10 mm) in balanced ternary. The format holds no thread colours, only the
//! points where the machine stops for a colour change. A trim is written as a
//! run of small jumps that cancel out.

use crate::constants::*;
use crate::pattern::EmbPattern;
use crate::write_helper::*;
use crate::FormatError;

pub const SEQUIN_CONTINGENCY: u32 = CONTINGENCY_SEQUIN_UTILIZE;
pub const FULL_JUMP: bool = false;
pub const ROUND: bool = true;
pub const MAX_JUMP_DISTANCE: f64 = 121.0;
pub const MAX_STITCH_DISTANCE: f64 = 121.0;

const HEADER_SIZE: usize = 512;

/// `encode_record`
fn encode_record(x: i64, y: i64, flags: u32) -> Result<[u8; 3], FormatError> {
    /// One axis as balanced ternary: `(threshold, step, (byte, bit) for +, (byte, bit) for -)`.
    type Digit = (i64, i64, (usize, u8), (usize, u8));
    const X: [Digit; 5] =
        [(40, 81, (2, 2), (2, 3)), (13, 27, (1, 2), (1, 3)), (4, 9, (0, 2), (0, 3)), (1, 3, (1, 0), (1, 1)), (0, 1, (0, 0), (0, 1))];
    const Y: [Digit; 5] =
        [(40, 81, (2, 5), (2, 4)), (13, 27, (1, 5), (1, 4)), (4, 9, (0, 5), (0, 4)), (1, 3, (1, 7), (1, 6)), (0, 1, (0, 7), (0, 6))];
    let mut b = [0u8; 3];
    match flags {
        STITCH | JUMP | SEQUIN_EJECT => {
            b[2] = if flags == STITCH { 0b0000_0011 } else { 0b1000_0011 };
            // y is flipped
            for (mut v, digits) in [(x, X), (-y, Y)] {
                for (threshold, step, plus, minus) in digits {
                    if v > threshold {
                        b[plus.0] |= 1 << plus.1;
                        v -= step;
                    } else if v < -threshold {
                        b[minus.0] |= 1 << minus.1;
                        v += step;
                    }
                }
                if v != 0 {
                    return Err(FormatError::Write("a DST move is longer than 12.1 mm".to_string()));
                }
            }
        }
        COLOR_CHANGE | STOP => b[2] = 0b1100_0011,
        END => b[2] = 0b1111_0011,
        SEQUIN_MODE => b[2] = 0b0100_0011,
        _ => {}
    }
    Ok(b)
}

/// The `LA:` field. It is 16 characters wide and the fields after it are found
/// by position, so a longer name is cut and anything but printable ASCII
/// replaced. (pystitch writes the name as it is, which shifts the header.)
fn label(name: &str) -> String {
    name.chars().take(16).map(|c| if c == ' ' || c.is_ascii_graphic() { c } else { '_' }).collect()
}

/// `DstWriter.write`. `trim_at` is the number of jumps that make a trim (3).
pub fn write(pattern: &EmbPattern, trim_at: usize) -> Result<Vec<u8>, FormatError> {
    let bounds = pattern.bounds();
    let Some(last) = pattern.stitches.last().filter(|_| [bounds.0, bounds.1, bounds.2, bounds.3].iter().all(|v| v.is_finite())) else {
        return Err(FormatError::Write("the pattern is empty or has non-finite coordinates".to_string()));
    };
    let extent = |v: f64| v.abs() as i64;
    let signed = |v: i64| if v >= 0 { format!("+{v:5}") } else { format!("-{:5}", -v) };
    let mut f: Vec<u8> = Vec::with_capacity(HEADER_SIZE + pattern.stitches.len() * 3);
    let header = format!(
        "LA:{:<16}\rST:{:7}\rCO:{:3}\r+X:{:5}\r-X:{:5}\r+Y:{:5}\r-Y:{:5}\rAX:{}\rAY:{}\rMX:+{:5}\rMY:+{:5}\rPD:******\r\x1a",
        label(pattern.get_metadata("name").unwrap_or("Untitled")),
        pattern.count_stitches(),
        pattern.count_color_changes() + pattern.count_stitch_commands(STOP),
        extent(bounds.2),
        extent(bounds.0),
        extent(bounds.3),
        extent(bounds.1),
        signed(last.x as i64),
        signed(-(last.y as i64)),
        0,
        0,
    );
    f.extend_from_slice(header.as_bytes());
    f.resize(HEADER_SIZE, b' ');

    let (mut xx, mut yy) = (0, 0);
    for stitch in &pattern.stitches {
        let data = stitch.flags();
        let (dx, dy) = step(stitch.x, stitch.y, &mut xx, &mut yy);
        if data == TRIM {
            let mut delta = -4;
            f.extend(encode_record(-delta / 2, -delta / 2, JUMP)?);
            for _ in 1..trim_at.saturating_sub(1) {
                f.extend(encode_record(delta, delta, JUMP)?);
                delta = -delta;
            }
            f.extend(encode_record(delta / 2, delta / 2, JUMP)?);
        } else {
            f.extend(encode_record(dx, dy, data)?);
        }
    }
    Ok(f)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_round_trip() {
        // Decode as DstReader does: each bit carries its place value.
        for v in -121..=121i64 {
            let b = encode_record(v, -v, STITCH).unwrap();
            let bit = |byte: usize, bit: u8| ((b[byte] >> bit) & 1) as i64;
            let x = 81 * (bit(2, 2) - bit(2, 3)) + 27 * (bit(1, 2) - bit(1, 3)) + 9 * (bit(0, 2) - bit(0, 3)) + 3 * (bit(1, 0) - bit(1, 1)) + bit(0, 0) - bit(0, 1);
            let y = 81 * (bit(2, 5) - bit(2, 4)) + 27 * (bit(1, 5) - bit(1, 4)) + 9 * (bit(0, 5) - bit(0, 4)) + 3 * (bit(1, 7) - bit(1, 6)) + bit(0, 7) - bit(0, 6);
            assert_eq!((x, y), (v, v));
        }
        assert!(encode_record(122, 0, STITCH).is_err());
    }

    #[test]
    fn label_keeps_its_width() {
        assert_eq!(label("a very long design name"), "a very long desi");
        assert_eq!(label("みかん cat"), "___ cat");
    }
}
