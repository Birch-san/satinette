//! Embroidery elements: the interpretation of a drawable object as a fill,
//! a stroke or a satin column (port of `lib/elements/`).

pub mod explain;
pub mod fill;
pub mod satin;
pub mod stroke;

use crate::design::{Color, Command, Design, Metadata, SourceObject};
use crate::error::{Error, Result};
use crate::geom::{flatten, Point, Polyline};
use crate::kernel::{self, Geometry};
use crate::lock::LockStitch;
use crate::params::ParamAccess;
use crate::plan::{stitch_groups_to_stitch_plan, StitchGroup, StitchPlan};

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum ElementKind {
    Fill,
    Stroke,
    Satin,
    /// A filled shape sewn as a satin column (our extension, see `satin::shape`).
    ShapeSatin,
}

/// One embroidery interpretation of a source object. An object with both a
/// fill and a stroke yields two elements.
#[derive(Copy, Clone, Debug)]
pub struct Element<'a> {
    /// Index of `obj` in `Design::objects`.
    pub index: u32,
    pub obj: &'a SourceObject,
    pub kind: ElementKind,
    pub metadata: &'a Metadata,
}

impl ParamAccess for Element<'_> {
    fn raw_param(&self, name: &str) -> Option<&str> {
        self.obj.raw_param(name)
    }
}

impl<'a> Element<'a> {
    pub fn id(&self) -> &str {
        &self.obj.id
    }

    pub fn name(&self) -> String {
        match &self.obj.label {
            Some(l) if !l.is_empty() => format!("{} ({})", l, self.obj.id),
            _ => self.obj.id.clone(),
        }
    }

    /// An error attributed to this element (Ink/Stitch `fatal`).
    pub fn fatal(&self, message: impl Into<String>) -> Error {
        Error::Element { id: self.obj.id.clone(), label: self.name(), message: message.into() }
    }

    /// Flattened subpaths (`EmbroideryElement.paths`).
    pub fn paths(&self) -> Vec<Polyline> {
        flatten(&self.obj.path)
    }

    pub fn fill_color(&self) -> Color {
        self.obj.fill.as_ref().map(|p| p.color()).unwrap_or(Color::BLACK)
    }

    pub fn stroke_color(&self) -> Color {
        self.obj.stroke.as_ref().map(|p| p.color()).unwrap_or(Color::BLACK)
    }

    /// Thread colour of this element.
    pub fn color(&self) -> Color {
        match self.kind {
            ElementKind::Fill | ElementKind::ShapeSatin => self.fill_color(),
            ElementKind::Stroke | ElementKind::Satin => self.stroke_color(),
        }
    }

    pub fn stroke_width(&self) -> f64 {
        self.obj.stroke_width
    }

    pub fn satin_threshold(&self) -> f64 {
        self.metadata.satin_threshold_px()
    }

    pub fn commands(&self, name: &str) -> impl Iterator<Item = &'a Command> + '_ {
        let name = name.to_string();
        self.obj.commands.iter().filter(move |c| c.name == name)
    }

    pub fn get_command(&self, name: &str) -> Option<&'a Command> {
        self.obj.commands.iter().find(|c| c.name == name)
    }

    pub fn has_command(&self, name: &str) -> bool {
        self.get_command(name).is_some()
    }

    // ---- parameters common to every element (element.py) ----

    /// px, or None to use the design-wide setting.
    pub fn min_stitch_length(&self) -> Option<f64> {
        self.get_float_param("min_stitch_length_mm", None)
    }

    pub fn min_jump_stitch_length(&self) -> Option<f64> {
        self.get_float_param("min_jump_stitch_length_mm", None)
    }

    /// 0 both, 1 before, 2 after, 3 neither.
    pub fn ties(&self) -> i64 {
        self.int_param("ties", 0)
    }

    pub fn force_lock_stitches(&self) -> bool {
        self.get_boolean_param("force_lock_stitches", false)
    }

    pub fn trim_after(&self) -> bool {
        self.get_boolean_param("trim_after", false)
    }

    pub fn stop_after(&self) -> bool {
        self.get_boolean_param("stop_after", false)
    }

    pub fn lock_stitches(&self) -> (Option<LockStitch>, Option<LockStitch>) {
        let ties = self.ties();
        let force = self.force_lock_stitches();
        let start = (ties == 0 || ties == 1).then(|| {
            LockStitch::new(
                self.get_str_param("lock_start", "half_stitch"),
                self.get_str_param("lock_custom_start", ""),
                self.float_param("lock_start_scale_percent", 100.0),
                self.float_param("lock_start_scale_mm", 0.7),
            )
        });
        let end = (ties == 0 || ties == 2 || force).then(|| {
            LockStitch::new(
                self.get_str_param("lock_end", "half_stitch"),
                self.get_str_param("lock_custom_end", ""),
                self.float_param("lock_end_scale_percent", 100.0),
                self.float_param("lock_end_scale_mm", 0.7),
            )
        });
        (start, end)
    }

    // ---- dispatch ----

    /// The element's shape as a kernel geometry (used to find where a
    /// neighbouring element should end to be nearest to this one).
    pub fn shape(&self) -> Result<Option<Geometry>> {
        match self.kind {
            ElementKind::Fill => fill::shape(self),
            ElementKind::Stroke => stroke::shape(self),
            ElementKind::Satin | ElementKind::ShapeSatin => satin::shape(self),
        }
    }

    /// Where this element would start stitching if nothing preceded it.
    pub fn first_stitch(&self) -> Result<Option<Point>> {
        match self.kind {
            ElementKind::Fill => fill::first_stitch(self),
            ElementKind::Stroke => stroke::first_stitch(self),
            ElementKind::Satin | ElementKind::ShapeSatin => satin::first_stitch(self),
        }
    }

    /// Whether the previous stitch position influences this element's stitches.
    pub fn uses_previous_stitch(&self) -> bool {
        match self.kind {
            ElementKind::Fill => fill::uses_previous_stitch(self),
            ElementKind::Stroke => stroke::uses_previous_stitch(self),
            ElementKind::Satin | ElementKind::ShapeSatin => satin::uses_previous_stitch(self),
        }
    }

    /// Whether the next element's shape influences this element's stitches.
    pub fn uses_next_element(&self) -> bool {
        match self.kind {
            ElementKind::Fill => fill::uses_next_element(self),
            ElementKind::Stroke => stroke::uses_next_element(self),
            ElementKind::Satin | ElementKind::ShapeSatin => satin::uses_next_element(self),
        }
    }

    /// Port of `EmbroideryElement.next_stitch`: the point on *this* element's
    /// shape nearest to where the next element will start.
    pub fn next_stitch(&self, next: Option<&Element>) -> Result<Option<Point>> {
        let Some(next) = next else {
            return Ok(None);
        };
        if !self.uses_next_element() {
            return Ok(None);
        }
        let Some(own) = self.shape()? else {
            return Ok(None);
        };
        let other = if next.uses_previous_stitch() {
            next.shape()?
        } else {
            match next.first_stitch()? {
                Some(p) => Some(kernel::point(p)?),
                None => None,
            }
        };
        let Some(other) = other else {
            return Ok(None);
        };
        // nearest_points(other, own)[1]: the point on our own shape
        Ok(kernel::nearest_points(&other, &own).ok().map(|(_, p)| p))
    }

    fn to_stitch_groups(&self, last: Option<&StitchGroup>, next: Option<&Element>, beside: Option<&satin::FillThreads>) -> Result<Vec<StitchGroup>> {
        match self.kind {
            ElementKind::Fill => fill::to_stitch_groups(self, last, next),
            ElementKind::Stroke => stroke::to_stitch_groups(self, last, next),
            ElementKind::Satin | ElementKind::ShapeSatin => satin::to_stitch_groups_beside(self, last, next, beside),
        }
    }

    /// Port of `EmbroideryElement.embroider`: generate this element's stitch
    /// groups and apply the per-element trim/stop/length settings.
    pub fn embroider(&self, last: Option<&StitchGroup>, next: Option<&Element>) -> Result<Vec<StitchGroup>> {
        self.embroider_beside(last, next, None)
    }

    /// As [`Element::embroider`]; a two-tone satin is also told which threads
    /// its fill, sewn already, used where.
    pub(crate) fn embroider_beside(&self, last: Option<&StitchGroup>, next: Option<&Element>, beside: Option<&satin::FillThreads>) -> Result<Vec<StitchGroup>> {
        let mut groups = self.to_stitch_groups(last, next, beside)?;
        if let Some(g) = groups.last_mut() {
            g.trim_after |= self.has_command("trim") || self.trim_after();
            g.stop_after |= self.has_command("stop") || self.stop_after();
        }
        let min_jump = self.min_jump_stitch_length();
        let min_stitch = self.min_stitch_length();
        for g in &mut groups {
            g.min_jump_stitch_length = min_jump;
            g.set_minimum_stitch_length(min_stitch);
            for s in &mut g.stitches {
                s.source = self.index;
            }
        }
        Ok(groups)
    }
}

/// Port of `node_to_elements`: which elements an object produces, in order.
pub fn elements_for_object<'a>(index: u32, obj: &'a SourceObject, metadata: &'a Metadata) -> Vec<Element<'a>> {
    if obj.get_boolean_param("ignore_object", false) || obj.commands.iter().any(|c| c.name == "ignore_object") {
        return Vec::new();
    }
    if obj.path.is_empty() {
        return Vec::new();
    }
    kinds_for_object(obj, metadata.satin_threshold_px()).into_iter().map(|kind| Element { index, obj, kind, metadata }).collect()
}

/// The kinds of element an object produces, in stitching order (ignoring
/// `ignore_object`). A stroke marked as a satin column is only a satin when it
/// has several subpaths (rails) or is wider than the satin threshold;
/// otherwise Ink/Stitch sews it as a running stitch.
pub fn kinds_for_object(obj: &SourceObject, satin_threshold_px: f64) -> Vec<ElementKind> {
    if obj.get_boolean_param(crate::prepare::LETTERING_PARAM, false) {
        // the lettering laid out along it is sewn in its place (see `prepare`)
        return Vec::new();
    }
    if crate::prepare::is_applique(obj) {
        // placement, tack-down and cover replace both fill and stroke (see `prepare`)
        return vec![ElementKind::Fill];
    }
    let mut out = Vec::with_capacity(2);
    if obj.fill.is_some() {
        out.push(if satin::shape::is_shape_satin(obj) { ElementKind::ShapeSatin } else { ElementKind::Fill });
    }
    // a fill's satin edge takes over its stroke (see `prepare`)
    if obj.stroke.is_some() && !(crate::prepare::has_satin_edge(obj) && out == [ElementKind::Fill]) {
        let satin = obj.get_boolean_param("satin_column", false) && (obj.path.len() > 1 || obj.stroke_width > satin_threshold_px);
        out.push(if satin { ElementKind::Satin } else { ElementKind::Stroke });
    }
    if obj.get_boolean_param("stroke_first", false) {
        out.reverse();
    }
    out
}

pub fn elements_for_design(design: &Design) -> Vec<Element<'_>> {
    design.objects.iter().enumerate().flat_map(|(i, o)| elements_for_object(i as u32, o, &design.metadata)).collect()
}

/// A problem with one element that did not stop the rest of the design.
#[derive(Debug)]
pub struct ElementIssue {
    pub id: String,
    pub message: String,
}

/// Port of `elements_to_stitch_groups`. Elements that fail are skipped and
/// reported in the returned issue list rather than aborting the whole design.
pub fn generate_stitch_groups(design: &Design) -> (Vec<StitchGroup>, Vec<ElementIssue>) {
    let elements = elements_for_design(design);
    let mut groups: Vec<StitchGroup> = Vec::new();
    // which element each group came from
    let mut made_by: Vec<usize> = Vec::new();
    let mut issues = Vec::new();
    for (i, element) in elements.iter().enumerate() {
        let next = elements.get(i + 1);
        // a two-tone satin follows the threads its fill was actually sewn with
        let beside = match (&element.obj.two_tone, element.kind) {
            (Some(tone), ElementKind::Satin) => {
                let from_fill = groups.iter().zip(&made_by).filter(|(_, &e)| elements[e].kind == ElementKind::Fill && elements[e].obj.id == tone.fill_id).map(|(g, _)| g);
                Some(satin::FillThreads::from_groups(from_fill, tone.light, tone.dark))
            }
            _ => None,
        };
        match element.embroider_beside(groups.last(), next, beside.as_ref()) {
            Ok(new) => {
                made_by.extend(std::iter::repeat_n(i, new.len()));
                groups.extend(new);
            }
            Err(e) => issues.push(ElementIssue { id: element.obj.id.clone(), message: e.to_string() }),
        }
    }
    (groups, issues)
}

pub fn generate_stitch_plan(design: &Design) -> (StitchPlan, Vec<ElementIssue>) {
    let (groups, issues) = generate_stitch_groups(design);
    let plan = stitch_groups_to_stitch_plan(&groups, design.metadata.collapse_len_mm, design.metadata.min_stitch_len_mm, false, design.metadata.trim_jumps_longer_than_mm);
    (plan, issues)
}
