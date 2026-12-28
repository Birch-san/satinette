//! CPython's hashes of numbers and pairs, and the iteration order of its
//! `set`: networkx hands node sets around, so some of Ink/Stitch's ties are
//! broken by the order in which a `set` of points iterates.

/// `hash(int)` for the small integers used as coordinates.
fn py_hash_int(n: i64) -> u64 {
    const MODULUS: i64 = (1 << 61) - 1;
    let mut h = n.abs() % MODULUS;
    if n < 0 {
        h = -h;
    }
    if h == -1 {
        h = -2;
    }
    h as u64
}

/// `hash(float)` (`_Py_HashDouble`): the value modulo the prime 2^61 - 1.
fn py_hash_float(v: f64) -> u64 {
    const BITS: u32 = 61;
    const MODULUS: u64 = (1 << BITS) - 1;
    if !v.is_finite() || v == 0.0 {
        return if v.is_infinite() { if v > 0.0 { 314159 } else { (-314159i64) as u64 } } else { 0 };
    }
    // |v| = mantissa * 2^exponent
    let bits = v.abs().to_bits();
    let raw = (bits >> 52) as i64;
    let fraction = bits & ((1 << 52) - 1);
    let (mantissa, exponent) = if raw == 0 { (fraction, -1074) } else { (fraction | (1 << 52), raw - 1075) };
    let e = exponent.rem_euclid(BITS as i64) as u32;
    // multiplying by 2^e modulo 2^61 - 1 is a rotation
    let m = mantissa % MODULUS;
    let h = if e == 0 { m } else { ((m << e) & MODULUS) | (m >> (BITS - e)) };
    let h = if v < 0.0 { -(h as i64) } else { h as i64 };
    (if h == -1 { -2 } else { h }) as u64
}

/// `hash((x, y))` for a tuple of two ints (CPython ≥ 3.8, 64-bit: xxHash-based).
pub fn py_hash_tuple2(x: i64, y: i64) -> u64 {
    py_hash_pair(py_hash_int(x), py_hash_int(y))
}

/// `hash((x, y))` for a tuple of two floats.
pub fn py_hash_float_tuple2(x: f64, y: f64) -> u64 {
    py_hash_pair(py_hash_float(x), py_hash_float(y))
}

/// `hash` of a tuple of two items with these hashes.
fn py_hash_pair(a: u64, b: u64) -> u64 {
    const P1: u64 = 11400714785074694791;
    const P2: u64 = 14029467366897019727;
    const P5: u64 = 2870177450012600261;
    let mut acc = P5;
    for lane in [a, b] {
        acc = acc.wrapping_add(lane.wrapping_mul(P2));
        acc = acc.rotate_left(31);
        acc = acc.wrapping_mul(P1);
    }
    acc = acc.wrapping_add(2 ^ (P5 ^ 3527539));
    if acc == u64::MAX {
        return 1546275796;
    }
    acc
}

/// The iteration order of a CPython (3.12) `set` built by adding distinct
/// items with these hashes in this order (`setobject.c`: linear probing of 9
/// slots, then perturbed jumps; resize to 4× the used count when 3/5 full).
/// Returns indices into `hashes`.
pub fn py_set_order(hashes: &[u64]) -> Vec<usize> {
    const LINEAR_PROBES: usize = 9;
    const PERTURB_SHIFT: u32 = 5;

    fn insert(table: &mut [Option<usize>], hashes: &[u64], item: usize) {
        let mask = table.len() - 1;
        let hash = hashes[item];
        let mut perturb = hash;
        let mut i = (hash as usize) & mask;
        loop {
            let mut probes = if i + LINEAR_PROBES <= mask { LINEAR_PROBES } else { 0 };
            let mut j = i;
            loop {
                if table[j].is_none() {
                    table[j] = Some(item);
                    return;
                }
                if probes == 0 {
                    break;
                }
                probes -= 1;
                j += 1;
            }
            perturb >>= PERTURB_SHIFT;
            i = (i.wrapping_mul(5).wrapping_add(1).wrapping_add(perturb as usize)) & mask;
        }
    }

    let mut table: Vec<Option<usize>> = vec![None; 8];
    let mut used = 0usize;
    for item in 0..hashes.len() {
        insert(&mut table, hashes, item);
        used += 1;
        let mask = table.len() - 1;
        if used * 5 >= mask * 3 {
            let minused = if used > 50000 { used * 2 } else { used * 4 };
            let mut newsize = 8usize;
            while newsize <= minused {
                newsize <<= 1;
            }
            let old = std::mem::replace(&mut table, vec![None; newsize]);
            for it in old.into_iter().flatten() {
                insert(&mut table, hashes, it);
            }
        }
    }
    table.into_iter().flatten().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tuple_hashes_match_cpython() {
        // python3.12: hash((0, 0)), hash((1, 2)), hash((-1, 5)), hash((123, -456))
        assert_eq!(py_hash_tuple2(0, 0) as i64, -8458139203682520985);
        assert_eq!(py_hash_tuple2(1, 2) as i64, -3550055125485641917);
        assert_eq!(py_hash_tuple2(-1, 5) as i64, 7913930892179122687);
        assert_eq!(py_hash_tuple2(123, -456) as i64, -257751141308008280);
    }

    #[test]
    fn float_hashes_match_cpython() {
        // python3.12: hash(v), and hash((37.795275590551185, 100.5))
        for (v, h) in [(0.0, 0), (1.0, 1), (-1.0, -2), (3.0, 3), (0.5, 1152921504606846976), (-0.1, -230584300921369408), (37.795275590551185, 1833780660870742053), (1e-10, 2124533198426632172), (-123456.789, -1819310134279660096), (1e+300, 1224995262755759164)] {
            assert_eq!(py_hash_float(v) as i64, h, "{v}");
        }
        assert_eq!(py_hash_float_tuple2(37.795275590551185, 100.5) as i64, -8806520109658203279);
    }

    #[test]
    fn set_order_matches_cpython() {
        // python3.12: s = {items[0]}; s.add(...) for the rest; [items.index(t) for t in s]
        let expected: [(usize, [usize; 5], usize); 5] = [
            (5, [2, 3, 0, 1, 4], 22),
            (17, [2, 3, 11, 10, 6], 1244),
            (60, [25, 28, 34, 37, 42], 52035),
            (300, [152, 109, 37, 155, 217], 6828985),
            (2000, [152, 1714, 1156, 193, 1550], 1999595166),
        ];
        for (n, head, checksum) in expected {
            let hashes: Vec<u64> = (0..n as i64).map(|i| py_hash_tuple2((i * 37) % 1201 - 300, (i * 91) % 751 - 50)).collect();
            let order = py_set_order(&hashes);
            assert_eq!(order.len(), n);
            assert_eq!(&order[..5], &head, "n={n}");
            assert_eq!(order.iter().enumerate().map(|(k, &i)| k * i).sum::<usize>(), checksum, "n={n}");
        }
    }
}
