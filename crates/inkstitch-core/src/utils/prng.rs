//! Reproducible, counter-mode pseudo-random numbers.
//!
//! Exact port of Ink/Stitch `lib/utils/prng.py` (GPL-3.0-or-later, © Ink/Stitch
//! authors). A "seed" is a slash-joined string; each drawing hashes the seed
//! with BLAKE2s-256 and slices the digest into eight big-endian `u32`s, which
//! are divided by `2**32 - 1` to give floats in `[0, 1]`.
//!
//! Python's functions are variadic (`uniform_floats(seed, "phase")`) and join
//! their arguments with [`join_args`]. Here every function takes the already
//! joined seed, so the Python call above becomes
//! `uniform_floats(&join_args(&[&seed, &"phase"]))`. Because joining is
//! associative this is always equivalent.
//!
//! **Floats in seeds:** Python stringifies with `str(x)`. Integers and strings
//! format identically in Rust, floats do not (`1.0` vs `1`). Wrap floats in
//! [`PyFloat`] when they are part of a seed.

use std::fmt::{self, Display, Write as _};

pub const MAX_UNIFORM_INT: u32 = u32::MAX;

/// `prng.join_args(*args)`: `"/".join(str(x) for x in args)`.
pub fn join_args(args: &[&dyn Display]) -> String {
    let mut s = String::new();
    for (i, a) in args.iter().enumerate() {
        if i > 0 {
            s.push('/');
        }
        let _ = write!(s, "{a}");
    }
    s
}

/// Convenience for the very common `prng.join_args(seed, i)`.
pub fn join_seed<T: Display>(seed: &str, part: T) -> String {
    format!("{seed}/{part}")
}

/// Displays an `f64` the way Python's `str(float)` does (`1.0`, `0.1`,
/// `1e-05`, `1e+16`, `inf`, `nan`), for use in seeds.
#[derive(Copy, Clone, Debug)]
pub struct PyFloat(pub f64);

impl Display for PyFloat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&py_float_str(self.0))
    }
}

/// Python `repr(float)` / `str(float)`.
pub fn py_float_str(v: f64) -> String {
    if v.is_nan() {
        return "nan".into();
    }
    if v.is_infinite() {
        return if v > 0.0 { "inf".into() } else { "-inf".into() };
    }
    if v == 0.0 {
        return if v.is_sign_negative() { "-0.0".into() } else { "0.0".into() };
    }
    // Shortest round-trip digits and decimal exponent, e.g. "1.2345e-7".
    let sci = format!("{:e}", v.abs());
    let (mantissa, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let digits: String = mantissa.chars().filter(|c| c.is_ascii_digit()).collect();
    let sign = if v < 0.0 { "-" } else { "" };
    // repr uses format code 'r': exponent notation if exp < -4 or exp >= 16.
    if !(-4..16).contains(&exp) {
        let mut m = String::new();
        m.push_str(&digits[..1]);
        if digits.len() > 1 {
            m.push('.');
            m.push_str(&digits[1..]);
        }
        let esign = if exp < 0 { '-' } else { '+' };
        return format!("{sign}{m}e{esign}{:02}", exp.abs());
    }
    let mut out = String::from(sign);
    if exp < 0 {
        out.push_str("0.");
        for _ in 0..(-exp - 1) {
            out.push('0');
        }
        out.push_str(&digits);
    } else {
        let int_len = exp as usize + 1;
        if digits.len() <= int_len {
            out.push_str(&digits);
            for _ in digits.len()..int_len {
                out.push('0');
            }
            out.push_str(".0");
        } else {
            out.push_str(&digits[..int_len]);
            out.push('.');
            out.push_str(&digits[int_len..]);
        }
    }
    out
}

/// `prng.uniform_ints(seed)`: eight uniformly random `u32`s determined by the seed.
pub fn uniform_ints(seed: &str) -> [u32; 8] {
    let digest = blake2s_256(seed.as_bytes());
    let mut out = [0u32; 8];
    for (i, chunk) in digest.chunks_exact(4).enumerate() {
        // Python reads 8 hex digits at a time: big-endian.
        out[i] = u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
    }
    out
}

/// `prng.uniform_floats(seed)`: eight floats in `[0, 1]`.
pub fn uniform_floats(seed: &str) -> [f64; 8] {
    let ints = uniform_ints(seed);
    let mut out = [0.0; 8];
    for i in 0..8 {
        out[i] = ints[i] as f64 / MAX_UNIFORM_INT as f64;
    }
    out
}

/// `prng.n_uniform_floats(n, seed)`: `n` floats in `[0, 1]` (blocks `seed/0`, `seed/1`, …).
pub fn n_uniform_floats(n: usize, seed: &str) -> Vec<f64> {
    let mut out = Vec::with_capacity(n + 8);
    let n_blocks = n.div_ceil(8);
    for x in 0..n_blocks {
        out.extend_from_slice(&uniform_floats(&join_seed(seed, x)));
    }
    out.truncate(n);
    out
}

/// `prng.iter_uniform_floats(seed)`: infinite stream of floats in `[0, 1]`.
pub fn iter_uniform_floats(seed: &str) -> UniformFloats {
    UniformFloats { seed: seed.to_string(), block: 0, buf: [0.0; 8], pos: 8 }
}

/// Iterator returned by [`iter_uniform_floats`].
#[derive(Clone, Debug)]
pub struct UniformFloats {
    seed: String,
    block: u64,
    buf: [f64; 8],
    pos: usize,
}

impl Iterator for UniformFloats {
    type Item = f64;
    #[inline]
    fn next(&mut self) -> Option<f64> {
        if self.pos >= 8 {
            self.buf = uniform_floats(&join_seed(&self.seed, self.block));
            self.block += 1;
            self.pos = 0;
        }
        let v = self.buf[self.pos];
        self.pos += 1;
        Some(v)
    }
}

// ---------------------------------------------------------------------------
// BLAKE2s-256 (RFC 7693), unkeyed. Small enough not to need a dependency.

const IV: [u32; 8] = [
    0x6A09E667, 0xBB67AE85, 0x3C6EF372, 0xA54FF53A, 0x510E527F, 0x9B05688C, 0x1F83D9AB, 0x5BE0CD19,
];

const SIGMA: [[usize; 16]; 10] = [
    [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
    [14, 10, 4, 8, 9, 15, 13, 6, 1, 12, 0, 2, 11, 7, 5, 3],
    [11, 8, 12, 0, 5, 2, 15, 13, 10, 14, 3, 6, 7, 1, 9, 4],
    [7, 9, 3, 1, 13, 12, 11, 14, 2, 6, 5, 10, 4, 0, 15, 8],
    [9, 0, 5, 7, 2, 4, 10, 15, 14, 1, 11, 12, 6, 8, 3, 13],
    [2, 12, 6, 10, 0, 11, 8, 3, 4, 13, 7, 5, 15, 14, 1, 9],
    [12, 5, 1, 15, 14, 13, 4, 10, 0, 7, 6, 3, 9, 2, 8, 11],
    [13, 11, 7, 14, 12, 1, 3, 9, 5, 0, 15, 4, 8, 6, 2, 10],
    [6, 15, 14, 9, 11, 3, 0, 8, 12, 2, 13, 7, 1, 4, 10, 5],
    [10, 2, 8, 4, 7, 6, 1, 5, 15, 11, 9, 14, 3, 12, 13, 0],
];

fn compress(h: &mut [u32; 8], block: &[u8; 64], t: u64, last: bool) {
    let mut m = [0u32; 16];
    for (i, c) in block.chunks_exact(4).enumerate() {
        m[i] = u32::from_le_bytes([c[0], c[1], c[2], c[3]]);
    }
    let mut v = [0u32; 16];
    v[..8].copy_from_slice(h);
    v[8..].copy_from_slice(&IV);
    v[12] ^= t as u32;
    v[13] ^= (t >> 32) as u32;
    if last {
        v[14] = !v[14];
    }
    #[inline(always)]
    fn g(v: &mut [u32; 16], a: usize, b: usize, c: usize, d: usize, x: u32, y: u32) {
        v[a] = v[a].wrapping_add(v[b]).wrapping_add(x);
        v[d] = (v[d] ^ v[a]).rotate_right(16);
        v[c] = v[c].wrapping_add(v[d]);
        v[b] = (v[b] ^ v[c]).rotate_right(12);
        v[a] = v[a].wrapping_add(v[b]).wrapping_add(y);
        v[d] = (v[d] ^ v[a]).rotate_right(8);
        v[c] = v[c].wrapping_add(v[d]);
        v[b] = (v[b] ^ v[c]).rotate_right(7);
    }
    for s in &SIGMA {
        g(&mut v, 0, 4, 8, 12, m[s[0]], m[s[1]]);
        g(&mut v, 1, 5, 9, 13, m[s[2]], m[s[3]]);
        g(&mut v, 2, 6, 10, 14, m[s[4]], m[s[5]]);
        g(&mut v, 3, 7, 11, 15, m[s[6]], m[s[7]]);
        g(&mut v, 0, 5, 10, 15, m[s[8]], m[s[9]]);
        g(&mut v, 1, 6, 11, 12, m[s[10]], m[s[11]]);
        g(&mut v, 2, 7, 8, 13, m[s[12]], m[s[13]]);
        g(&mut v, 3, 4, 9, 14, m[s[14]], m[s[15]]);
    }
    for i in 0..8 {
        h[i] ^= v[i] ^ v[i + 8];
    }
}

/// Unkeyed BLAKE2s with a 32-byte digest (Python `hashlib.blake2s(data).digest()`).
pub fn blake2s_256(data: &[u8]) -> [u8; 32] {
    let mut h = IV;
    h[0] ^= 0x0101_0020; // digest length 32, no key, fanout 1, depth 1
    let mut offset = 0usize;
    // All blocks but the last (the last block is never empty unless data is).
    while data.len() - offset > 64 {
        let mut block = [0u8; 64];
        block.copy_from_slice(&data[offset..offset + 64]);
        offset += 64;
        compress(&mut h, &block, offset as u64, false);
    }
    let mut block = [0u8; 64];
    let rest = &data[offset..];
    block[..rest.len()].copy_from_slice(rest);
    compress(&mut h, &block, data.len() as u64, true);
    let mut out = [0u8; 32];
    for (i, w) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&w.to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    #[test]
    fn blake2s_vectors() {
        // python3 -c "from hashlib import blake2s; print(blake2s(b'...').hexdigest())"
        assert_eq!(hex(&blake2s_256(b"")), "69217a3079908094e11121d042354a7c1f55b6482ca1a51e1b250dfd1ed0eef9");
        assert_eq!(hex(&blake2s_256(b"abc")), "508c5e8c327c14e2e1a72ba34eeb452f37458b209ed63a294d999b4c86675982");
    }

    /// Reference values from the Python implementation
    /// (`../inkstitch-scratch/foundations/prng_ref.py`).
    #[test]
    fn matches_python() {
        let seed = join_args(&[&"path123", &"phase"]);
        assert_eq!(seed, "path123/phase");
        assert_eq!(
            uniform_ints(&seed),
            [1437748345, 425564677, 1366493794, 127255527, 3010906492, 1611274394, 1062905336, 1559294090]
        );
        assert_eq!(
            uniform_floats(&seed),
            [
                0.3347518726565763,
                0.09908449768533104,
                0.31816162968011613,
                0.029628986266820923,
                0.7010312966771962,
                0.3751540543453661,
                0.24747693358163278,
                0.3630514467049044
            ]
        );
        let expected = [
            0.5066960266574044,
            0.9626305729529426,
            0.37388979372891823,
            0.6307271501586603,
            0.5738843759926698,
            0.7125115184375345,
            0.22061174717280355,
            0.5986584754657602,
            0.3228821636463707,
            0.7216871652569825,
            0.840559038296472,
        ];
        assert_eq!(n_uniform_floats(11, &join_args(&[&"hello", &3])), expected);
        let stream: Vec<f64> = iter_uniform_floats("hello/3").take(11).collect();
        assert_eq!(stream, expected);
        // exactly one block and multi-block inputs; floats formatted like Python's str()
        assert_eq!(
            uniform_ints(&"x".repeat(64)),
            [3242111499, 2243024551, 760393585, 1948908628, 3939263486, 3454085467, 653326885, 467465230]
        );
        assert_eq!(
            uniform_ints(&join_args(&[&"y".repeat(130), &PyFloat(1.0), &PyFloat(1e-5)])),
            [1845898320, 4096009305, 315856448, 606973561, 1206508273, 2195449050, 503038558, 4022992787]
        );
    }

    #[test]
    fn python_float_str() {
        for (v, s) in [
            (1.0, "1.0"),
            (0.1, "0.1"),
            (-2.5, "-2.5"),
            (1e-5, "1e-05"),
            (0.0001, "0.0001"),
            (1e16, "1e+16"),
            (1234567890123456.0, "1234567890123456.0"),
            (1.5e-7, "1.5e-07"),
            (100.0, "100.0"),
            (9.448818897637794, "9.448818897637794"),
            (1.2345e22, "1.2345e+22"),
        ] {
            assert_eq!(py_float_str(v), s);
        }
    }
}
