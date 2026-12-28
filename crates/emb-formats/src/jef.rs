//! Janome JEF reader and writer (port of pystitch `JefWriter.py`,
//! `JefReader.py`, `WriteHelper.py` and the parts of `ReadHelper.py` they use).
//!
//! File layout (all integers little-endian, units 1/10 mm):
//!
//! | offset | content |
//! |-------:|---------|
//! | 0x00 | offset of the stitch data = `0x74 + 8 * colour count` |
//! | 0x04 | `0x14` |
//! | 0x08 | date `YYYYMMDDHHMMSS` + two NUL bytes |
//! | 0x18 | colour count (colour changes and stops) |
//! | 0x1C | point count (stitch records, including the END record) |
//! | 0x20 | hoop code |
//! | 0x24 | half width, half height, half width, half height |
//! | 0x34 | 4 × (left, top, right, bottom) distance to the edge of the 110×110, 50×50, 140×200 and "custom" hoops, or -1 ×4 when the design does not fit |
//! | 0x74 | colour count × palette index, then colour count × `0x0D` |
//!
//! Stitch records are two signed bytes `dx, -dy`; `80 01` + `dx,dy` is a
//! colour change / stop, `80 02` + `dx,dy` a jump (three zero-length jumps in
//! a row are a trim), `80 10` the end.

use crate::constants::*;
use crate::pattern::EmbPattern;
use crate::thread::{get_thread_set, EmbThread};
use crate::write_helper::*;
use crate::FormatError;

// Class-level encoder settings of the writer.
pub const SEQUIN_CONTINGENCY: u32 = CONTINGENCY_SEQUIN_JUMP;
pub const FULL_JUMP: bool = true;
pub const ROUND: bool = true;
pub const MAX_JUMP_DISTANCE: f64 = 127.0;
pub const MAX_STITCH_DISTANCE: f64 = 127.0;

/// Hoop codes stored in the header.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum JefHoop {
    /// Code 0: 110 × 110 mm. Also what pystitch writes when a design fits no hoop.
    Hoop110x110,
    /// Code 1: 50 × 50 mm.
    Hoop50x50,
    /// Code 2: 140 × 200 mm.
    Hoop140x200,
    /// Code 3: 126 × 110 mm.
    Hoop126x110,
    /// Code 4: 200 × 200 mm.
    Hoop200x200,
}

impl JefHoop {
    pub fn code(self) -> i32 {
        match self {
            JefHoop::Hoop110x110 => 0,
            JefHoop::Hoop50x50 => 1,
            JefHoop::Hoop140x200 => 2,
            JefHoop::Hoop126x110 => 3,
            JefHoop::Hoop200x200 => 4,
        }
    }
    pub fn from_code(code: i32) -> Option<JefHoop> {
        Some(match code {
            0 => JefHoop::Hoop110x110,
            1 => JefHoop::Hoop50x50,
            2 => JefHoop::Hoop140x200,
            3 => JefHoop::Hoop126x110,
            4 => JefHoop::Hoop200x200,
            _ => return None,
        })
    }
    /// Sewable field (width, height) in 1/10 mm.
    pub fn size(self) -> (i64, i64) {
        match self {
            JefHoop::Hoop110x110 => (1100, 1100),
            JefHoop::Hoop50x50 => (500, 500),
            JefHoop::Hoop140x200 => (1400, 2000),
            JefHoop::Hoop126x110 => (1260, 1100),
            JefHoop::Hoop200x200 => (2000, 2000),
        }
    }
    /// `get_jef_hoop_size`: pystitch's automatic choice for a design of
    /// `width` × `height` (1/10 mm, rounded). Note the strict comparisons,
    /// and that a design too large for every hoop gets code 0 (110×110).
    pub fn for_design_size(width: i64, height: i64) -> JefHoop {
        if width < 500 && height < 500 {
            return JefHoop::Hoop50x50;
        }
        if width < 1260 && height < 1100 {
            return JefHoop::Hoop126x110;
        }
        if width < 1400 && height < 2000 {
            return JefHoop::Hoop140x200;
        }
        if width < 2000 && height < 2000 {
            return JefHoop::Hoop200x200;
        }
        JefHoop::Hoop110x110
    }
}

/// The timestamp stored in the header (`strftime("%Y%m%d%H%M%S")`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct JefDate {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

impl JefDate {
    pub fn new(year: u16, month: u8, day: u8, hour: u8, minute: u8, second: u8) -> JefDate {
        JefDate { year, month, day, hour, minute, second }
    }
    /// `datetime.datetime.today()`: the current local time.
    pub fn now() -> JefDate {
        use chrono::{Datelike, Timelike};
        let t = chrono::Local::now();
        JefDate {
            year: t.year().clamp(0, 9999) as u16,
            month: t.month() as u8,
            day: t.day() as u8,
            hour: t.hour() as u8,
            minute: t.minute() as u8,
            second: t.second() as u8,
        }
    }
    /// Parse the 14 digit form.
    pub fn parse(s: &str) -> Option<JefDate> {
        if s.len() != 14 || !s.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let n = |a: usize, b: usize| s[a..b].parse::<u16>().ok();
        Some(JefDate {
            year: n(0, 4)?,
            month: n(4, 6)? as u8,
            day: n(6, 8)? as u8,
            hour: n(8, 10)? as u8,
            minute: n(10, 12)? as u8,
            second: n(12, 14)? as u8,
        })
    }
}

impl std::fmt::Display for JefDate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:04}{:02}{:02}{:02}{:02}{:02}", self.year, self.month, self.day, self.hour, self.minute, self.second)
    }
}

/// The writer's `settings`.
#[derive(Clone, Debug, PartialEq)]
pub struct JefWriteSettings {
    /// Write TRIM commands (as `trim_at` zero-length jumps). pystitch's
    /// default is false; Ink/Stitch passes true.
    pub trims: bool,
    /// `trim_at`: number of zero-length jumps that make a trim (default 3).
    pub trim_at: usize,
    /// `None` = now.
    pub date: Option<JefDate>,
    /// Override of the hoop code (not a pystitch setting). `None` = automatic.
    pub hoop: Option<JefHoop>,
}

impl Default for JefWriteSettings {
    fn default() -> Self {
        JefWriteSettings { trims: false, trim_at: 3, date: None, hoop: None }
    }
}

fn write_hoop_edge_distance(f: &mut Vec<u8>, x_hoop_edge: i64, y_hoop_edge: i64) {
    if x_hoop_edge.min(y_hoop_edge) >= 0 {
        write_int_32le(f, x_hoop_edge); // left
        write_int_32le(f, y_hoop_edge); // top
        write_int_32le(f, x_hoop_edge); // right
        write_int_32le(f, y_hoop_edge); // bottom
    } else {
        for _ in 0..4 {
            write_int_32le(f, -1);
        }
    }
}

/// The palette of the header: one Janome colour index per colour change and
/// per stop (a stop toggles between index 0 and the current colour).
/// Returns `(palette, color_count)`.
fn build_palette(pattern: &EmbPattern) -> Result<Vec<i64>, FormatError> {
    let mut jef_threads = get_thread_set();
    let mut last_index: Option<usize> = None;
    let mut last_thread: Option<&EmbThread> = None;
    let mut palette: Vec<i64> = Vec::new();
    let mut color_toggled = false;
    let mut index_in_threadlist = 0usize;
    let none_index = || FormatError::Write("no Janome thread colour available".to_string());
    for stitch in &pattern.stitches {
        // Iterate all stitches.
        let flags = stitch.command & COMMAND_MASK;
        if flags == COLOR_CHANGE || index_in_threadlist == 0 {
            // If color change *or* initial color unset.
            let thread = pattern.threadlist.get(index_in_threadlist).ok_or_else(|| {
                FormatError::Write(format!("the pattern has no thread for colour block {index_in_threadlist}"))
            })?;
            index_in_threadlist += 1;
            let mut index_of_jefthread = thread.find_nearest_color_index(&jef_threads).ok_or_else(none_index)?;
            if last_index == Some(index_of_jefthread) && last_thread != Some(thread) {
                // Last thread and current thread pigeonhole to same jefcolor.
                // We set that thread to None. And get the second closest color.
                let repeated_index = index_of_jefthread;
                let repeated_thread = jef_threads[repeated_index].take();
                index_of_jefthread = thread.find_nearest_color_index(&jef_threads).ok_or_else(none_index)?;
                jef_threads[repeated_index] = repeated_thread;
            }
            palette.push(index_of_jefthread as i64);
            last_index = Some(index_of_jefthread);
            last_thread = Some(thread);
            color_toggled = false;
        }
        if flags == STOP {
            color_toggled = !color_toggled;
            if color_toggled {
                palette.push(0);
            } else {
                // (Python would write `None` here and fail if a STOP came
                // before any colour; that cannot happen because the first
                // stitch of any kind sets the initial colour.)
                palette.push(last_index.unwrap_or(0) as i64);
            }
        }
    }
    Ok(palette)
}

/// `JefWriter.write`. `pattern` must already be encoded (see
/// [`crate::encoder`]); it is only modified by `fix_color_count`.
pub fn write(pattern: &mut EmbPattern, settings: &JefWriteSettings) -> Result<Vec<u8>, FormatError> {
    let trims = settings.trims;
    let command_count_max = settings.trim_at;
    let date_string = settings.date.unwrap_or_else(JefDate::now).to_string();

    pattern.fix_color_count();

    let palette = build_palette(pattern)?;
    let color_count = palette.len() as i64; // Color and Stop count.

    let mut f: Vec<u8> = Vec::with_capacity(0x74 + palette.len() * 8 + pattern.stitches.len() * 2 + 64);
    let offsets = 0x74 + (color_count * 8);
    write_int_32le(&mut f, offsets);
    write_int_32le(&mut f, 0x14);
    f.extend_from_slice(date_string.as_bytes());
    write_int_8(&mut f, 0);
    write_int_8(&mut f, 0);
    write_int_32le(&mut f, color_count);
    let mut point_count: i64 = 1; // 1 command for END statement
    for stitch in &pattern.stitches {
        let data = stitch.command & COMMAND_MASK;
        if data == STITCH {
            point_count += 1;
        } else if data == JUMP {
            point_count += 2;
        } else if data == TRIM {
            if trims {
                point_count += 2 * command_count_max as i64;
            }
        } else if data == COLOR_CHANGE || data == STOP {
            point_count += 2;
        } else if data == END {
            break;
        }
    }
    write_int_32le(&mut f, point_count);
    let extends = pattern.bounds();
    if !(extends.0.is_finite() && extends.1.is_finite() && extends.2.is_finite() && extends.3.is_finite()) {
        return Err(FormatError::Write("the pattern is empty or has non-finite coordinates".to_string()));
    }
    let design_width = py_round(extends.2 - extends.0);
    let design_height = py_round(extends.3 - extends.1);
    let hoop = settings.hoop.unwrap_or_else(|| JefHoop::for_design_size(design_width, design_height));
    write_int_32le(&mut f, hoop.code() as i64);
    let half_width = py_round(design_width as f64 / 2.0);
    let half_height = py_round(design_height as f64 / 2.0);

    // distance from center of hoop.
    write_int_32le(&mut f, half_width);
    write_int_32le(&mut f, half_height);
    write_int_32le(&mut f, half_width);
    write_int_32le(&mut f, half_height);

    // distance from default 110 x 110 hoop
    write_hoop_edge_distance(&mut f, 550 - half_width, 550 - half_height);
    // distance from default 50 x 50 hoop
    write_hoop_edge_distance(&mut f, 250 - half_width, 250 - half_height);
    // distance from default 140 x 200 hoop
    write_hoop_edge_distance(&mut f, 700 - half_width, 1000 - half_height);
    // distance from custom hoop, but this should be accepted.
    write_hoop_edge_distance(&mut f, 700 - half_width, 1000 - half_height);

    for t in &palette {
        write_int_32le(&mut f, *t);
    }
    for _ in 0..color_count {
        write_int_32le(&mut f, 0x0D);
    }

    let mut xx: i64 = 0;
    let mut yy: i64 = 0;
    for stitch in &pattern.stitches {
        let x = stitch.x;
        let y = stitch.y;
        let data = stitch.command & COMMAND_MASK;
        let dx = py_round(x - xx as f64);
        let dy = py_round(y - yy as f64);
        xx += dx;
        yy += dy;
        if data == STITCH {
            write_int_8(&mut f, dx);
            write_int_8(&mut f, -dy);
        } else if data == COLOR_CHANGE || data == STOP {
            f.extend_from_slice(b"\x80\x01");
            write_int_8(&mut f, dx);
            write_int_8(&mut f, -dy);
        } else if data == TRIM {
            if trims {
                // command trim.
                for _ in 0..command_count_max {
                    f.extend_from_slice(b"\x80\x02\x00\x00");
                }
            }
        } else if data == JUMP {
            f.extend_from_slice(b"\x80\x02");
            write_int_8(&mut f, dx);
            write_int_8(&mut f, -dy);
        } else if data == END {
            break;
        }
    }
    f.extend_from_slice(b"\x80\x10");
    Ok(f)
}

// --- reader ---------------------------------------------------------------

/// The fixed part of a JEF header, for tooling.
#[derive(Clone, Debug, PartialEq)]
pub struct JefHeader {
    pub stitch_offset: u32,
    /// The 14 date characters as stored (not validated).
    pub date: String,
    pub color_count: u32,
    pub point_count: u32,
    pub hoop_code: i32,
    /// Half width / half height of the design, 1/10 mm.
    pub half_width: i32,
    pub half_height: i32,
    /// Palette indices, one per colour change or stop.
    pub palette: Vec<i32>,
}

impl JefHeader {
    pub fn hoop(&self) -> Option<JefHoop> {
        JefHoop::from_code(self.hoop_code)
    }
}

fn truncated() -> FormatError {
    FormatError::Read("JEF file is truncated".to_string())
}

fn read_i32(bytes: &[u8], offset: usize) -> Result<i32, FormatError> {
    let b = bytes.get(offset..offset + 4).ok_or_else(truncated)?;
    Ok(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

pub fn read_jef_header(bytes: &[u8]) -> Result<JefHeader, FormatError> {
    let stitch_offset = read_i32(bytes, 0)? as u32;
    let date = String::from_utf8_lossy(bytes.get(8..22).ok_or_else(truncated)?).into_owned();
    let color_count = read_i32(bytes, 0x18)? as u32;
    let point_count = read_i32(bytes, 0x1C)? as u32;
    let hoop_code = read_i32(bytes, 0x20)?;
    let half_width = read_i32(bytes, 0x24)?;
    let half_height = read_i32(bytes, 0x28)?;
    if (color_count as usize) > bytes.len() / 4 {
        return Err(truncated());
    }
    let mut palette = Vec::with_capacity(color_count as usize);
    for i in 0..color_count as usize {
        palette.push(read_i32(bytes, 0x74 + 4 * i)?);
    }
    Ok(JefHeader { stitch_offset, date, color_count, point_count, hoop_code, half_width, half_height, palette })
}

/// The reader's `settings`. `Default` is what pystitch does when none are
/// given (which is how Ink/Stitch calls it).
#[derive(Clone, Debug, PartialEq)]
pub struct JefReadSettings {
    /// `trims`: when set and `trim_at` is `None`, three jumps in a row are a trim.
    pub trims: bool,
    /// `trim_at`: this many consecutive jumps imply a trim.
    pub trim_at: Option<usize>,
    /// `trim_distance` in mm: a jump run longer than this implies a trim.
    pub trim_distance: Option<f64>,
    /// `clipping`: drop runs of jumps with no net displacement.
    pub clipping: bool,
}

impl Default for JefReadSettings {
    fn default() -> Self {
        JefReadSettings { trims: false, trim_at: None, trim_distance: Some(3.0), clipping: true }
    }
}

impl JefReadSettings {
    /// No post-processing: the commands exactly as stored in the file (every
    /// zero-length jump is a TRIM, so a written trim reads back as
    /// `trim_at` TRIMs).
    pub fn raw() -> Self {
        JefReadSettings { trims: false, trim_at: None, trim_distance: None, clipping: false }
    }
}

#[inline]
fn signed8(b: u8) -> f64 {
    (b as i8) as f64
}

/// `JefReader.read` with pystitch's default settings.
pub fn read_jef(bytes: &[u8]) -> Result<EmbPattern, FormatError> {
    read_jef_with(bytes, &JefReadSettings::default())
}

/// `JefReader.read`.
///
/// Differences from pystitch, which only matter for malformed files: a
/// truncated header is an error rather than being read as zeros; a colour
/// change beyond the palette of the header is read as a colour change
/// (Python raises `IndexError`); palette entries with index 0 that are never
/// consumed by a stop are dropped from the thread list (Python leaves `None`
/// in it).
pub fn read_jef_with(bytes: &[u8], settings: &JefReadSettings) -> Result<EmbPattern, FormatError> {
    let jef_threads = get_thread_set();
    let stitch_offset = read_i32(bytes, 0)?;
    let count_colors = read_i32(bytes, 24)?;
    let mut out = EmbPattern::new();
    let mut threadlist: Vec<Option<EmbThread>> = Vec::new();
    let mut pos = 116usize;
    for _ in 0..count_colors.max(0) {
        let Ok(v) = read_i32(bytes, pos) else { break };
        pos += 4;
        let index = v.unsigned_abs() as usize;
        if index == 0 {
            // Patch: If we have color 0. Go ahead and set that to None.
            threadlist.push(None);
        } else {
            threadlist.push(jef_threads[index % jef_threads.len()].clone());
        }
    }

    let stitch_offset = usize::try_from(stitch_offset).map_err(|_| FormatError::Read("bad JEF stitch offset".to_string()))?;
    let data = bytes.get(stitch_offset..).unwrap_or(&[]);
    read_jef_stitches(data, &mut out, &mut threadlist, settings);
    out.threadlist = threadlist.into_iter().flatten().collect();
    // Everything the Python reader produces is an int.
    for s in &mut out.stitches {
        s.int_x = true;
        s.int_y = true;
    }
    Ok(out)
}

fn read_jef_stitches(data: &[u8], out: &mut EmbPattern, threadlist: &mut Vec<Option<EmbThread>>, settings: &JefReadSettings) {
    let mut color_index = 1usize;
    let mut chunks = data.chunks_exact(2);
    while let Some(b) = chunks.next() {
        if b[0] != 0x80 {
            let x = signed8(b[0]);
            let y = -signed8(b[1]);
            out.stitch(x, y);
            continue;
        }
        let ctrl = b[1];
        let Some(b) = chunks.next() else { break };
        let x = signed8(b[0]);
        let y = -signed8(b[1]);
        if ctrl == 0x02 {
            if x == 0.0 && y == 0.0 {
                // My Janome MC400E only trims if there are three jumps in a
                // row.  However, JEF files found in the wild seem to be written
                // with the expectation that a single zero-length jump is a
                // trim, so we read it as such.
                out.trim(x, y);
            } else {
                out.move_rel(x, y);
            }
            continue;
        }
        if ctrl == 0x01 {
            // PATCH: None means stop since it was color #0
            if matches!(threadlist.get(color_index), Some(None)) {
                out.stop(0.0, 0.0);
                threadlist.remove(color_index);
            } else {
                out.color_change(0.0, 0.0);
                color_index += 1;
            }
            continue;
        }
        // 0x10 = end; anything else is an uncaught control.
        break;
    }
    out.end(0.0, 0.0);

    let mut count_max = settings.trim_at;
    if settings.trims && count_max.is_none() {
        count_max = Some(3);
    }
    // Pixels per mm. Native units are 1/10 mm.
    let trim_distance = settings.trim_distance.map(|d| d * 10.0);
    out.interpolate_trims(count_max, trim_distance, settings.clipping);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hoop_selection() {
        assert_eq!(JefHoop::for_design_size(499, 499), JefHoop::Hoop50x50);
        assert_eq!(JefHoop::for_design_size(500, 499), JefHoop::Hoop126x110);
        assert_eq!(JefHoop::for_design_size(1259, 1099), JefHoop::Hoop126x110);
        assert_eq!(JefHoop::for_design_size(1260, 1099), JefHoop::Hoop140x200);
        assert_eq!(JefHoop::for_design_size(1259, 1100), JefHoop::Hoop140x200);
        assert_eq!(JefHoop::for_design_size(1400, 1999), JefHoop::Hoop200x200);
        assert_eq!(JefHoop::for_design_size(1999, 2000), JefHoop::Hoop110x110);
        assert_eq!(JefHoop::for_design_size(5000, 100), JefHoop::Hoop110x110);
    }

    #[test]
    fn date_format() {
        let d = JefDate::new(2026, 12, 9, 16, 17, 41);
        assert_eq!(d.to_string(), "20261209161741");
        assert_eq!(JefDate::parse("20261209161741"), Some(d));
        assert_eq!(JefDate::now().to_string().len(), 14);
    }
}
