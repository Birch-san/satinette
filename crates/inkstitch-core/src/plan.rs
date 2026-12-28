//! Stitches, stitch groups, colour blocks and the stitch plan
//! (port of `lib/stitch_plan/{stitch,stitch_group,color_block,stitch_plan}.py`).

use crate::design::Color;
use crate::geom::{Point, PIXELS_PER_MM};
use crate::lock::LockStitch;
use serde::Serialize;

/// Opaque markers recording where a stitch came from. Ink/Stitch uses string
/// sets; a bit set is equivalent and free to copy.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize)]
pub struct Tags(pub u32);

impl Tags {
    pub const NONE: Tags = Tags(0);
    pub const LOCK_STITCH: Tags = Tags(1 << 0);
    pub const SATIN_COLUMN: Tags = Tags(1 << 1);
    pub const SATIN_COLUMN_EDGE: Tags = Tags(1 << 2);
    pub const SATIN_COLUMN_UNDERLAY: Tags = Tags(1 << 3);
    pub const SATIN_CENTER_WALK: Tags = Tags(1 << 4);
    pub const SATIN_CONTOUR_UNDERLAY: Tags = Tags(1 << 5);
    pub const SATIN_ZIGZAG_UNDERLAY: Tags = Tags(1 << 6);
    pub const SATIN_SPLIT_STITCH: Tags = Tags(1 << 7);
    pub const AUTO_FILL: Tags = Tags(1 << 8);
    pub const AUTO_FILL_TOP: Tags = Tags(1 << 9);
    pub const AUTO_FILL_UNDERLAY: Tags = Tags(1 << 10);
    pub const AUTO_FILL_TRAVEL: Tags = Tags(1 << 11);
    pub const FILL_ROW_START: Tags = Tags(1 << 12);
    pub const FILL_ROW_END: Tags = Tags(1 << 13);
    pub const FILL_ROW: Tags = Tags(1 << 14);
    pub const ROW_END: Tags = Tags(1 << 15);
    pub const RUNNING_STITCH: Tags = Tags(1 << 16);
    pub const SIMPLE_SATIN: Tags = Tags(1 << 17);
    pub const MANUAL_STITCH: Tags = Tags(1 << 18);
    pub const RIPPLE_STITCH: Tags = Tags(1 << 19);
    pub const GUIDED_FILL: Tags = Tags(1 << 20);
    pub const CONTOUR_FILL: Tags = Tags(1 << 21);
    pub const CIRCULAR_FILL: Tags = Tags(1 << 22);
    pub const MEANDER_FILL: Tags = Tags(1 << 23);
    pub const LINEAR_GRADIENT_FILL: Tags = Tags(1 << 24);
    pub const LEGACY_FILL: Tags = Tags(1 << 25);
    pub const PULL_COMPENSATED: Tags = Tags(1 << 26);
    pub const SPLIT_STITCH: Tags = Tags(1 << 27);
    pub const BEAN_STITCH: Tags = Tags(1 << 28);
    pub const TRAVEL: Tags = Tags(1 << 29);
    pub const UNDERLAY: Tags = Tags(1 << 30);
    pub const CROSS_STITCH: Tags = Tags(1 << 31);

    #[inline]
    pub fn has(self, t: Tags) -> bool {
        self.0 & t.0 != 0
    }
    #[inline]
    pub fn with(self, t: Tags) -> Tags {
        Tags(self.0 | t.0)
    }
    #[inline]
    pub fn add(&mut self, t: Tags) {
        self.0 |= t.0;
    }
}

impl std::ops::BitOr for Tags {
    type Output = Tags;
    fn bitor(self, o: Tags) -> Tags {
        Tags(self.0 | o.0)
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Serialize)]
pub struct Stitch {
    pub x: f64,
    pub y: f64,
    pub jump: bool,
    pub stop: bool,
    pub trim: bool,
    pub color_change: bool,
    /// Per-stitch override (px) of the global minimum stitch length.
    pub min_stitch_length: Option<f64>,
    pub tags: Tags,
    /// Index into `Design::objects` of the object this stitch came from
    /// ([`Stitch::NO_SOURCE`] if unknown). Set by `Element::embroider`; lets
    /// a front end map stitches back to the objects that produced them.
    pub source: u32,
}

impl Stitch {
    pub const NO_SOURCE: u32 = u32::MAX;

    #[inline]
    pub fn new(x: f64, y: f64) -> Stitch {
        Stitch { x, y, jump: false, stop: false, trim: false, color_change: false, min_stitch_length: None, tags: Tags::NONE, source: Stitch::NO_SOURCE }
    }
    #[inline]
    pub fn at(p: Point) -> Stitch {
        Stitch::new(p.x, p.y)
    }
    #[inline]
    pub fn tagged(p: Point, tags: Tags) -> Stitch {
        Stitch { tags, ..Stitch::new(p.x, p.y) }
    }
    #[inline]
    pub fn point(&self) -> Point {
        Point::new(self.x, self.y)
    }
    #[inline]
    pub fn is_terminator(&self) -> bool {
        self.trim || self.stop || self.color_change
    }
    #[inline]
    pub fn has_tag(&self, t: Tags) -> bool {
        self.tags.has(t)
    }
    #[inline]
    pub fn add_tag(&mut self, t: Tags) {
        self.tags.add(t);
    }
    pub fn offset(&self, by: Point) -> Stitch {
        Stitch { x: self.x + by.x, y: self.y + by.y, ..*self }
    }
}

impl From<Point> for Stitch {
    fn from(p: Point) -> Stitch {
        Stitch::at(p)
    }
}

/// A run of stitches from one element. Jumps may be inserted between groups
/// but never inside one.
#[derive(Clone, Debug, Default)]
pub struct StitchGroup {
    pub color: Color,
    pub stitches: Vec<Stitch>,
    /// Per-element override (px) of the collapse length.
    pub min_jump_stitch_length: Option<f64>,
    pub trim_after: bool,
    pub stop_after: bool,
    /// (tack-down at start, lock at end)
    pub lock_stitches: (Option<LockStitch>, Option<LockStitch>),
    pub force_lock_stitches: bool,
}

impl StitchGroup {
    pub fn new(color: Color) -> StitchGroup {
        StitchGroup { color, ..Default::default() }
    }
    pub fn with_stitches(color: Color, stitches: Vec<Stitch>) -> StitchGroup {
        StitchGroup { color, stitches, ..Default::default() }
    }
    pub fn from_points(color: Color, points: impl IntoIterator<Item = Point>, tags: Tags) -> StitchGroup {
        StitchGroup { color, stitches: points.into_iter().map(|p| Stitch::tagged(p, tags)).collect(), ..Default::default() }
    }
    pub fn len(&self) -> usize {
        self.stitches.len()
    }
    pub fn is_empty(&self) -> bool {
        self.stitches.is_empty()
    }
    pub fn add_point(&mut self, p: Point, tags: Tags) {
        self.stitches.push(Stitch::tagged(p, tags));
    }
    pub fn add_tags(&mut self, tags: Tags) {
        for s in &mut self.stitches {
            s.tags.add(tags);
        }
    }
    pub fn set_minimum_stitch_length(&mut self, min: Option<f64>) {
        for s in &mut self.stitches {
            s.min_stitch_length = min;
        }
    }
    pub fn last_point(&self) -> Option<Point> {
        self.stitches.last().map(Stitch::point)
    }
    /// `pos_start == true` for the tack-down, false for the lock at the end.
    /// `None` when there are no lock stitches to add.
    pub fn get_lock_stitches(&self, pos_start: bool, disable_ties: bool) -> Option<Vec<Stitch>> {
        if self.stitches.len() < 2 {
            return None;
        }
        if disable_ties {
            return None;
        }
        let lock = if pos_start { self.lock_stitches.0.as_ref() } else { self.lock_stitches.1.as_ref() }?;
        let mut stitches = lock.stitches(&self.stitches, pos_start);
        let source = self.stitches[0].source;
        for s in &mut stitches {
            s.source = source;
        }
        if stitches.is_empty() {
            None
        } else {
            Some(stitches)
        }
    }
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct ColorBlock {
    pub color: Color,
    pub stitches: Vec<Stitch>,
}

impl ColorBlock {
    pub fn new(color: Color) -> ColorBlock {
        ColorBlock { color, stitches: Vec::new() }
    }
    pub fn len(&self) -> usize {
        self.stitches.len()
    }
    pub fn is_empty(&self) -> bool {
        self.stitches.is_empty()
    }
    /// Append a command stitch (trim / stop / colour change) at the position
    /// of the last stitch.
    fn add_command(&mut self, f: impl FnOnce(&mut Stitch)) {
        let Some(last) = self.stitches.last() else {
            return;
        };
        let mut s = Stitch::new(last.x, last.y);
        s.source = last.source;
        f(&mut s);
        self.stitches.push(s);
    }
    pub fn add_trim(&mut self) {
        self.add_command(|s| s.trim = true);
    }
    pub fn add_stop(&mut self) {
        self.add_command(|s| s.stop = true);
    }
    pub fn add_color_change(&mut self) {
        self.add_command(|s| s.color_change = true);
    }

    pub fn estimated_thread(&self) -> f64 {
        self.stitches.windows(2).map(|w| w[0].point().distance(w[1].point())).sum()
    }
    pub fn num_trims(&self) -> usize {
        self.stitches.iter().filter(|s| s.trim).count()
    }
    pub fn num_stops(&self) -> usize {
        self.stitches.iter().filter(|s| s.stop).count()
    }
    pub fn num_jumps(&self) -> usize {
        self.stitches.iter().filter(|s| s.jump).count()
    }

    pub fn filter_duplicate_stitches(&mut self, min_stitch_len_mm: f64) {
        if self.stitches.is_empty() {
            return;
        }
        let min_stitch_len = min_stitch_len_mm * PIXELS_PER_MM;
        let mut out: Vec<Stitch> = Vec::with_capacity(self.stitches.len());
        out.push(self.stitches[0]);
        for stitch in &self.stitches[1..] {
            let prev = out.last().unwrap();
            if prev.jump || stitch.stop || stitch.trim || stitch.color_change {
                // always keep
            } else if stitch.has_tag(Tags::LOCK_STITCH) {
                // always keep
            } else {
                let length = stitch.point().distance(prev.point());
                // Python: `stitch.min_stitch_length or min_stitch_len` (0 is falsy)
                let min_length = match stitch.min_stitch_length {
                    Some(v) if v != 0.0 => v,
                    _ => min_stitch_len,
                };
                if length <= min_length {
                    continue;
                }
            }
            out.push(*stitch);
        }
        self.stitches = out;
    }

    pub fn bounding_box(&self) -> Option<(f64, f64, f64, f64)> {
        crate::geom::bounding_box(self.stitches.iter().map(Stitch::point)).map(|(lo, hi)| (lo.x, lo.y, hi.x, hi.y))
    }
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct StitchPlan {
    pub color_blocks: Vec<ColorBlock>,
}

impl StitchPlan {
    pub fn num_stitches(&self) -> usize {
        self.color_blocks.iter().map(ColorBlock::len).sum()
    }
    pub fn num_trims(&self) -> usize {
        self.color_blocks.iter().map(ColorBlock::num_trims).sum()
    }
    pub fn num_stops(&self) -> usize {
        self.color_blocks.iter().map(ColorBlock::num_stops).sum()
    }
    pub fn num_jumps(&self) -> usize {
        self.color_blocks.iter().map(ColorBlock::num_jumps).sum()
    }
    /// (minx, miny, maxx, maxy) in px.
    pub fn bounding_box(&self) -> Option<(f64, f64, f64, f64)> {
        let mut it = self.color_blocks.iter().filter_map(ColorBlock::bounding_box);
        let first = it.next()?;
        Some(it.fold(first, |a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3))))
    }
    pub fn dimensions_mm(&self) -> (f64, f64) {
        match self.bounding_box() {
            Some((x0, y0, x1, y1)) => ((x1 - x0) / PIXELS_PER_MM, (y1 - y0) / PIXELS_PER_MM),
            None => (0.0, 0.0),
        }
    }
    /// Thread length in metres.
    pub fn estimated_thread_m(&self) -> f64 {
        self.color_blocks.iter().map(ColorBlock::estimated_thread).sum::<f64>() / PIXELS_PER_MM / 1000.0
    }
    pub fn filter_duplicate_stitches(&mut self, min_stitch_len_mm: f64) {
        for b in &mut self.color_blocks {
            b.filter_duplicate_stitches(min_stitch_len_mm);
        }
    }
    pub fn iter_stitches(&self) -> impl Iterator<Item = (&ColorBlock, &Stitch)> {
        self.color_blocks.iter().flat_map(|b| b.stitches.iter().map(move |s| (b, s)))
    }
}

/// Port of `stitch_groups_to_stitch_plan`: applies trim/stop instructions,
/// adds tie-ins and tie-offs, and inserts jumps between groups.
///
/// Ours: with `trim_jumps_mm`, a jump between groups of the same colour
/// that is longer than that gets a trim after its tie-off.
pub fn stitch_groups_to_stitch_plan(
    stitch_groups: &[StitchGroup],
    collapse_len_mm: f64,
    min_stitch_len_mm: f64,
    disable_ties: bool,
    trim_jumps_mm: Option<f64>,
) -> StitchPlan {
    let mut plan = StitchPlan::default();
    let Some(first) = stitch_groups.first() else {
        return plan;
    };
    let collapse_len = collapse_len_mm * PIXELS_PER_MM;

    plan.color_blocks.push(ColorBlock::new(first.color));
    let mut previous: Option<&StitchGroup> = None;
    let mut need_tie_in = true;

    for group in stitch_groups {
        if group.stitches.is_empty() {
            continue;
        }
        let block_color = plan.color_blocks.last().unwrap().color;
        if block_color != group.color {
            // A colour block holding no stitches yet simply takes the colour
            // (Python compares ThreadColor objects; an empty first block can
            // only arise when the leading groups were empty).
            if plan.color_blocks.last().unwrap().is_empty() {
                plan.color_blocks.last_mut().unwrap().color = group.color;
            } else {
                if !need_tie_in {
                    if let Some(lock) = previous.and_then(|p| p.get_lock_stitches(false, disable_ties)) {
                        plan.color_blocks.last_mut().unwrap().stitches.extend(lock);
                    }
                    need_tie_in = true;
                }
                plan.color_blocks.last_mut().unwrap().add_color_change();
                plan.color_blocks.push(ColorBlock::new(group.color));
            }
        } else if let (false, Some(prev)) = (need_tie_in, previous) {
            let block = plan.color_blocks.last_mut().unwrap();
            if let Some(last) = block.stitches.last() {
                let distance = group.stitches[0].point().distance(last.point());
                let add_lock = if prev.force_lock_stitches {
                    true
                } else if let Some(min_jump) = prev.min_jump_stitch_length.filter(|v| *v != 0.0) {
                    distance > min_jump
                } else {
                    distance > collapse_len
                };
                if add_lock {
                    need_tie_in = true;
                    if let Some(lock) = prev.get_lock_stitches(false, disable_ties) {
                        block.stitches.extend(lock);
                    }
                    if trim_jumps_mm.is_some_and(|t| distance > t * PIXELS_PER_MM) {
                        block.add_trim();
                    }
                }
            }
        }

        let block = plan.color_blocks.last_mut().unwrap();
        if need_tie_in {
            match group.get_lock_stitches(true, disable_ties) {
                Some(lock) => {
                    block.stitches.push(Stitch { jump: true, ..lock[0] });
                    block.stitches.extend(lock);
                }
                None => block.stitches.push(Stitch { jump: true, ..group.stitches[0] }),
            }
            need_tie_in = false;
        }
        block.stitches.extend_from_slice(&group.stitches);

        if group.trim_after || group.stop_after {
            if let Some(lock) = group.get_lock_stitches(false, disable_ties) {
                block.stitches.extend(lock);
            }
            need_tie_in = true;
        }
        if group.trim_after {
            block.add_trim();
        }
        if group.stop_after {
            block.add_stop();
        }
        previous = Some(group);
    }

    if !need_tie_in {
        // Python uses the loop variable here, i.e. the *last group in the
        // list*, even if it was empty (in which case it yields no stitches).
        if let Some(lock) = stitch_groups.last().and_then(|g| g.get_lock_stitches(false, disable_ties)) {
            plan.color_blocks.last_mut().unwrap().stitches.extend(lock);
        }
    }
    if plan.color_blocks.last().map(ColorBlock::is_empty).unwrap_or(false) {
        plan.color_blocks.pop();
    }
    plan.filter_duplicate_stitches(min_stitch_len_mm);
    plan
}

#[cfg(test)]
mod trim_long_jumps_tests {
    use super::*;
    use crate::design::Color;

    fn line(x0: f64) -> StitchGroup {
        let mm = PIXELS_PER_MM;
        StitchGroup::with_stitches(Color::new(0, 0, 0), (0..5).map(|i| Stitch::at(Point::new(x0 + i as f64 * mm, 0.0))).collect())
    }

    #[test]
    fn long_jumps_get_a_trim_only_when_asked() {
        let mm = PIXELS_PER_MM;
        // two runs of one colour, 10 mm apart
        let groups = [line(0.0), line(4.0 * mm + 10.0 * mm)];
        let trims = |setting: Option<f64>| stitch_groups_to_stitch_plan(&groups, 3.0, 0.1, false, setting).num_trims();
        assert_eq!(trims(None), 0, "Ink/Stitch's behaviour by default");
        assert_eq!(trims(Some(5.0)), 1);
        assert_eq!(trims(Some(20.0)), 0);
    }
}
