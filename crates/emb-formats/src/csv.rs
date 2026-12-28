//! CSV stitch dump (port of pystitch `CsvWriter.py`, default "version": no
//! deltas or displacement columns), including Python's number formatting.

use crate::constants::*;
use crate::pattern::EmbPattern;
use std::fmt::Write;

// Class-level encoder settings of the writer.
pub const ENCODE: bool = false;
pub const WRITES_SPEEDS: bool = true;
pub const SEQUIN_CONTINGENCY: u32 = CONTINGENCY_SEQUIN_UTILIZE;

/// Python's `repr(float)` / `str(float)`: shortest digits that round-trip,
/// fixed notation for `1e-4 <= |x| < 1e16`, otherwise scientific with a sign
/// and at least two exponent digits; integral values keep a trailing `.0`.
pub fn py_float_repr(v: f64) -> String {
    if v.is_nan() {
        return "nan".to_string();
    }
    if v.is_infinite() {
        return if v > 0.0 { "inf".to_string() } else { "-inf".to_string() };
    }
    // Rust's `{:e}` gives the shortest round-trip digits: "d[.ddd]e[-]x".
    let sci = format!("{:e}", v);
    let (mantissa, exponent) = sci.split_once('e').unwrap_or((sci.as_str(), "0"));
    let exponent: i32 = exponent.parse().unwrap_or(0);
    let (sign, mantissa) = match mantissa.strip_prefix('-') {
        Some(m) => ("-", m),
        None => ("", mantissa),
    };
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    let ndigits = digits.len() as i32;
    let mut out = String::with_capacity(24);
    out.push_str(sign);
    // decimal point position relative to the start of `digits`
    let decpt = exponent + 1;
    if (-4..16).contains(&exponent) {
        if decpt <= 0 {
            out.push_str("0.");
            for _ in 0..(-decpt) {
                out.push('0');
            }
            out.push_str(&digits);
        } else if decpt >= ndigits {
            out.push_str(&digits);
            for _ in 0..(decpt - ndigits) {
                out.push('0');
            }
            out.push_str(".0");
        } else {
            out.push_str(&digits[..decpt as usize]);
            out.push('.');
            out.push_str(&digits[decpt as usize..]);
        }
    } else {
        out.push_str(&digits[..1]);
        if ndigits > 1 {
            out.push('.');
            out.push_str(&digits[1..]);
        }
        let _ = write!(out, "e{}{:02}", if exponent < 0 { '-' } else { '+' }, exponent.abs());
    }
    out
}

/// `str()` of a Python number that is either an int or a float.
pub(crate) fn py_num_str(v: f64, is_int: bool) -> String {
    if is_int && v.is_finite() && v.abs() < 9.0e15 {
        format!("{}", v as i64)
    } else {
        py_float_repr(v)
    }
}

/// `"%s" % optional_string`
fn py_opt(v: &Option<String>) -> &str {
    v.as_deref().unwrap_or("None")
}

fn csv(f: &mut String, values: &[&str]) {
    for (i, v) in values.iter().enumerate() {
        if i > 0 {
            f.push(',');
        }
        f.push('"');
        f.push_str(v);
        f.push('"');
    }
    f.push('\n');
}

fn write_data(pattern: &EmbPattern, f: &mut String) {
    let (min_x, min_y, max_x, max_y, ints) = pattern.bounds_with_int_flags();
    let width = max_x - min_x;
    let height = max_y - min_y;

    csv(f, &["#", "[VAR_NAME]", "[VAR_VALUE]"]);
    csv(f, &[">", "STITCH_COUNT:", &pattern.count_stitches().to_string()]);
    csv(f, &[">", "THREAD_COUNT:", &pattern.count_color_changes().to_string()]);
    csv(f, &[">", "NEEDLE_COUNT:", &pattern.count_needle_sets().to_string()]);
    csv(f, &[">", "EXTENTS_LEFT:", &py_num_str(min_x, ints[0])]);
    csv(f, &[">", "EXTENTS_TOP:", &py_num_str(min_y, ints[1])]);
    csv(f, &[">", "EXTENTS_RIGHT:", &py_num_str(max_x, ints[2])]);
    csv(f, &[">", "EXTENTS_BOTTOM:", &py_num_str(max_y, ints[3])]);
    csv(f, &[">", "EXTENTS_WIDTH:", &py_num_str(width, ints[0] && ints[2])]);
    csv(f, &[">", "EXTENTS_HEIGHT:", &py_num_str(height, ints[1] && ints[3])]);

    // A dict in insertion order.
    let mut stitch_counts: Vec<(u32, usize)> = Vec::new();
    for s in &pattern.stitches {
        let command = s.command & COMMAND_MASK;
        match stitch_counts.iter_mut().find(|(c, _)| *c == command) {
            Some((_, n)) => *n += 1,
            None => stitch_counts.push((command, 1)),
        }
    }
    for (the_key, the_value) in stitch_counts {
        let name = match command_name(the_key) {
            Some(n) => format!("COMMAND_{n}"),
            None => format!("COMMAND_UNKNOWN_{the_key}"),
        };
        csv(f, &[">", &name, &the_value.to_string()]);
    }
    f.push('\n');
}

fn write_metadata(pattern: &EmbPattern, f: &mut String) {
    if !pattern.extras.is_empty() {
        csv(f, &["#", "[METADATA_NAME]", "[METADATA]"]);
        for (the_key, the_value) in &pattern.extras {
            csv(f, &["@", the_key, the_value]);
        }
        f.push('\n');
    }
}

fn write_threads(pattern: &EmbPattern, f: &mut String) {
    if !pattern.threadlist.is_empty() {
        csv(
            f,
            &["#", "[THREAD_NUMBER]", "[HEX_COLOR]", "[DESCRIPTION]", "[BRAND]", "[CATALOG_NUMBER]", "[DETAILS]", "[WEIGHT]"],
        );
        for (i, thread) in pattern.threadlist.iter().enumerate() {
            csv(
                f,
                &[
                    "$",
                    &i.to_string(),
                    &thread.hex_color(),
                    py_opt(&thread.description),
                    py_opt(&thread.brand),
                    py_opt(&thread.catalog_number),
                    py_opt(&thread.details),
                    py_opt(&thread.weight),
                ],
            );
        }
        f.push('\n');
    }
}

/// `decoded_name`: e.g. `COLOR_CHANGE t1 n2`.
pub fn decoded_name(data: u32) -> String {
    let (command, thread, needle, order) = decode_embroidery_command(data);
    match command_name(command) {
        Some(n) => {
            let mut name = n.to_string();
            if let Some(t) = thread {
                let _ = write!(name, " t{t}");
            }
            if let Some(n) = needle {
                let _ = write!(name, " n{n}");
            }
            if let Some(o) = order {
                let _ = write!(name, " o{o}");
            }
            name
        }
        None => format!("UNKNOWN {data}"),
    }
}

fn write_stitches(pattern: &EmbPattern, f: &mut String) {
    csv(f, &["#", "[STITCH_INDEX]", "[STITCH_TYPE]", "[X]", "[Y]"]);
    for (i, stitch) in pattern.stitches.iter().enumerate() {
        let name = decoded_name(stitch.command);
        csv(f, &["*", &i.to_string(), &name, &py_num_str(stitch.x, stitch.int_x), &py_num_str(stitch.y, stitch.int_y)]);
    }
}

/// `CsvWriter.write` (default version).
pub fn write(pattern: &EmbPattern) -> Vec<u8> {
    let mut f = String::with_capacity(pattern.stitches.len() * 64 + 1024);
    write_data(pattern, &mut f);
    write_metadata(pattern, &mut f);
    write_threads(pattern, &mut f);
    if !pattern.stitches.is_empty() {
        write_stitches(pattern, &mut f);
    }
    f.into_bytes()
}

#[cfg(test)]
mod tests {
    use super::py_float_repr as r;

    #[test]
    fn float_repr_matches_python() {
        assert_eq!(r(0.0), "0.0");
        assert_eq!(r(-0.0), "-0.0");
        assert_eq!(r(1.0), "1.0");
        assert_eq!(r(-12.0), "-12.0");
        assert_eq!(r(0.1), "0.1");
        assert_eq!(r(19.433509901979562), "19.433509901979562");
        assert_eq!(r(-199.9999346662989), "-199.9999346662989");
        assert_eq!(r(0.0001), "0.0001");
        assert_eq!(r(0.00001), "1e-05");
        assert_eq!(r(0.000012345), "1.2345e-05");
        assert_eq!(r(7.105427357601002e-15), "7.105427357601002e-15");
        assert_eq!(r(-7.105427357601002e-15), "-7.105427357601002e-15");
        assert_eq!(r(1e15), "1000000000000000.0");
        assert_eq!(r(9999999999999998.0), "9999999999999998.0");
        assert_eq!(r(1e16), "1e+16");
        assert_eq!(r(1.5e16), "1.5e+16");
        assert_eq!(r(1.2345678e22), "1.2345678e+22");
        assert_eq!(r(1e100), "1e+100");
        assert_eq!(r(5e-324), "5e-324");
        assert_eq!(r(123456.789), "123456.789");
        assert_eq!(r(f64::INFINITY), "inf");
        assert_eq!(r(f64::NEG_INFINITY), "-inf");
        assert_eq!(r(f64::NAN), "nan");
    }
}
