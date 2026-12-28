//! Port of `lib/threads/palette.py` (`ThreadPalette`).

use std::collections::HashMap;
use std::sync::OnceLock;

use inkstitch_core::Color;

use crate::lab::{delta_e_cie1994, srgb_to_lab, Lab};

/// A thread of a palette, or the thread information attached to a colour
/// block (the fields of Ink/Stitch's `ThreadColor`).
///
/// Python's `None` is the empty string here: `chart` is never set by palette
/// matching and is always empty.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Thread {
    pub color: Color,
    pub name: String,
    pub number: String,
    pub manufacturer: String,
    pub description: String,
    pub chart: String,
}

/// `compare_thread_colors`: "K_L=2 indicates textiles".
fn compare_thread_colors(color1: Lab, color2: Lab) -> f64 {
    delta_e_cie1994(color1, color2, 2.0)
}

/// A set of threads all from the same manufacturer (`ThreadPalette`).
///
/// Threads are kept in file order. Like the Python dict keyed by
/// `ThreadColor` (which hashes and compares by RGB only), a later thread
/// with the same RGB as an earlier one is dropped: the first keeps its name
/// and number.
#[derive(Debug)]
pub struct Palette {
    name: String,
    threads: Vec<Thread>,
    by_color: HashMap<Color, usize>,
    /// Lab value of each thread; filled on first `nearest`.
    labs: OnceLock<Vec<Lab>>,
}

/// Python `str.isspace()` for a single character (what `str.strip()` and
/// `str.split(None)` treat as whitespace).
fn is_py_space(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

fn py_strip(s: &str) -> &str {
    s.trim_matches(is_py_space)
}

/// Python `int(field)` for an already whitespace-free field: optional sign,
/// ASCII digits, single underscores between digits. (Non-ASCII decimal
/// digits, which Python also accepts, are rejected.)
fn py_int(s: &str) -> Option<i64> {
    let digits = s.strip_prefix(['+', '-']).unwrap_or(s);
    let bytes = digits.as_bytes();
    if bytes.is_empty() || !bytes[0].is_ascii_digit() || !bytes[bytes.len() - 1].is_ascii_digit() {
        return None;
    }
    let mut value: i64 = 0;
    let mut prev_underscore = false;
    for &b in bytes {
        if b == b'_' {
            if prev_underscore {
                return None;
            }
            prev_underscore = true;
        } else if b.is_ascii_digit() {
            prev_underscore = false;
            value = value.checked_mul(10)?.checked_add(i64::from(b - b'0'))?;
        } else {
            return None;
        }
    }
    Some(if s.starts_with('-') { -value } else { value })
}

/// Lines as Python's text mode yields them (universal newlines: `\n`, `\r`
/// and `\r\n` all end a line), without the terminator.
fn py_lines(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = text;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        match rest.find(['\r', '\n']) {
            Some(i) => {
                let line = &rest[..i];
                let skip = if rest[i..].starts_with("\r\n") { 2 } else { 1 };
                rest = &rest[i + skip..];
                Some(line)
            }
            None => {
                let line = rest;
                rest = "";
                Some(line)
            }
        }
    })
}

/// `line.split(None, 3)`: up to three whitespace-separated fields and the
/// remainder (leading whitespace removed, trailing kept).
fn split_fields(line: &str) -> ([&str; 3], Option<&str>, usize) {
    let mut fields = [""; 3];
    let mut n = 0;
    let mut rest = line.trim_start_matches(is_py_space);
    while n < 3 && !rest.is_empty() {
        let end = rest.find(is_py_space).unwrap_or(rest.len());
        fields[n] = &rest[..end];
        n += 1;
        rest = rest[end..].trim_start_matches(is_py_space);
    }
    let remainder = if n == 3 && !rest.is_empty() { Some(rest) } else { None };
    (fields, remainder, n)
}

impl Palette {
    /// `ThreadPalette.parse_palette_file` on the decoded text of a GIMP
    /// palette file.
    ///
    /// ```text
    /// GIMP Palette
    /// Name: Ink/Stitch: Metro
    /// Columns: 4
    /// # RGB Value                                 Color Name Number
    /// 240     186     212                         Sugar Pink   1624
    /// ```
    ///
    /// Returns `None` when the first line is not `GIMP Palette`
    /// (`is_gimp_palette == False`; the catalogue skips such files).
    ///
    /// Deviations from Python, neither of which occurs in the bundled files:
    /// a palette without a single valid thread line is rejected here (Python
    /// loads it and then raises in `nearest_color`), and thread lines with a
    /// channel outside 0..=255 are skipped (Python keeps the out-of-range
    /// tuple).
    pub fn parse(text: &str) -> Option<Palette> {
        let mut lines = py_lines(text);

        let line = py_strip(lines.next().unwrap_or(""));
        if line.to_lowercase() != "gimp palette" {
            return None;
        }

        let mut name = py_strip(lines.next().unwrap_or("")).to_string();
        if name.to_lowercase().starts_with("name: ink/stitch: ") {
            name = name.chars().skip(18).collect();
        }

        // number of columns
        lines.next();
        // headers
        lines.next();

        let mut threads: Vec<Thread> = Vec::new();
        let mut by_color: HashMap<Color, usize> = HashMap::new();
        for line in lines {
            let (fields, remainder, n) = split_fields(line);
            // [int(field) for field in fields[:3]]  -> ValueError
            let mut rgb = [0i64; 3];
            let mut ok = true;
            for i in 0..n {
                match py_int(fields[i]) {
                    Some(v) => rgb[i] = v,
                    None => ok = false,
                }
            }
            // fields[3] -> IndexError
            let (Some(remainder), true) = (remainder, ok) else { continue };
            // fields[3].strip().rsplit(" ", 1) must give exactly two parts
            let Some((thread_name, thread_number)) = py_strip(remainder).rsplit_once(' ') else {
                continue;
            };
            let thread_name = py_strip(thread_name);

            let (Ok(r), Ok(g), Ok(b)) = (u8::try_from(rgb[0]), u8::try_from(rgb[1]), u8::try_from(rgb[2])) else {
                continue;
            };
            let color = Color::new(r, g, b);
            // dict assignment with an equal key keeps the first key object.
            by_color.entry(color).or_insert_with(|| {
                threads.push(Thread {
                    color,
                    name: thread_name.to_string(),
                    number: thread_number.to_string(),
                    manufacturer: name.clone(),
                    description: thread_name.to_string(),
                    chart: String::new(),
                });
                threads.len() - 1
            });
        }

        if threads.is_empty() {
            return None;
        }
        Some(Palette { name, threads, by_color, labs: OnceLock::new() })
    }

    /// The palette name: the `Name:` line with `Name: Ink/Stitch: ` removed.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The threads in file order (never empty).
    pub fn threads(&self) -> &[Thread] {
        &self.threads
    }

    pub fn len(&self) -> usize {
        self.threads.len()
    }

    pub fn is_empty(&self) -> bool {
        self.threads.is_empty()
    }

    /// `color in palette`: is there a thread with exactly this RGB?
    pub fn contains(&self, color: Color) -> bool {
        self.by_color.contains_key(&color)
    }

    /// The thread with exactly this RGB, if any.
    pub fn get(&self, color: Color) -> Option<&Thread> {
        self.by_color.get(&color).map(|&i| &self.threads[i])
    }

    fn labs(&self) -> &[Lab] {
        self.labs.get_or_init(|| self.threads.iter().map(|t| srgb_to_lab(t.color.r, t.color.g, t.color.b)).collect())
    }

    /// `ThreadPalette.nearest_color`: the thread in this palette that looks
    /// the most like `color` (smallest CIE94 delta E with K_L = 2, the
    /// palette thread being the reference colour). The first thread in file
    /// order wins ties, as Python's `min` does.
    pub fn nearest(&self, color: Color) -> &Thread {
        let target = srgb_to_lab(color.r, color.g, color.b);
        let mut best = 0;
        let mut best_d = f64::INFINITY;
        for (i, &lab) in self.labs().iter().enumerate() {
            let d = compare_thread_colors(lab, target);
            if d < best_d {
                best_d = d;
                best = i;
            }
        }
        &self.threads[best]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_like_python() {
        let text = "GIMP Palette\r\nName: Ink/Stitch: Test Thread\r\nColumns: 4\r\n# RGB Value  Color Name Number\r\n\
                    240     186     212                         Sugar Pink   1624\r\n\
                    \r\n\
                    # a comment\r\n\
                    1 2 3 NoNumber\r\n\
                    1 2\r\n\
                    1 2 x Name 5\r\n\
                    300 2 3 Out Of Range 9\r\n\
                    240 186 212 Duplicate 7\r\n\
                    0\t0\t0\t  Black  \t 10 A\r\n";
        let p = Palette::parse(text).unwrap();
        assert_eq!(p.name(), "Test Thread");
        assert_eq!(p.len(), 2);
        let t = &p.threads()[0];
        assert_eq!((t.color, t.name.as_str(), t.number.as_str()), (Color::new(240, 186, 212), "Sugar Pink", "1624"));
        assert_eq!(t.manufacturer, "Test Thread");
        assert_eq!(t.description, "Sugar Pink");
        let t = &p.threads()[1];
        // rsplit(" ", 1) splits on the last ASCII space only.
        assert_eq!((t.name.as_str(), t.number.as_str()), ("Black  \t 10", "A"));
        assert!(p.contains(Color::new(0, 0, 0)));
        assert!(!p.contains(Color::new(1, 2, 3)));
    }

    #[test]
    fn rejects_non_gimp_and_keeps_foreign_names() {
        assert!(Palette::parse("JASC-PAL\n0100\n").is_none());
        assert!(Palette::parse("\u{feff}GIMP Palette\nName: x\n\n\n1 2 3 a 1\n").is_none());
        let p = Palette::parse("gimp palette\nName: Mine\nColumns: 1\n#\n1 2 3 a 1\n").unwrap();
        assert_eq!(p.name(), "Name: Mine");
    }

    #[test]
    fn python_int() {
        assert_eq!(py_int("012"), Some(12));
        assert_eq!(py_int("+1_0"), Some(10));
        assert_eq!(py_int("-3"), Some(-3));
        assert_eq!(py_int("1__0"), None);
        assert_eq!(py_int("_1"), None);
        assert_eq!(py_int("1.0"), None);
        assert_eq!(py_int(""), None);
    }
}
