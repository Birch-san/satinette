//! The catalogue of embroidery parameters: names, labels, types, units,
//! defaults, choices and visibility conditions.
//!
//! Generated from Ink/Stitch's `@param` declarations by
//! `tools/extract_params.py` (see `params_schema.json`); front ends use it to
//! build their parameter editors so they never hard-code parameter lists.

use serde::Deserialize;
use serde_json::Value;
use std::sync::OnceLock;

#[derive(Clone, Debug, Deserialize)]
pub struct ParamOption {
    pub id: Value,
    pub name: String,
    #[serde(default)]
    pub hidden: bool,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
enum RawOption {
    Full(ParamOption),
    Label(String),
    #[allow(dead_code)]
    Other(Value),
}

#[derive(Clone, Debug, Deserialize)]
struct RawParam {
    name: String,
    label: String,
    #[serde(default)]
    tooltip: Option<String>,
    #[serde(default)]
    unit: Option<String>,
    #[serde(default, rename = "type")]
    kind: Option<String>,
    #[serde(default)]
    group: Option<String>,
    #[serde(default)]
    default: Option<Value>,
    #[serde(default)]
    options: Option<Value>,
    #[serde(default)]
    select_items: Option<Vec<(String, Value)>>,
    #[serde(default)]
    enables: Option<Vec<String>>,
    #[serde(default)]
    inverse: bool,
    #[serde(default)]
    sort_index: Option<Value>,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ParamKind {
    /// On/off. `toggle` params head a group and enable the rest of it.
    Boolean,
    Toggle,
    Float,
    Int,
    /// Free text (also used for space-separated number lists).
    String,
    /// One of `options`; the stored value is the option's index.
    Dropdown,
    /// One of `options`; the stored value is the option's id.
    Combo,
    /// A random seed with a "re-roll" affordance.
    RandomSeed,
    /// A colour, stored as `#rrggbb` (ours; Ink/Stitch has none).
    Color,
    /// Only shown when filtering, never edited directly.
    Other,
}

#[derive(Clone, Debug)]
pub struct ParamDef {
    pub name: String,
    pub label: String,
    pub tooltip: Option<String>,
    pub unit: Option<String>,
    pub kind: ParamKind,
    pub group: Option<String>,
    /// Default as a display string (empty when the engine derives it).
    pub default: Option<String>,
    pub options: Vec<ParamOption>,
    /// Shown only when one of these `(param, value)` pairs holds.
    pub select_items: Vec<(String, String)>,
    /// Params this one switches on (or off when `inverse`).
    pub enables: Vec<String>,
    pub inverse: bool,
    pub sort_index: f64,
}

#[derive(Clone, Debug)]
pub struct Schema {
    /// Parameters shared by every element kind (lock stitches, trim, …).
    pub common: Vec<ParamDef>,
    pub fill: Vec<ParamDef>,
    pub stroke: Vec<ParamDef>,
    pub satin: Vec<ParamDef>,
}

fn value_to_string(v: &Value) -> Option<String> {
    match v {
        Value::Null => None,
        Value::Bool(b) => Some(if *b { "True".into() } else { "False".into() }),
        Value::Number(n) => Some(n.to_string()),
        Value::String(s) => Some(s.clone()),
        other => Some(other.to_string()),
    }
}

fn convert(raw: RawParam) -> ParamDef {
    let kind = match raw.kind.as_deref() {
        Some("boolean") => ParamKind::Boolean,
        Some("toggle") => ParamKind::Toggle,
        Some("float") => ParamKind::Float,
        Some("int") => ParamKind::Int,
        Some("string") | Some("str") => ParamKind::String,
        Some("dropdown") => ParamKind::Dropdown,
        Some("combo") => ParamKind::Combo,
        Some("random_seed") => ParamKind::RandomSeed,
        None => ParamKind::String,
        _ => ParamKind::Other,
    };
    let options = match raw.options {
        Some(Value::Array(items)) => items
            .into_iter()
            .enumerate()
            .filter_map(|(i, v)| match serde_json::from_value::<RawOption>(v).ok()? {
                RawOption::Full(o) => Some(o),
                RawOption::Label(name) => Some(ParamOption { id: Value::from(i), name, hidden: false }),
                RawOption::Other(_) => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    ParamDef {
        name: raw.name,
        label: raw.label,
        tooltip: raw.tooltip,
        unit: raw.unit,
        kind,
        group: raw.group,
        default: raw.default.as_ref().and_then(value_to_string),
        options,
        select_items: raw
            .select_items
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(k, v)| Some((k, value_to_string(&v)?)))
            .collect(),
        enables: raw.enables.unwrap_or_default(),
        inverse: raw.inverse,
        sort_index: raw.sort_index.and_then(|v| v.as_f64()).unwrap_or(0.0),
    }
}

pub fn schema() -> &'static Schema {
    static SCHEMA: OnceLock<Schema> = OnceLock::new();
    SCHEMA.get_or_init(|| {
        #[derive(Deserialize)]
        struct Raw {
            common: Vec<RawParam>,
            fill: Vec<RawParam>,
            stroke: Vec<RawParam>,
            satin: Vec<RawParam>,
        }
        let raw: Raw = serde_json::from_str(include_str!("params_schema.json")).expect("embedded parameter schema is valid");
        let conv = |v: Vec<RawParam>| v.into_iter().map(convert).collect();
        let mut fill: Vec<ParamDef> = conv(raw.fill);
        add_pooled_edge_fill(&mut fill);
        add_satin_edge(&mut fill);
        add_relief_fill(&mut fill);
        let mut satin: Vec<ParamDef> = conv(raw.satin);
        satin.push(ParamDef {
            name: crate::elements::satin::SATIN_TWO_TONE.into(),
            label: "Two threads from the fill".into(),
            tooltip: Some(
                "Share the two threads of the pooled-edge fill this satin borders (one that takes its density from an image): each V of the satin takes the thread that matches the painting just inside it, light ones first, then dark".into(),
            ),
            unit: None,
            kind: ParamKind::Boolean,
            group: None,
            default: Some("False".into()),
            options: Vec::new(),
            select_items: Vec::new(),
            enables: Vec::new(),
            inverse: false,
            sort_index: 0.5,
        });
        satin.push(ParamDef {
            name: crate::elements::satin::SATIN_TWO_TONE_LEAST.into(),
            label: "Least of each thread".into(),
            tooltip: Some("With two threads from the fill: the smallest share of the satin each thread keeps, even where the painting is all one. 0 follows the painting".into()),
            unit: Some("%".into()),
            kind: ParamKind::Float,
            group: None,
            default: Some("0".into()),
            options: Vec::new(),
            select_items: Vec::new(),
            enables: Vec::new(),
            inverse: false,
            sort_index: 0.51,
        });
        satin.push(ParamDef {
            name: crate::elements::satin::SATIN_TWO_TONE_CUT.into(),
            label: "Cut the top thread across gaps over".into(),
            tooltip: Some("With two threads from the fill: the dark thread, sewn last, cuts and starts again across a stretch of the light one longer than this, instead of running along the outer edge over it. 0 never cuts".into()),
            unit: Some("mm".into()),
            kind: ParamKind::Float,
            group: None,
            default: Some("2".into()),
            options: Vec::new(),
            select_items: Vec::new(),
            enables: Vec::new(),
            inverse: false,
            sort_index: 0.52,
        });
        for (name, label, tip, unit, default, sort_index) in [
            (
                crate::elements::satin::SATIN_TWO_TONE_SNAP,
                "Use one thread where the other is under",
                "With two threads from the fill: where the fill beside the satin shows less of a thread than this, the satin uses only the other one there",
                "%",
                "15",
                0.53,
            ),
            (
                crate::elements::satin::SATIN_TWO_TONE_STRETCH,
                "Shortest stretch of one thread",
                "With two threads from the fill: neither thread takes over for less than this along the edge, so the threads change in stretches rather than V by V. 0 mixes them V by V",
                "mm",
                "0",
                0.54,
            ),
        ] {
            satin.push(ParamDef {
                name: name.into(),
                label: label.into(),
                tooltip: Some(tip.into()),
                unit: Some(unit.into()),
                kind: ParamKind::Float,
                group: None,
                default: Some(default.into()),
                options: Vec::new(),
                select_items: Vec::new(),
                enables: Vec::new(),
                inverse: false,
                sort_index,
            });
        }
        add_join_fill(&mut satin);
        add_dashes(&mut satin);
        satin.push(ParamDef {
            name: crate::elements::satin::SATIN_RING_START_HERE.into(),
            label: "Rings start right there".into(),
            tooltip: Some(
                "For a closed satin (a ring) that starts at the nearest point or at a start position command: begin the satin's stitches right there. \
                 Otherwise, as in Ink/Stitch, the ring begins at its first node, reached by a running stitch along its centre that the satin then sews over, \
                 padding that stretch of the ring"
                    .into(),
            ),
            unit: None,
            kind: ParamKind::Boolean,
            group: None,
            default: Some("False".into()),
            options: Vec::new(),
            select_items: Vec::new(),
            enables: Vec::new(),
            inverse: false,
            sort_index: 23.5,
        });
        Schema { common: conv(raw.common), fill, stroke: conv(raw.stroke), satin }
    })
}

/// Relief fill (ours): see `stitches::relief_fill`.
fn add_relief_fill(fill: &mut Vec<ParamDef>) {
    use crate::elements::fill::{RELIEF_FILL, RELIEF_IMAGE, RELIEF_SMOOTHING};
    let method = || (String::from("fill_method"), String::from(RELIEF_FILL));
    for p in fill.iter_mut() {
        match p.name.as_str() {
            "fill_method" => p.options.push(ParamOption {
                id: Value::from(RELIEF_FILL),
                name: "Relief (from a depth image)".into(),
                hidden: false,
            }),
            "row_spacing_mm" | "max_stitch_length_mm" | "staggers" | "skip_last" | "underpath" | "running_stitch_length_mm"
            | "running_stitch_tolerance_mm" => p.select_items.push(method()),
            _ => {}
        }
    }
    let def = |name: &str, label: &str, tooltip: &str, unit: Option<&str>, kind: ParamKind, default: &str, sort_index: f64| ParamDef {
        name: name.into(),
        label: label.into(),
        tooltip: Some(tooltip.into()),
        unit: unit.map(Into::into),
        kind,
        group: None,
        default: Some(default.into()),
        options: Vec::new(),
        select_items: vec![method()],
        enables: Vec::new(),
        inverse: false,
        sort_index,
    };
    fill.extend([
        def(
            RELIEF_IMAGE,
            "Depth image layer",
            "The depth map's layer name: a greyscale image placed over the artwork (nearer is brighter), such as one made with a depth estimator from a photo. Empty: a layer with \"depth\" in its name",
            None,
            ParamKind::String,
            "",
            10.01,
        ),
        def(
            RELIEF_SMOOTHING,
            "Smoothing",
            "How much the depth is smoothed before the rows follow it, so they flow round the form and not round every bump of texture",
            Some("mm"),
            ParamKind::Float,
            "1.5",
            10.02,
        ),
        def(
            crate::elements::fill::RELIEF_KEEP_EDGES,
            "Keep depth edges",
            "Smooth only across small differences in depth, so the pile's ripples are smoothed away but steps in depth (a limb in front of the body, the rim of a bump) stay sharp. Lets a wider smoothing keep small forms. A light plain smoothing follows (half as wide, at most 2.5 mm), so tops do not flatten into terraces",
            None,
            ParamKind::Boolean,
            "False",
            10.025,
        ),
        def(
            crate::elements::fill::RELIEF_IGNORE_ABOVE,
            "Ignore the depth under objects on top",
            "Leave out the depth wherever an object sewn after this fill lies over it (eyes, a mouth, a cheek), and fill those spots in smoothly from the depth around them, so a dip where the photographed pile was flattened by linework is not sewn into the relief. Objects that follow the outline, such as a border, are not counted",
            None,
            ParamKind::Boolean,
            "False",
            10.03,
        ),
        def(
            crate::elements::fill::RELIEF_IGNORE_MARGIN,
            "Ignore around them",
            "How far beyond those objects the depth is also left out, for a dip a little wider than the linework",
            Some("mm"),
            ParamKind::Float,
            "1",
            10.04,
        ),
    ]);
}

/// Dashed satin (ours): see `prepare::dashes`.
fn add_dashes(satin: &mut Vec<ParamDef>) {
    use crate::prepare::{DASH_GAP, DASH_LENGTH, SATIN_DASHED};
    let def = |name: &str, label: &str, tooltip: &str, unit: Option<&str>, kind: ParamKind, default: &str, sort_index: f64| ParamDef {
        name: name.into(),
        label: label.into(),
        tooltip: Some(tooltip.into()),
        unit: unit.map(Into::into),
        kind,
        group: Some("Dashes".into()),
        default: Some(default.into()),
        options: Vec::new(),
        select_items: Vec::new(),
        enables: Vec::new(),
        inverse: false,
        sort_index,
    };
    satin.extend([
        def(
            SATIN_DASHED,
            "Dashed",
            "For a satin made from one line: sew it as dashes, each a short satin with the line's settings (round caps included), joined by a single stitch along the line across each gap, so there are no knots or trims. The gaps are stretched a little so the line starts and ends on a whole dash",
            None,
            ParamKind::Boolean,
            "False",
            0.7,
        ),
        def(DASH_LENGTH, "Dash length", "Length of each dash, along the line (round caps add half the width at each end)", Some("mm"), ParamKind::Float, "3", 0.71),
        def(DASH_GAP, "Gap", "Length of the gap between dashes, at least (stretched to fit the line)", Some("mm"), ParamKind::Float, "1.5", 0.72),
    ]);
}

/// "Join the fill below" for satin lines (ours): see `prepare::JOIN_FILL`.
fn add_join_fill(satin: &mut Vec<ParamDef>) {
    use crate::prepare::{JOIN_FILL, JOIN_FILL_FEATHER, JOIN_FILL_LONG_AND_SHORT, JOIN_FILL_OVERLAP};
    let def = |name: &str, label: &str, tooltip: &str, unit: Option<&str>, kind: ParamKind, default: &str, sort_index: f64| ParamDef {
        name: name.into(),
        label: label.into(),
        tooltip: Some(tooltip.into()),
        unit: unit.map(Into::into),
        kind,
        group: Some("Join the fill below".into()),
        default: Some(default.into()),
        options: Vec::new(),
        select_items: Vec::new(),
        enables: Vec::new(),
        inverse: false,
        sort_index,
    };
    satin.extend([
        def(
            JOIN_FILL,
            "Join the fill below",
            "For a satin line drawn along part of a fill's edge: like a fill's satin edge, the side facing the fill gets inner ends at varied depths, and along the line the fill stops under the shortest of them instead of running under the satin, so the satin steps down from the fill rather than standing on it. The fill is found by itself (the one below whose edge the line follows); elsewhere it keeps its own edge",
            None,
            ParamKind::Boolean,
            "False",
            0.6,
        ),
        def(
            JOIN_FILL_FEATHER,
            "Feather",
            "How much the inner ends vary, as a share of the width. 0 for a straight inner edge. The outer side always stays smooth",
            Some("%"),
            ParamKind::Float,
            "50",
            0.61,
        ),
        def(
            JOIN_FILL_LONG_AND_SHORT,
            "Long and short",
            "Alternate the inner ends long, short, long… instead of varying them at random. Feather sets how much shorter the short ones are",
            None,
            ParamKind::Boolean,
            "False",
            0.62,
        ),
        def(
            JOIN_FILL_OVERLAP,
            "Fill reaches under by",
            "How far the fill goes under the shortest inner ends, so no gap opens when the fabric pulls (past its own edge, if need be)",
            Some("mm"),
            ParamKind::Float,
            "0.2",
            0.63,
        ),
    ]);
}

/// Our satin edge for fills (any method): a satin inside the outline whose
/// inner ends feather into the fill. See `prepare::SatinEdge`.
fn add_satin_edge(fill: &mut Vec<ParamDef>) {
    let def = |name: &str,
               label: &str,
               tooltip: &str,
               unit: Option<&str>,
               kind: ParamKind,
               default: &str,
               sort_index: f64| ParamDef {
        name: name.into(),
        label: label.into(),
        tooltip: Some(tooltip.into()),
        unit: unit.map(Into::into),
        kind,
        group: Some("Satin edge".into()),
        default: Some(default.into()),
        options: Vec::new(),
        select_items: Vec::new(),
        enables: Vec::new(),
        inverse: false,
        sort_index,
    };
    fill.extend([
        def(
            crate::prepare::SATIN_EDGE,
            "Satin edge",
            "Finish the outside with satin that blends into the fill on the inside: a satin just inside the outline (it never grows the shape), its inner ends at varied depths, and the fill stopping under the shortest of them so the two do not pile up. Takes the stroke's colour and width, and the stroke is not sewn on its own",
            None,
            ParamKind::Boolean,
            "False",
            20.0,
        ),
        def(
            crate::prepare::SATIN_EDGE_ON_STROKE,
            "Edge centred on the outline",
            "Put the satin where a stroke of its width would be: half outside the outline, half inside. (If the shape has a stroke aligned outside or inside, the satin lies there instead.) Off: just inside the outline, so the shape never grows",
            None,
            ParamKind::Boolean,
            "False",
            20.05,
        ),
        def("fill_satin_edge_width_mm", "Edge width", "Empty: the stroke's width (1.5 mm without a stroke)", Some("mm"), ParamKind::Float, "", 20.1),
        def(
            "fill_satin_edge_feather_percent",
            "Feather",
            "How much the inner ends vary, as a share of the width. 0 for a straight inner edge. The outside always stays smooth",
            Some("%"),
            ParamKind::Float,
            "50",
            20.2,
        ),
        def(
            "fill_satin_edge_overlap_mm",
            "Fill reaches under by",
            "How far the fill goes under the shortest inner ends, so no gap opens when the fabric pulls",
            Some("mm"),
            ParamKind::Float,
            "0.2",
            20.3,
        ),
        def(
            "fill_satin_edge_long_and_short",
            "Long and short",
            "Alternate the inner ends long, short, long… (as in long-and-short stitch) instead of varying them at random. Feather sets how much shorter the short ones are",
            None,
            ParamKind::Boolean,
            "False",
            20.25,
        ),
        def("fill_satin_edge_spacing_mm", "Edge zig-zag spacing", "Distance between the satin's stitches. Empty: the satin default (0.4 mm)", Some("mm"), ParamKind::Float, "", 20.4),
        def(
            "fill_satin_edge_pull_compensation_mm",
            "Edge pull compensation",
            "Sew the edge this much wider on each side, as the fabric pulls satin narrower (towels more than most). One value for both sides, or two: outer then inner. Empty: none",
            Some("mm"),
            ParamKind::Float,
            "",
            20.405,
        ),
        def(
            crate::prepare::SATIN_EDGE_UNDERLAY[0],
            "Edge underlay: centre walk",
            "A running stitch under the edge, along the middle of the part every one of its stitches covers (the outer part: the inner ends vary). Lifts the edge off high pile",
            None,
            ParamKind::Boolean,
            "False",
            20.41,
        ),
        def(
            crate::prepare::SATIN_EDGE_UNDERLAY[1],
            "Edge underlay: contour",
            "Running stitch just inside both sides of the part of the edge every one of its stitches covers. Steadies the edge and lifts it off high pile",
            None,
            ParamKind::Boolean,
            "False",
            20.42,
        ),
        def(
            crate::prepare::SATIN_EDGE_UNDERLAY[2],
            "Edge underlay: zig-zag",
            "A loose zig-zag under the part of the edge every one of its stitches covers, sewn after any contour underlay: the most lift, for towels and other deep pile",
            None,
            ParamKind::Boolean,
            "False",
            20.43,
        ),
        def(
            "fill_satin_edge_two_tone",
            "Two threads from the fill",
            "For a pooled-edge fill that takes its density from an image: sew the edge in the fill's two threads, as the fill shows just inside it",
            None,
            ParamKind::Boolean,
            "True",
            20.5,
        ),
        def(
            "fill_satin_edge_two_tone_least_percent",
            "Least of each thread",
            "With two threads: the smallest share of the edge each thread keeps, even where the painting is all one. 0 follows the painting",
            Some("%"),
            ParamKind::Float,
            "0",
            20.6,
        ),
        def(
            "fill_satin_edge_two_tone_cut_mm",
            "Cut the top thread across gaps over",
            "With two threads: the dark thread, sewn last, cuts and starts again across a stretch of the light one longer than this, instead of running along the outer edge over it. 0 never cuts",
            Some("mm"),
            ParamKind::Float,
            "2",
            20.7,
        ),
        def(
            "fill_satin_edge_two_tone_snap_percent",
            "Use one thread where the other is under",
            "With two threads: where the fill beside the edge shows less of a thread than this, the edge uses only the other one there",
            Some("%"),
            ParamKind::Float,
            "15",
            20.8,
        ),
        def(
            "fill_satin_edge_two_tone_stretch_mm",
            "Shortest stretch of one thread",
            "With two threads: neither thread takes over for less than this along the edge, so the threads change in stretches rather than V by V. 0 mixes them V by V",
            Some("mm"),
            ParamKind::Float,
            "0",
            20.9,
        ),
    ]);
}

/// Our pooled-edge fill (not Ink/Stitch's, so not in the generated
/// `params_schema.json`): a fill method choice, its own settings, and the
/// shared settings it uses.
fn add_pooled_edge_fill(fill: &mut Vec<ParamDef>) {
    use crate::elements::fill::{POOLED_EDGE_COLOR, POOLED_EDGE_FILL};
    let method = || (String::from("fill_method"), String::from(POOLED_EDGE_FILL));
    for p in fill.iter_mut() {
        match p.name.as_str() {
            "fill_method" => p.options.push(ParamOption {
                id: Value::from(POOLED_EDGE_FILL),
                name: "Pooled edge (watercolour)".into(),
                hidden: false,
            }),
            "row_spacing_mm" | "max_stitch_length_mm" | "running_stitch_tolerance_mm" | "join_style" | "random_seed" => {
                p.select_items.push(method())
            }
            _ => {}
        }
    }
    let def = |name: &str, label: &str, tooltip: &str, unit: Option<&str>, kind: ParamKind, default: &str, sort_index: f64| ParamDef {
        name: name.into(),
        label: label.into(),
        tooltip: Some(tooltip.into()),
        unit: unit.map(Into::into),
        kind,
        group: None,
        default: Some(default.into()),
        options: Vec::new(),
        select_items: vec![method()],
        enables: Vec::new(),
        inverse: false,
        sort_index,
    };
    fill.extend([
        def(
            POOLED_EDGE_COLOR,
            "Rim colour",
            "Thread colour that pools at the edge, as #rrggbb. The object's own fill colour is used for the centre. Unset: a darker shade of the fill colour",
            None,
            ParamKind::Color,
            "",
            10.0,
        ),
        def("pooled_rim_width_mm", "Rim width", "Average distance from the edge at which the rim colour gives way to the centre colour", Some("mm"), ParamKind::Float, "2.5", 10.1),
        def("pooled_blotchiness_mm", "Blotchiness", "How far the change of colour wanders in and out, in large blotches. 0 for an even band", Some("mm"), ParamKind::Float, "1.5", 10.2),
        def("pooled_blotch_size_mm", "Blotch size", "Typical size of a blotch", Some("mm"), ParamKind::Float, "10", 10.3),
        def("pooled_softness_mm", "Softness", "Width of the band over which the rim colour thins out, rings of both colours mixing. 0 for a crisp change", Some("mm"), ParamKind::Float, "3", 10.4),
        def("pooled_wash_percent", "Wash in the middle", "How much of the rim colour is mixed in away from the edge, so the middle is not flat", Some("%"), ParamKind::Float, "15", 10.45),
        def("pooled_mottling_percent", "Mottling", "How much that wash varies, in blotches of the blotch size", Some("%"), ParamKind::Float, "20", 10.46),
        def("pooled_settling_percent", "Settling", "More rim colour towards the bottom of the shape and less at the top, as pigment settles. Negative settles upwards", Some("%"), ParamKind::Float, "15", 10.47),
        def(
            "pooled_from_image",
            "Density from an image",
            "Take how much rim colour to use at each point from an image of the painting placed under the shape (such as a hidden image layer), instead of the edge and wash settings",
            None,
            ParamKind::Boolean,
            "False",
            10.01,
        ),
        def("pooled_image", "Image layer", "The image's layer name. Empty: the image that overlaps the shape most", None, ParamKind::String, "", 10.02),
        def("pooled_image_detail_mm", "Image detail", "The finest detail taken from the image. Smaller follows the painting more closely", Some("mm"), ParamKind::Float, "1", 10.03),
        def("pooled_image_contrast_percent", "Image contrast", "100: as in the image. More exaggerates the light and dark", Some("%"), ParamKind::Float, "100", 10.04),
        def("pooled_image_lightness_percent", "Image lightness", "Less rim colour overall (positive) or more (negative)", Some("%"), ParamKind::Float, "0", 10.05),
        def(
            "pooled_image_overlap",
            "Allow for overlap",
            "Thread is wider than the row spacing, so the fill colour, sewn on top, hides the edges of the rim colour. On: use more rim colour so that what shows matches the image",
            None,
            ParamKind::Boolean,
            "True",
            10.06,
        ),
        def(
            crate::elements::fill::POOLED_IMAGE_IGNORE_ABOVE,
            "Ignore the image under objects on top",
            "Leave out the painting wherever an object sewn after this fill lies over it (veins, a body), and fill those spots from the painting around them, so lines you stitch separately do not also darken the fill. Objects that follow the outline, such as a border, still let the image be read",
            None,
            ParamKind::Boolean,
            "False",
            10.061,
        ),
        def(
            crate::elements::fill::POOLED_IMAGE_IGNORE_MARGIN,
            "Ignore around them",
            "How far beyond those objects the painting is also left out, for painted lines a little wider than, or beside, the stitched ones",
            Some("mm"),
            ParamKind::Float,
            "0.5",
            10.062,
        ),
        def(
            crate::elements::fill::POOLED_CENTRE_UNSEWN,
            "Leave the centre unsewn",
            "Sew only the rim colour and let the fabric show where the fill colour would be, like paper through a thin wash. With density from an image, the painting's paper stands for the fabric. There is no underlay, and the thread is cut wherever it would jump across bare fabric. Best on flat fabric: on a towel the pile rises between the rows",
            None,
            ParamKind::Boolean,
            "False",
            10.007,
        ),
        def(
            "pooled_faintest_percent",
            "Faintest",
            "With the centre unsewn: the least thread sewn, as a share of a full fill. Lighter than this is held at it, and lighter than half of it is left bare, because rows spread further apart read as separate lines rather than a paler tone",
            Some("%"),
            ParamKind::Float,
            "30",
            10.008,
        ),
        def(
            "pooled_rim_around_holes",
            "Rim around cut-out holes",
            "Off: holes that knock-out cuts (where other objects cover this one) are treated as if the fill went on underneath, so they get no rim. On: they pool like the outer edge. Holes drawn in the artwork always get a rim",
            None,
            ParamKind::Boolean,
            "False",
            10.5,
        ),
    ]);
}

impl Schema {
    pub fn for_kind(&self, kind: crate::elements::ElementKind) -> &[ParamDef] {
        match kind {
            crate::elements::ElementKind::Fill => &self.fill,
            crate::elements::ElementKind::Stroke => &self.stroke,
            crate::elements::ElementKind::Satin | crate::elements::ElementKind::ShapeSatin => &self.satin,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_loads() {
        let s = schema();
        assert!(s.fill.iter().any(|p| p.name == "fill_method" && !p.options.is_empty()));
        assert!(s.satin.iter().any(|p| p.name == "satin_method"));
        assert!(s.stroke.iter().any(|p| p.name == "stroke_method"));
        assert!(s.common.iter().any(|p| p.name == "lock_start" && p.options.len() == 10));
    }

    #[test]
    fn pooled_edge_fill_is_offered_with_its_settings() {
        let s = schema();
        let method = ("fill_method".to_string(), "pooled_edge_fill".to_string());
        let fill_method = s.fill.iter().find(|p| p.name == "fill_method").unwrap();
        assert!(fill_method.options.iter().any(|o| o.id.as_str() == Some("pooled_edge_fill")));
        let colour = s.fill.iter().find(|p| p.name == "pooled_edge_color").unwrap();
        assert_eq!(colour.kind, ParamKind::Color);
        for name in ["pooled_edge_color", "pooled_from_image", "pooled_image", "pooled_image_detail_mm", "pooled_rim_around_holes", "pooled_wash_percent", "pooled_mottling_percent", "pooled_settling_percent", "pooled_rim_width_mm", "pooled_blotchiness_mm", "pooled_blotch_size_mm", "pooled_softness_mm", "row_spacing_mm", "join_style"] {
            let p = s.fill.iter().find(|p| p.name == name).unwrap();
            assert!(p.select_items.contains(&method), "{name} not shown for pooled edge fill");
        }
    }
}
