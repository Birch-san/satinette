//! Port of Ink/Stitch `lib/utils/list.py` (GPL-3.0-or-later).

/// `poprandom(sequence, rng)`: remove and return a random item in O(1) by
/// moving the last item into its slot.
///
/// `rng` yields uniform floats in `[0, 1]`. The Python default is the global
/// (unseeded) `random.uniform(0, 1)`, which is not reproducible; pass e.g.
/// [`crate::utils::prng::iter_uniform_floats`] or a seeded generator.
/// Returns `None` for an empty sequence or an exhausted rng.
pub fn poprandom<T>(sequence: &mut Vec<T>, rng: &mut impl Iterator<Item = f64>) -> Option<T> {
    if sequence.is_empty() {
        return None;
    }
    let r = rng.next()?;
    // int(round(x)): Python rounds half to even.
    let index = ((r * (sequence.len() - 1) as f64).round_ties_even() as usize).min(sequence.len() - 1);
    Some(sequence.swap_remove(index))
}

/// `is_all_zeroes(sequence)`.
pub fn is_all_zeroes<T: PartialEq + Default>(sequence: &[T]) -> bool {
    let zero = T::default();
    sequence.iter().all(|item| *item == zero)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pop() {
        let mut v = vec![1, 2, 3, 4];
        assert_eq!(poprandom(&mut v, &mut [0.0].into_iter()), Some(1));
        assert_eq!(v, vec![4, 2, 3]);
        assert_eq!(poprandom(&mut v, &mut [1.0].into_iter()), Some(3));
        assert!(is_all_zeroes(&[0.0, 0.0]));
        assert!(!is_all_zeroes(&[0, 1]));
    }
}
