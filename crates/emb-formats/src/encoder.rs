//! The pattern encoder (port of pystitch `EmbEncoder.py`, class `Transcoder`).
//!
//! Converts the middle-level commands a stitch plan is written in
//! (`NEEDLE_AT`, `SEW_TO`, `COLOR_BREAK`, …) into the low-level commands a
//! file format can store, honouring the format's limits: maximum stitch and
//! jump length, forced jumps, explicit trims, tie-on/tie-off, sequins, and the
//! thread change sequence. It also applies the translate/scale/rotate matrix.

use crate::constants::*;
use crate::matrix::EmbMatrix;
use crate::pattern::{EmbPattern, EmbStitch};
use crate::thread::EmbThread;
use crate::FormatError;

/// The `settings` dictionary of `Transcoder.__init__`. `Default` gives the
/// values pystitch uses for keys that are absent.
#[derive(Clone, Debug, PartialEq)]
pub struct EncoderSettings {
    pub max_stitch: f64,
    pub max_jump: f64,
    pub full_jump: bool,
    pub round: bool,
    pub needle_count: i64,
    pub thread_change_command: u32,
    /// One of the `CONTINGENCY_SEQUIN_*` constants.
    pub sequin_contingency: u32,
    pub writes_speeds: bool,
    pub explicit_trim: bool,
    /// `CONTINGENCY_TIE_ON_NONE` or `CONTINGENCY_TIE_ON_THREE_SMALL`.
    pub tie_on: u32,
    /// `CONTINGENCY_TIE_OFF_NONE` or `CONTINGENCY_TIE_OFF_THREE_SMALL`.
    pub tie_off: u32,
    /// One of the `CONTINGENCY_LONG_STITCH_*` constants.
    pub long_stitch_contingency: u32,
    pub translate: Option<(f64, f64)>,
    pub scale: Option<(f64, f64)>,
    /// Degrees.
    pub rotate: Option<f64>,
}

impl Default for EncoderSettings {
    fn default() -> Self {
        EncoderSettings {
            max_stitch: f64::INFINITY,
            max_jump: f64::INFINITY,
            full_jump: false,
            round: false,
            needle_count: 5,
            thread_change_command: COLOR_CHANGE,
            // strip_sequins defaults to True
            sequin_contingency: CONTINGENCY_SEQUIN_JUMP,
            writes_speeds: true,
            explicit_trim: false,
            tie_on: CONTINGENCY_TIE_ON_NONE,
            tie_off: CONTINGENCY_TIE_OFF_NONE,
            long_stitch_contingency: CONTINGENCY_LONG_STITCH_JUMP_NEEDLE,
            translate: None,
            scale: None,
            rotate: None,
        }
    }
}

/// A Python number: the value and whether it is an `int`.
#[derive(Clone, Copy, Debug)]
struct Num {
    v: f64,
    int: bool,
}

impl Num {
    const ZERO_INT: Num = Num { v: 0.0, int: true };
    #[inline]
    fn float(v: f64) -> Num {
        Num { v, int: false }
    }
}

/// `[flags, thread, needle, thread object]`
#[derive(Clone, Debug, Default)]
struct Change {
    flags: Option<u32>,
    thread: Option<u32>,
    needle: Option<i64>,
    thread_object: Option<EmbThread>,
}

/// An insertion-ordered `dict[int, Change]`.
#[derive(Default)]
struct ChangeSequence {
    entries: Vec<(usize, Change)>,
}

impl ChangeSequence {
    fn position(&self, key: usize) -> Option<usize> {
        // Keys are almost always inserted in increasing order.
        match self.entries.get(key) {
            Some((k, _)) if *k == key => Some(key),
            _ => self.entries.iter().position(|(k, _)| *k == key),
        }
    }
    /// `try: current = seq[key] except KeyError: seq[key] = current = [None] * 4`
    fn get_or_insert(&mut self, key: usize) -> usize {
        match self.position(key) {
            Some(i) => i,
            None => {
                self.entries.push((key, Change::default()));
                self.entries.len() - 1
            }
        }
    }
    fn get(&self, key: usize) -> Option<&Change> {
        self.position(key).map(|i| &self.entries[i].1)
    }
}

pub struct Transcoder<'a> {
    max_stitch: f64,
    max_jump: f64,
    full_jump: bool,
    round: bool,
    needle_count: i64,
    thread_change_command: u32,
    sequin_contingency: u32,
    writes_speeds: bool,
    explicit_trim: bool,
    tie_on_contingency: u32,
    tie_off_contingency: u32,
    long_stitch_contingency: u32,
    matrix: EmbMatrix,
    source: &'a [EmbStitch],
    source_pattern: Option<&'a EmbPattern>,
    dest: Vec<EmbStitch>,
    dest_threads: Vec<EmbThread>,
    position: usize,
    order_index: isize,
    change_sequence: ChangeSequence,
    state_trimmed: bool,
    state_sequin_mode: bool,
    state_jumping: bool,
    needle_x: Num,
    needle_y: Num,
    high_flags: u32,
}

impl<'a> Transcoder<'a> {
    pub fn new(settings: &EncoderSettings) -> Transcoder<'a> {
        let mut thread_change_command = settings.thread_change_command;
        if settings.needle_count <= 1 && thread_change_command == NEEDLE_SET {
            thread_change_command = STOP;
        }
        let mut matrix = EmbMatrix::new();
        if let Some((tx, ty)) = settings.translate {
            matrix.post_translate(tx, ty);
        }
        if let Some((sx, sy)) = settings.scale {
            matrix.post_scale(sx, sy, 0.0, 0.0);
        }
        if let Some(rotate) = settings.rotate {
            matrix.post_rotate(rotate, 0.0, 0.0);
        }
        Transcoder {
            max_stitch: settings.max_stitch,
            max_jump: settings.max_jump,
            full_jump: settings.full_jump,
            round: settings.round,
            needle_count: settings.needle_count,
            thread_change_command,
            sequin_contingency: settings.sequin_contingency,
            writes_speeds: settings.writes_speeds,
            explicit_trim: settings.explicit_trim,
            tie_on_contingency: settings.tie_on,
            tie_off_contingency: settings.tie_off,
            long_stitch_contingency: settings.long_stitch_contingency,
            matrix,
            source: &[],
            source_pattern: None,
            dest: Vec::new(),
            dest_threads: Vec::new(),
            position: 0,
            order_index: -1,
            change_sequence: ChangeSequence::default(),
            state_trimmed: true,
            state_sequin_mode: false,
            state_jumping: false,
            needle_x: Num::ZERO_INT,
            needle_y: Num::ZERO_INT,
            high_flags: 0,
        }
    }

    /// `transcode`: encode `source_pattern` into `destination_pattern`
    /// (whose stitches and threads are appended to).
    pub fn transcode(&mut self, source_pattern: &'a EmbPattern, destination_pattern: &mut EmbPattern) -> Result<(), FormatError> {
        self.source_pattern = Some(source_pattern);
        self.source = &source_pattern.stitches;
        self.dest = std::mem::take(&mut destination_pattern.stitches);
        self.dest.reserve(source_pattern.stitches.len() + 16);
        self.dest_threads = std::mem::take(&mut destination_pattern.threadlist);
        // transcode_metadata
        for (k, v) in &source_pattern.extras {
            destination_pattern.metadata(k, v);
        }
        let result = self.transcode_main();
        destination_pattern.stitches = std::mem::take(&mut self.dest);
        destination_pattern.threadlist = std::mem::take(&mut self.dest_threads);
        result
    }

    fn get_thread_or_filler(&self, index: usize) -> EmbThread {
        match self.source_pattern {
            Some(p) => p.get_thread_or_filler(index),
            None => EmbPattern::get_random_thread(index),
        }
    }

    /// `build_thread_change_sequence` (with `get_as_thread_change_sequence_events`
    /// inlined): plan out all the colour changes of the file.
    fn build_thread_change_sequence(&self) -> ChangeSequence {
        let mut change_sequence = ChangeSequence::default();
        let mut lookahead_index = 0usize;
        change_sequence.get_or_insert(0);

        // Generates the sequence change events with their relevant indexes.
        // If there is a sewing event prior to the thread sequence event, the
        // first event is indexed as 1. If the first event is a discrete event,
        // occurring before the sewing starts it's indexed as zero.
        let mut current_index = 0usize;
        for stitch in self.source {
            let (flags, thread, needle, order) = decode_embroidery_command(stitch.command);
            if current_index == 0 && (flags == STITCH || flags == SEW_TO || flags == NEEDLE_AT || flags == SEQUIN_EJECT) {
                current_index = 1;
            }
            let event_index = if flags == SET_CHANGE_SEQUENCE {
                None
            } else if flags == NEEDLE_SET || flags == COLOR_CHANGE || flags == COLOR_BREAK {
                let i = current_index;
                current_index += 1;
                Some(i)
            } else {
                continue;
            };

            let current = match event_index {
                None => match order {
                    None => {
                        let c = change_sequence.get_or_insert(lookahead_index);
                        lookahead_index += 1;
                        c
                    }
                    Some(order) => change_sequence.get_or_insert(order as usize),
                },
                Some(index) => {
                    let c = change_sequence.get_or_insert(index);
                    if index >= lookahead_index {
                        lookahead_index = index + 1;
                    }
                    c
                }
            };
            let thread_object = thread.map(|t| self.get_thread_or_filler(t as usize));
            let current = &mut change_sequence.entries[current].1;
            if flags == COLOR_CHANGE || flags == NEEDLE_SET {
                current.flags = Some(flags);
            }
            if let Some(thread) = thread {
                current.thread = Some(thread);
                current.thread_object = thread_object;
            }
            if let Some(needle) = needle {
                current.needle = Some(needle as i64);
            }
        }

        let needle_limit = self.needle_count;
        let mut thread_index = 0u32;
        let mut needle_index = 1i64;
        for i in 0..change_sequence.entries.len() {
            let filler_index = {
                let s = &mut change_sequence.entries[i].1;
                if s.flags.is_none() {
                    s.flags = Some(self.thread_change_command);
                }
                if s.thread.is_none() {
                    s.thread = Some(thread_index);
                    thread_index += 1;
                }
                if s.needle.is_none() {
                    let mut n = needle_index;
                    if n > needle_limit {
                        // (a needle count of zero raises ZeroDivisionError in Python)
                        n = if needle_limit > 0 { (n - 1) % needle_limit } else { 0 };
                        n += 1;
                    }
                    s.needle = Some(n);
                    needle_index += 1;
                }
                if s.thread_object.is_none() {
                    s.thread
                } else {
                    None
                }
            };
            if let Some(t) = filler_index {
                change_sequence.entries[i].1.thread_object = Some(self.get_thread_or_filler(t as usize));
            }
        }
        change_sequence
    }

    /// `transcode_main`: converts middle-level commands and potentially
    /// incompatible commands into format friendly low-level commands.
    fn transcode_main(&mut self) -> Result<(), FormatError> {
        let source = self.source;
        self.state_trimmed = true;
        self.needle_x = Num::ZERO_INT;
        self.needle_y = Num::ZERO_INT;
        self.position = 0;
        self.order_index = -1;
        self.change_sequence = self.build_thread_change_sequence();
        if self.thread_change_command == NEEDLE_SET {
            if let Some(p) = self.source_pattern {
                self.dest_threads.extend(p.threadlist.iter().cloned());
            }
        }

        let mut flags = NO_COMMAND;
        for (position, stitch) in source.iter().enumerate() {
            self.position = position;
            let (px, py) = self.matrix.point_in_matrix_space(stitch.x, stitch.y);
            let (x, y) = if self.round {
                // Python 3 round(): half to even, result is an int.
                (Num { v: px.round_ties_even(), int: true }, Num { v: py.round_ties_even(), int: true })
            } else {
                (Num::float(px), Num::float(py))
            };
            flags = stitch.command & COMMAND_MASK;
            self.high_flags = stitch.command & FLAGS_MASK;

            match flags {
                STITCH => {
                    if self.state_trimmed {
                        self.declare_not_trimmed()?;
                        self.jump_to_within_stitchrange(x, y)?;
                        self.stitch_at(x, y);
                        self.tie_on();
                    } else if self.state_jumping {
                        self.needle_to(x, y)?;
                        self.state_jumping = false;
                    } else {
                        self.stitch_with_contingency(x, y)?;
                    }
                }
                NEEDLE_AT => {
                    if self.state_trimmed {
                        self.declare_not_trimmed()?;
                        self.jump_to_within_stitchrange(x, y)?;
                        self.stitch_at(x, y);
                        self.tie_on();
                    } else if self.state_jumping {
                        self.needle_to(x, y)?;
                        self.state_jumping = false;
                    } else {
                        self.needle_to(x, y)?;
                    }
                }
                SEW_TO => {
                    if self.state_trimmed {
                        self.declare_not_trimmed()?;
                        self.jump_to_within_stitchrange(x, y)?;
                        self.stitch_at(x, y);
                        self.tie_on();
                    } else if self.state_jumping {
                        self.needle_to(x, y)?;
                        self.state_jumping = false;
                    } else {
                        self.sew_to(x, y)?;
                    }
                }

                // Middle Level Commands.
                STITCH_BREAK => self.state_jumping = true,
                FRAME_EJECT => {
                    self.tie_off_and_trim_if_needed();
                    self.jump_to(x, y)?;
                    self.stop_here();
                }
                SEQUENCE_BREAK => self.tie_off_and_trim_if_needed(),
                COLOR_BREAK => self.color_break()?,
                TIE_OFF => self.tie_off(),
                TIE_ON => self.tie_on(),

                // Core Commands.
                TRIM => self.tie_off_and_trim_if_needed(),
                JUMP => {
                    if !self.state_jumping {
                        self.jump_to(x, y)?;
                    }
                }
                SEQUIN_MODE => self.toggle_sequins(),
                SEQUIN_EJECT => {
                    if self.state_trimmed {
                        self.declare_not_trimmed()?;
                        self.jump_to_within_stitchrange(x, y)?;
                        self.stitch_at(x, y);
                        self.tie_on();
                    }
                    if !self.state_sequin_mode {
                        self.toggle_sequins();
                    }
                    self.sequin_at(x, y)?;
                }
                COLOR_CHANGE => self.tie_off_trim_color_change()?,
                NEEDLE_SET => self.tie_off_trim_color_change()?,
                STOP => self.stop_here(),
                SLOW => self.slow_command_here(),
                FAST => self.fast_command_here(),
                END => {
                    self.end_here();
                    break;
                }

                // On-the-fly Settings Commands.
                CONTINGENCY_TIE_ON_THREE_SMALL => self.tie_on_contingency = CONTINGENCY_TIE_ON_THREE_SMALL,
                CONTINGENCY_TIE_OFF_THREE_SMALL => self.tie_off_contingency = CONTINGENCY_TIE_OFF_THREE_SMALL,
                CONTINGENCY_TIE_ON_NONE => self.tie_on_contingency = CONTINGENCY_TIE_ON_NONE,
                CONTINGENCY_TIE_OFF_NONE => self.tie_off_contingency = CONTINGENCY_TIE_OFF_NONE,
                OPTION_MAX_JUMP_LENGTH => self.max_jump = stitch.x,
                OPTION_MAX_STITCH_LENGTH => self.max_stitch = stitch.x,
                OPTION_EXPLICIT_TRIM => self.explicit_trim = true,
                OPTION_IMPLICIT_TRIM => self.explicit_trim = false,
                CONTINGENCY_LONG_STITCH_NONE => self.long_stitch_contingency = CONTINGENCY_LONG_STITCH_NONE,
                CONTINGENCY_LONG_STITCH_JUMP_NEEDLE => self.long_stitch_contingency = CONTINGENCY_LONG_STITCH_JUMP_NEEDLE,
                CONTINGENCY_LONG_STITCH_SEW_TO => self.long_stitch_contingency = CONTINGENCY_LONG_STITCH_SEW_TO,
                CONTINGENCY_SEQUIN_REMOVE => {
                    if self.state_sequin_mode {
                        self.toggle_sequins(); // if sequin_mode, turn it off.
                    }
                    self.sequin_contingency = CONTINGENCY_SEQUIN_REMOVE;
                }
                CONTINGENCY_SEQUIN_STITCH => {
                    if self.state_sequin_mode {
                        self.toggle_sequins();
                    }
                    self.sequin_contingency = CONTINGENCY_SEQUIN_STITCH;
                }
                CONTINGENCY_SEQUIN_JUMP => {
                    if self.state_sequin_mode {
                        self.toggle_sequins();
                    }
                    self.sequin_contingency = CONTINGENCY_SEQUIN_JUMP;
                }
                CONTINGENCY_SEQUIN_UTILIZE => self.sequin_contingency = CONTINGENCY_SEQUIN_UTILIZE,
                MATRIX_TRANSLATE => self.matrix.post_translate(stitch.x, stitch.y),
                MATRIX_SCALE_ORIGIN => self.matrix.post_scale(stitch.x, stitch.y, 0.0, 0.0),
                MATRIX_ROTATE_ORIGIN => self.matrix.post_rotate(stitch.x, 0.0, 0.0),
                MATRIX_SCALE => {
                    self.matrix.inverse();
                    let q = self.matrix.point_in_matrix_space(self.needle_x.v, self.needle_y.v);
                    self.matrix.inverse();
                    self.matrix.post_scale(stitch.x, stitch.y, q.0, q.1);
                }
                MATRIX_ROTATE => {
                    self.matrix.inverse();
                    let q = self.matrix.point_in_matrix_space(self.needle_x.v, self.needle_y.v);
                    self.matrix.inverse();
                    self.matrix.post_rotate(stitch.x, q.0, q.1);
                }
                MATRIX_RESET => self.matrix.reset(),
                _ => {}
            }
        }
        if flags != END {
            self.end_here();
        }
        Ok(())
    }

    fn update_needle_position(&mut self, x: Num, y: Num) {
        self.needle_x = x;
        self.needle_y = y;
    }

    fn declare_not_trimmed(&mut self) -> Result<(), FormatError> {
        if self.order_index == -1 {
            self.next_change_sequence()?;
        }
        self.state_trimmed = false;
        Ok(())
    }

    fn push(&mut self, x: Num, y: Num, command: u32) {
        self.dest.push(EmbStitch { x: x.v, y: y.v, command, int_x: x.int, int_y: y.int });
    }

    fn add_thread_change(&mut self, command: u32, thread: Option<u32>, needle: Option<i64>) {
        let cmd = encode_thread_change(command, thread, needle.map(|n| n as u32), None);
        self.push(self.needle_x, self.needle_y, cmd);
    }

    /// `add(flags)`: at the needle position.
    fn add_here(&mut self, flags: u32) {
        self.push(self.needle_x, self.needle_y, flags | self.high_flags);
    }

    /// `add(flags, x, y)`
    fn add(&mut self, flags: u32, x: Num, y: Num) {
        self.push(x, y, flags | self.high_flags);
    }

    /// Looks forward from the current position and determines if any more
    /// stitching will occur. (As in the Python, the comparison is against the
    /// whole command word, not the masked command.)
    fn lookahead_stitch(&self) -> bool {
        for stitch in &self.source[self.position.min(self.source.len())..] {
            match stitch.command {
                STITCH | NEEDLE_AT | SEW_TO | TIE_ON | SEQUIN_EJECT => return true,
                END => return false,
                _ => {}
            }
        }
        false
    }

    /// Implements colour break: adds colour changes as needed only.
    fn color_break(&mut self) -> Result<(), FormatError> {
        if self.order_index < 0 {
            return Ok(()); // We haven't stitched anything, colorbreak happens, before start. Ignore.
        }
        if !self.state_trimmed {
            self.tie_off();
            if self.explicit_trim {
                self.trim_here();
            }
        }
        if !self.lookahead_stitch() {
            return Ok(()); // No more stitching will happen, colorchange unneeded.
        }
        self.next_change_sequence()?;
        self.state_trimmed = true;
        Ok(())
    }

    fn tie_off_trim_color_change(&mut self) -> Result<(), FormatError> {
        if !self.state_trimmed {
            self.tie_off();
            if self.explicit_trim {
                self.trim_here();
            }
        }
        self.next_change_sequence()?;
        self.state_trimmed = true;
        Ok(())
    }

    fn tie_off_and_trim_if_needed(&mut self) {
        if !self.state_trimmed {
            self.tie_off_and_trim();
        }
    }

    fn tie_off_and_trim(&mut self) {
        self.tie_off();
        self.trim_here();
    }

    fn tie_off(&mut self) {
        if self.tie_off_contingency == CONTINGENCY_TIE_OFF_THREE_SMALL {
            // `stitches[position - 1]`: Python's index -1 wraps to the last entry.
            let index = if self.position == 0 { self.source.len().wrapping_sub(1) } else { self.position - 1 };
            self.lock_towards(index);
        }
    }

    fn tie_on(&mut self) {
        if self.tie_on_contingency == CONTINGENCY_TIE_ON_THREE_SMALL {
            self.lock_towards(self.position + 1);
        }
    }

    fn lock_towards(&mut self, index: usize) {
        // IndexError: must be an island stitch. jump-stitch-jump
        let Some(b) = self.source.get(index).copied() else { return };
        let (bx, by) = self.matrix.point_in_matrix_space(b.x, b.y);
        let flags = b.command;
        if flags == STITCH || flags == NEEDLE_AT || flags == SEW_TO || flags == SEQUIN_EJECT {
            self.lock_stitch(self.needle_x.v, self.needle_y.v, bx, by, self.max_stitch);
        }
    }

    fn trim_here(&mut self) {
        if self.state_sequin_mode {
            // Can't trim in sequin mode. DST uses jumps to trigger sequin eject and to trim.
            self.toggle_sequins();
        }
        self.add_here(TRIM);
        self.state_trimmed = true;
    }

    /// Sequin mode toggle can be called whenever but will only actually turn
    /// on if set to utilize mode for the sequin contingency.
    fn toggle_sequins(&mut self) {
        if self.sequin_contingency == CONTINGENCY_SEQUIN_UTILIZE {
            self.add_here(SEQUIN_MODE);
            self.state_sequin_mode = !self.state_sequin_mode;
        }
    }

    /// Jumps close enough to stitch a position in x,y without violating the
    /// length constraints.
    fn jump_to_within_stitchrange(&mut self, new_x: Num, new_y: Num) -> Result<(), FormatError> {
        let (x0, y0) = (self.needle_x, self.needle_y);
        self.interpolate_gap_stitches(x0, y0, new_x, new_y, self.max_jump, JUMP)?;
        if self.full_jump && (self.needle_x.v != new_x.v || self.needle_y.v != new_y.v) {
            self.jump_at(new_x, new_y);
        }
        Ok(())
    }

    fn jump_to(&mut self, new_x: Num, new_y: Num) -> Result<(), FormatError> {
        let (x0, y0) = (self.needle_x, self.needle_y);
        self.interpolate_gap_stitches(x0, y0, new_x, new_y, self.max_jump, JUMP)?;
        self.jump_at(new_x, new_y);
        Ok(())
    }

    fn jump_at(&mut self, new_x: Num, new_y: Num) {
        if self.state_sequin_mode {
            self.toggle_sequins(); // can't jump with sequin mode on.
        }
        self.add(JUMP, new_x, new_y);
        self.update_needle_position(new_x, new_y);
    }

    fn stitch_with_contingency(&mut self, new_x: Num, new_y: Num) -> Result<(), FormatError> {
        if self.long_stitch_contingency == CONTINGENCY_LONG_STITCH_SEW_TO {
            self.sew_to(new_x, new_y)
        } else if self.long_stitch_contingency == CONTINGENCY_LONG_STITCH_JUMP_NEEDLE {
            self.needle_to(new_x, new_y)
        } else {
            self.stitch_at(new_x, new_y);
            Ok(())
        }
    }

    /// Stitches to a specific location, with the emphasis on sewing.
    /// Subdivides long stitches into additional stitches.
    fn sew_to(&mut self, new_x: Num, new_y: Num) -> Result<(), FormatError> {
        let (x0, y0) = (self.needle_x, self.needle_y);
        self.interpolate_gap_stitches(x0, y0, new_x, new_y, self.max_stitch, STITCH)?;
        self.stitch_at(new_x, new_y);
        Ok(())
    }

    /// Insert needle at specific location, emphasis on the needle. Uses jumps
    /// to avoid needle penetrations where possible.
    fn needle_to(&mut self, new_x: Num, new_y: Num) -> Result<(), FormatError> {
        let (x0, y0) = (self.needle_x, self.needle_y);
        self.interpolate_gap_stitches(x0, y0, new_x, new_y, self.max_stitch, JUMP)?;
        self.stitch_at(new_x, new_y);
        Ok(())
    }

    /// Inserts a stitch at the specific location. Should have already been
    /// checked for constraints.
    fn stitch_at(&mut self, new_x: Num, new_y: Num) {
        self.add(STITCH, new_x, new_y);
        self.update_needle_position(new_x, new_y);
    }

    /// Sequin ejects at position with the proper sequin contingency.
    fn sequin_at(&mut self, new_x: Num, new_y: Num) -> Result<(), FormatError> {
        let contingency = self.sequin_contingency;
        if contingency == CONTINGENCY_SEQUIN_REMOVE {
            // Do not update the needle position or declare untrimmed.
            return Ok(());
        }
        let (x0, y0) = (self.needle_x, self.needle_y);
        self.interpolate_gap_stitches(x0, y0, new_x, new_y, self.max_stitch, STITCH)?;
        if contingency == CONTINGENCY_SEQUIN_UTILIZE {
            self.add(SEQUIN_EJECT, new_x, new_y);
        } else if contingency == CONTINGENCY_SEQUIN_JUMP {
            self.add(JUMP, new_x, new_y);
        } else if contingency == CONTINGENCY_SEQUIN_STITCH {
            self.add(STITCH, new_x, new_y);
        }
        self.update_needle_position(new_x, new_y);
        Ok(())
    }

    fn slow_command_here(&mut self) {
        if self.writes_speeds {
            self.add_here(SLOW);
        }
    }

    fn fast_command_here(&mut self) {
        if self.writes_speeds {
            self.add_here(FAST);
        }
    }

    fn stop_here(&mut self) {
        self.add_here(STOP);
        self.state_trimmed = true;
    }

    fn end_here(&mut self) {
        self.add_here(END);
        self.state_trimmed = true;
    }

    fn next_change_sequence(&mut self) -> Result<(), FormatError> {
        self.order_index += 1;
        let change = self
            .change_sequence
            .get(self.order_index as usize)
            .cloned()
            .ok_or_else(|| FormatError::Encode(format!("no thread change sequence entry {}", self.order_index)))?;
        let thread_object = change.thread_object.unwrap_or_default();
        if self.thread_change_command == COLOR_CHANGE {
            self.dest_threads.push(thread_object);
            if self.order_index != 0 {
                self.add_thread_change(COLOR_CHANGE, change.thread, change.needle);
            }
        } else if self.thread_change_command == NEEDLE_SET {
            // We do not append the thread, we already have all threads
            self.add_thread_change(NEEDLE_SET, change.thread, change.needle);
        } else if self.thread_change_command == STOP {
            self.dest_threads.push(thread_object);
            self.add_thread_change(STOP, change.thread, change.needle);
        }
        self.state_trimmed = true;
        Ok(())
    }

    /// Command sequence line to x, y, respecting length as maximum. This does
    /// not arrive at (x, y), it steps to within striking distance: the next
    /// step can arrive there without violating the constraint. If the points
    /// are already in range, this does nothing.
    fn interpolate_gap_stitches(&mut self, x0: Num, y0: Num, x1: Num, y1: Num, max_length: f64, data: u32) -> Result<(), FormatError> {
        let distance_x = x1.v - x0.v;
        let distance_y = y1.v - y0.v;
        if f64::abs(distance_x) > max_length || f64::abs(distance_y) > max_length {
            if data == JUMP && self.state_sequin_mode {
                self.toggle_sequins(); // can't jump with sequin mode on.
            }
            let steps_x = f64::abs(distance_x / (max_length * 1.0)).ceil();
            let steps_y = f64::abs(distance_y / (max_length * 1.0)).ceil();
            let steps = if steps_x > steps_y { steps_x } else { steps_y };
            // Python raises ZeroDivisionError / OverflowError / ValueError for
            // a zero maximum or non-finite coordinates.
            if !steps.is_finite() {
                return Err(FormatError::Encode(format!(
                    "cannot split a move of ({distance_x}, {distance_y}) into steps of at most {max_length}"
                )));
            }
            let step_size_x = distance_x / steps;
            let step_size_y = distance_y / steps;
            let mut qx = x0.v;
            let mut qy = y0.v;
            let command = data | self.high_flags;
            let n = steps as u64;
            for _ in 1..n {
                // we need the gap stitches only, not start or end stitch.
                qx += step_size_x;
                qy += step_size_y;
                self.dest.push(EmbStitch::new(qx, qy, command));
                self.update_needle_position(Num::float(qx), Num::float(qy));
            }
        }
        Ok(())
    }

    /// Tie-on, tie-off. Lock stitch from current location towards anchor
    /// location. Ends again at lock location. May not exceed `max_length` in
    /// the process.
    fn lock_stitch(&mut self, x: f64, y: f64, mut anchor_x: f64, mut anchor_y: f64, max_length: f64) {
        let length = distance(x, y, anchor_x, anchor_y);
        if length > max_length {
            let p = oriented(x, y, anchor_x, anchor_y, max_length);
            anchor_x = p.0;
            anchor_y = p.1;
        }
        for amount in [0.33, 0.66, 0.33, 0.0] {
            self.dest.push(EmbStitch::new(towards(x, anchor_x, amount), towards(y, anchor_y, amount), STITCH));
        }
    }
}

fn distance_squared(x0: f64, y0: f64, x1: f64, y1: f64) -> f64 {
    let mut dx = x1 - x0;
    let mut dy = y1 - y0;
    dx *= dx;
    dy *= dy;
    dx + dy
}

fn distance(x0: f64, y0: f64, x1: f64, y1: f64) -> f64 {
    distance_squared(x0, y0, x1, y1).sqrt()
}

/// amount between [0,1] -> [a,b]
fn towards(a: f64, b: f64, amount: f64) -> f64 {
    (amount * (b - a)) + a
}

fn angle_radians(x0: f64, y0: f64, x1: f64, y1: f64) -> f64 {
    (y1 - y0).atan2(x1 - x0)
}

/// from x0,y0 in the direction of x1,y1 in the distance of r
fn oriented(x0: f64, y0: f64, x1: f64, y1: f64, r: f64) -> (f64, f64) {
    let radians = angle_radians(x0, y0, x1, y1);
    (x0 + (r * radians.cos()), y0 + (r * radians.sin()))
}
