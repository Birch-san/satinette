//! Byte writers shared by the formats (port of pystitch `WriteHelper.py`).
//! Values are truncated to the field's width, as there.

#[inline]
pub(crate) fn write_int_8(f: &mut Vec<u8>, value: i64) {
    f.push((value & 0xFF) as u8);
}

#[inline]
pub(crate) fn write_int_16le(f: &mut Vec<u8>, value: i64) {
    f.extend_from_slice(&(value as u16).to_le_bytes());
}

#[inline]
pub(crate) fn write_int_16be(f: &mut Vec<u8>, value: i64) {
    f.extend_from_slice(&(value as u16).to_be_bytes());
}

#[inline]
pub(crate) fn write_int_24be(f: &mut Vec<u8>, value: i64) {
    f.extend_from_slice(&(value as u32).to_be_bytes()[1..]);
}

#[inline]
pub(crate) fn write_int_32le(f: &mut Vec<u8>, value: i64) {
    f.extend_from_slice(&(value as u32).to_le_bytes());
}

#[inline]
pub(crate) fn write_int_32be(f: &mut Vec<u8>, value: i64) {
    f.extend_from_slice(&(value as u32).to_be_bytes());
}

#[inline]
pub(crate) fn write_float_32le(f: &mut Vec<u8>, value: f64) {
    f.extend_from_slice(&(value as f32).to_le_bytes());
}

/// Overwrite bytes written earlier as a placeholder.
pub(crate) fn patch(f: &mut [u8], at: usize, bytes: &[u8]) {
    f[at..at + bytes.len()].copy_from_slice(bytes);
}

/// Python 3 `int(round(x))` (round half to even).
#[inline]
pub(crate) fn py_round(x: f64) -> i64 {
    x.round_ties_even() as i64
}

/// The whole-unit move to `(x, y)` from the running position, which advances
/// by the rounded amount so that rounding never accumulates.
#[inline]
pub(crate) fn step(x: f64, y: f64, xx: &mut i64, yy: &mut i64) -> (i64, i64) {
    let dx = py_round(x - *xx as f64);
    let dy = py_round(y - *yy as f64);
    *xx += dx;
    *yy += dy;
    (dx, dy)
}
