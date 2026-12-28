//! The stitch list shared by the encoder, the writers and the readers
//! (port of the parts of pystitch `EmbPattern.py` those use).

use crate::constants::*;
use crate::encoder::{EncoderSettings, Transcoder};
use crate::thread::EmbThread;
use crate::FormatError;

/// One entry of the stitch list: Python's `[x, y, command]`.
///
/// pystitch mixes `int` and `float` coordinates (the encoder's `round`
/// produces ints, the needle starts at integer 0) and the CSV writer prints
/// them with `str()`, so `0` and `0.0` are distinguishable in its output. The
/// two private flags remember which coordinates are Python ints; they do not
/// take part in comparisons.
#[derive(Clone, Copy, Debug)]
pub struct EmbStitch {
    pub x: f64,
    pub y: f64,
    /// Command word, see [`crate::constants`]; `command & COMMAND_MASK` is the command.
    pub command: u32,
    pub(crate) int_x: bool,
    pub(crate) int_y: bool,
}

impl EmbStitch {
    pub fn new(x: f64, y: f64, command: u32) -> EmbStitch {
        EmbStitch { x, y, command, int_x: false, int_y: false }
    }
    /// The command without thread/needle/order information.
    #[inline]
    pub fn flags(&self) -> u32 {
        self.command & COMMAND_MASK
    }
}

impl PartialEq for EmbStitch {
    fn eq(&self, o: &EmbStitch) -> bool {
        self.x == o.x && self.y == o.y && self.command == o.command
    }
}

/// Port of `EmbPattern`: stitches, threads and metadata.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EmbPattern {
    pub stitches: Vec<EmbStitch>,
    pub threadlist: Vec<EmbThread>,
    /// Metadata in insertion order (a Python dict).
    pub extras: Vec<(String, String)>,
    previous_x: f64,
    previous_y: f64,
}

impl EmbPattern {
    pub fn new() -> EmbPattern {
        EmbPattern::default()
    }

    pub fn clear(&mut self) {
        *self = EmbPattern::default();
    }

    /// `pattern.extras[name] = data`
    pub fn metadata(&mut self, name: &str, data: &str) {
        match self.extras.iter_mut().find(|(k, _)| k == name) {
            Some((_, v)) => *v = data.to_string(),
            None => self.extras.push((name.to_string(), data.to_string())),
        }
    }

    pub fn get_metadata(&self, name: &str) -> Option<&str> {
        self.extras.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    pub fn add_thread(&mut self, thread: EmbThread) {
        self.threadlist.push(thread);
    }

    // --- adding stitches -------------------------------------------------

    /// `add_stitch_absolute`
    pub fn add_stitch_absolute(&mut self, cmd: u32, x: f64, y: f64) {
        self.stitches.push(EmbStitch::new(x, y, cmd));
        self.previous_x = x;
        self.previous_y = y;
    }

    /// `add_stitch_relative`
    pub fn add_stitch_relative(&mut self, cmd: u32, dx: f64, dy: f64) {
        let x = self.previous_x + dx;
        let y = self.previous_y + dy;
        self.add_stitch_absolute(cmd, x, y);
    }

    /// `insert_stitch_relative` (non-negative positions only).
    pub fn insert_stitch_relative(&mut self, position: usize, cmd: u32, dx: f64, dy: f64) {
        if position == 0 {
            self.stitches.insert(0, EmbStitch::new(dx, dy, cmd));
        } else if position == self.stitches.len() {
            self.add_stitch_relative(cmd, dx, dy);
        } else if position < self.stitches.len() {
            let p = self.stitches[position - 1];
            self.stitches.insert(position, EmbStitch::new(p.x + dx, p.y + dy, cmd));
        }
    }

    /// `add_command`: append without updating the "previous" position.
    pub fn add_command(&mut self, cmd: u32, x: f64, y: f64) {
        self.stitches.push(EmbStitch::new(x, y, cmd));
    }

    pub fn move_rel(&mut self, dx: f64, dy: f64) {
        self.add_stitch_relative(JUMP, dx, dy);
    }
    pub fn move_abs(&mut self, x: f64, y: f64) {
        self.add_stitch_absolute(JUMP, x, y);
    }
    pub fn stitch(&mut self, dx: f64, dy: f64) {
        self.add_stitch_relative(STITCH, dx, dy);
    }
    pub fn stitch_abs(&mut self, x: f64, y: f64) {
        self.add_stitch_absolute(STITCH, x, y);
    }
    pub fn stop(&mut self, dx: f64, dy: f64) {
        self.add_stitch_relative(STOP, dx, dy);
    }
    pub fn trim(&mut self, dx: f64, dy: f64) {
        self.add_stitch_relative(TRIM, dx, dy);
    }
    pub fn color_change(&mut self, dx: f64, dy: f64) {
        self.add_stitch_relative(COLOR_CHANGE, dx, dy);
    }
    pub fn end(&mut self, dx: f64, dy: f64) {
        self.add_stitch_relative(END, dx, dy);
    }

    // --- queries -----------------------------------------------------------

    /// `bounds()` / `extents()`: (min_x, min_y, max_x, max_y) over every
    /// entry of the stitch list, commands included. `(inf, inf, -inf, -inf)`
    /// when empty.
    pub fn bounds(&self) -> (f64, f64, f64, f64) {
        let (min_x, min_y, max_x, max_y, _) = self.bounds_with_int_flags();
        (min_x, min_y, max_x, max_y)
    }

    pub fn extents(&self) -> (f64, f64, f64, f64) {
        self.bounds()
    }

    /// Bounds plus "is a Python int" for each of the four values.
    pub(crate) fn bounds_with_int_flags(&self) -> (f64, f64, f64, f64, [bool; 4]) {
        let mut min_x = f64::INFINITY;
        let mut min_y = f64::INFINITY;
        let mut max_x = f64::NEG_INFINITY;
        let mut max_y = f64::NEG_INFINITY;
        let mut ints = [false; 4];
        for s in &self.stitches {
            if s.x > max_x {
                max_x = s.x;
                ints[2] = s.int_x;
            }
            if s.x < min_x {
                min_x = s.x;
                ints[0] = s.int_x;
            }
            if s.y > max_y {
                max_y = s.y;
                ints[3] = s.int_y;
            }
            if s.y < min_y {
                min_y = s.y;
                ints[1] = s.int_y;
            }
        }
        (min_x, min_y, max_x, max_y, ints)
    }

    pub fn count_stitch_commands(&self, command: u32) -> usize {
        self.stitches.iter().filter(|s| s.flags() == command).count()
    }
    pub fn count_color_changes(&self) -> usize {
        self.count_stitch_commands(COLOR_CHANGE)
    }
    pub fn count_needle_sets(&self) -> usize {
        self.count_stitch_commands(NEEDLE_SET)
    }
    pub fn count_stitches(&self) -> usize {
        self.stitches.len()
    }
    pub fn count_threads(&self) -> usize {
        self.threadlist.len()
    }

    /// `get_random_thread()`. pystitch picks a random 24-bit colour; here the
    /// colour is derived from the thread index so output is reproducible.
    /// (Only reached when a pattern has more colour changes than threads,
    /// which Ink/Stitch's stitch plans never have.)
    pub fn get_random_thread(index: usize) -> EmbThread {
        let mut h = (index as u64).wrapping_add(1).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        h ^= h >> 29;
        h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
        h ^= h >> 32;
        EmbThread { color: (h & 0xFF_FFFF) as u32, description: Some("Random".to_string()), ..Default::default() }
    }

    /// `get_thread_or_filler`
    pub fn get_thread_or_filler(&self, index: usize) -> EmbThread {
        match self.threadlist.get(index) {
            Some(t) => t.clone(),
            None => Self::get_random_thread(index),
        }
    }

    /// `fix_color_count`: ensure that there are threads for all colour blocks.
    pub fn fix_color_count(&mut self) {
        let mut thread_index = 0usize;
        let mut init_color = true;
        for s in &self.stitches {
            let data = s.flags();
            if data == STITCH || data == SEW_TO || data == NEEDLE_AT {
                if init_color {
                    thread_index += 1;
                    init_color = false;
                }
            } else if data == COLOR_CHANGE || data == COLOR_BREAK || data == NEEDLE_SET {
                init_color = true;
            }
        }
        while self.threadlist.len() < thread_index {
            let filler = self.get_thread_or_filler(self.threadlist.len());
            self.add_thread(filler);
        }
    }

    /// `interpolate_stop_as_duplicate_color`: for formats without a stop, a
    /// change to the same thread.
    pub fn interpolate_stop_as_duplicate_color(&mut self) {
        let mut thread_index = 0usize;
        for s in &mut self.stitches {
            match s.flags() {
                COLOR_CHANGE | COLOR_BREAK | NEEDLE_SET => thread_index += 1,
                STOP => {
                    let Some(thread) = self.threadlist.get(thread_index).cloned() else {
                        return; // there are no colours to duplicate
                    };
                    self.threadlist.insert(thread_index, thread);
                    s.command = COLOR_CHANGE;
                    thread_index += 1;
                }
                _ => {}
            }
        }
    }

    /// `interpolate_trims`: add TRIM commands before runs of jumps (used by
    /// the readers of formats that have no explicit trim), and with
    /// `clipping` remove runs of jumps whose net displacement is zero.
    pub fn interpolate_trims(&mut self, jumps_to_require_trim: Option<usize>, distance_to_require_trim: Option<f64>, clipping: bool) {
        if self.stitches.is_empty() {
            return;
        }
        let mut i: isize = -1;
        let mut ie: isize = self.stitches.len() as isize - 1;

        let mut x = 0.0;
        let mut y = 0.0;
        let mut jump_count = 0usize;
        let mut jump_start = 0usize;
        let mut jump_dx = 0.0;
        let mut jump_dy = 0.0;
        let mut jumping = false;
        let mut trimmed = true;
        while i < ie {
            i += 1;
            let stitch = self.stitches[i as usize];
            let dx = stitch.x - x;
            let dy = stitch.y - y;
            x = stitch.x;
            y = stitch.y;
            let command = stitch.flags();
            if command == STITCH || command == SEQUIN_EJECT {
                trimmed = false;
                jumping = false;
            } else if command == COLOR_CHANGE || command == NEEDLE_SET || command == TRIM {
                trimmed = true;
                jumping = false;
            }
            if command == JUMP {
                if !jumping {
                    jump_dx = 0.0;
                    jump_dy = 0.0;
                    jump_count = 0;
                    jump_start = i as usize;
                    jumping = true;
                }
                jump_count += 1;
                jump_dx += dx;
                jump_dy += dy;
                if !trimmed {
                    let far = match distance_to_require_trim {
                        Some(d) => f64::abs(jump_dy) > d || f64::abs(jump_dx) > d,
                        None => false,
                    };
                    if Some(jump_count) == jumps_to_require_trim || far {
                        self.insert_stitch_relative(jump_start, TRIM, 0.0, 0.0);
                        jump_start += 1; // We inserted a position, start jump has moved.
                        i += 1;
                        ie += 1;
                        trimmed = true;
                    }
                }
                if clipping && jump_dx == 0.0 && jump_dy == 0.0 {
                    // jump displacement is 0, clip trim command.
                    self.stitches.drain(jump_start..(i as usize + 1));
                    i = jump_start as isize - 1;
                    ie = self.stitches.len() as isize - 1;
                }
            }
        }
    }

    /// `get_normalized_pattern`: run the encoder over this pattern.
    pub fn get_normalized_pattern(&self, encode_settings: &EncoderSettings) -> Result<EmbPattern, FormatError> {
        let mut normal_pattern = EmbPattern::new();
        let mut transcoder = Transcoder::new(encode_settings);
        transcoder.transcode(self, &mut normal_pattern)?;
        Ok(normal_pattern)
    }
}
