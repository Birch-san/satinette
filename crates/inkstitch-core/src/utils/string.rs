//! Port of Ink/Stitch `lib/utils/string.py` (GPL-3.0-or-later).

use crate::params::parse_python_float;

/// `string_to_floats(string, delimiter=",")`: split and keep the parts that
/// parse as floats.
pub fn string_to_floats(string: &str, delimiter: &str) -> Vec<f64> {
    string.split(delimiter).filter_map(parse_python_float).collect()
}

/// `remove_suffix(string, suffix)`.
pub fn remove_suffix<'a>(string: &'a str, suffix: &str) -> &'a str {
    string.strip_suffix(suffix).unwrap_or(string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floats() {
        assert_eq!(string_to_floats("1, 2.5,x,,-3", ","), vec![1.0, 2.5, -3.0]);
        assert_eq!(remove_suffix("abc_mm", "_mm"), "abc");
    }
}
