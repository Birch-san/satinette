//! **Auto-route** (`auto_route` = a group name, ours as a live setting): the
//! satin columns, filled-shape satins and running stitches that share a group
//! name are routed together the way Ink/Stitch's "Auto-Route Satin Columns"
//! does it (`stitches::auto_satin`): cut where a jump would be long, joined by
//! running stitch that the satins then cover, in an order that keeps jumps
//! short. Ink/Stitch's tool rewrites the document once; here the drawing stays
//! as it is and the routing is redone whenever the stitch plan is made.
//!
//! The group's options are on its objects: `auto_route_preserve_order` (sew
//! them in the layer order) and `auto_route_trim` (trim where a jump would
//! show), each on when any member says so; `autoroute_start` and
//! `autoroute_end` position commands on a member set where the route starts
//! and ends. As in Ink/Stitch, a line (running stitch) in a group is a path
//! the route may travel along, sewn only where it does. The routed stitching goes where the group's first member is in
//! the stitching order, and automatic order keeps it together. Of an object
//! that is also something else (a fill with a routed stroke), the rest stays
//! where it is.

use super::{has_satin_edge, ignored, is_applique, name};
use crate::design::{Design, SourceObject};
use crate::elements::satin::shape;
use crate::elements::{kinds_for_object, Element, ElementKind};
use crate::geom::flatten;
use crate::params::ParamAccess;
use crate::stitches::auto_satin::{self, Options};
use crate::utils::geometry::line_length;
use std::collections::BTreeMap;

pub const AUTO_ROUTE: &str = "auto_route";
pub const AUTO_ROUTE_ORDER: &str = "auto_route_preserve_order";
pub const AUTO_ROUTE_TRIM: &str = "auto_route_trim";
/// The tags auto-route reads (besides the position commands).
pub const AUTO_ROUTE_KEYS: [&str; 3] = [AUTO_ROUTE, AUTO_ROUTE_ORDER, AUTO_ROUTE_TRIM];
/// Marks the objects of one route, so automatic order moves them as one.
pub(super) const UNIT: &str = "_route_unit";

/// The auto-route group an object belongs to, if any.
pub fn route_group(obj: &SourceObject) -> Option<&str> {
    obj.params.get(AUTO_ROUTE).map(|v| v.trim()).filter(|v| !v.is_empty())
}

/// Whether an object can take part in auto-route.
pub fn can_route(obj: &SourceObject, metadata: &crate::design::Metadata) -> bool {
    !ignored(obj) && !is_applique(obj) && !has_satin_edge(obj) && auto_satin::routable(obj, metadata).is_some()
}

/// What is left of an object when its routed part (`kind`) is taken out.
fn remainder(obj: &SourceObject, kind: ElementKind, threshold: f64) -> Option<SourceObject> {
    let mut rest = obj.clone();
    if kind == ElementKind::ShapeSatin {
        rest.fill = None;
        for key in [shape::SHAPE_PARAM, shape::ENDS_PARAM, shape::RUNGS_PARAM] {
            rest.params.remove(key);
        }
    } else {
        rest.stroke = None;
    }
    rest.params.remove(AUTO_ROUTE);
    (!kinds_for_object(&rest, threshold).is_empty()).then_some(rest)
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

type Step = (Design, Vec<usize>, BTreeMap<usize, Vec<String>>);

pub(super) fn auto_route(design: &Design) -> Option<Step> {
    let metadata = &design.metadata;
    let threshold = metadata.satin_threshold_px();
    let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
    for (i, obj) in design.objects.iter().enumerate() {
        let Some(group) = route_group(obj) else { continue };
        if !can_route(obj, metadata) {
            continue;
        }
        match groups.iter_mut().find(|(g, _)| g == group) {
            Some((_, members)) => members.push(i),
            None => groups.push((group.to_string(), vec![i])),
        }
    }
    if groups.is_empty() {
        return None;
    }
    let mut notes: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    // per object: what replaces it (None: itself)
    let mut replaced: Vec<Option<Vec<(SourceObject, usize)>>> = vec![None; design.objects.len()];
    for (group, members) in groups {
        // like Ink/Stitch, leave out what has no length
        let picked: Vec<(usize, ElementKind)> = members
            .iter()
            .filter_map(|&i| {
                let obj = &design.objects[i];
                let kind = auto_satin::routable(obj, metadata)?;
                let length: f64 = flatten(&obj.path).iter().map(|p| line_length(p)).sum();
                (length > 0.0).then_some((i, kind))
            })
            .collect();
        let say = |notes: &mut BTreeMap<usize, Vec<String>>, text: &str| {
            for &i in &members {
                notes.entry(i).or_default().push(text.to_string());
            }
        };
        if !picked.iter().any(|(_, k)| matches!(k, ElementKind::Satin | ElementKind::ShapeSatin)) {
            say(&mut notes, &format!("Auto-route \u{201c}{group}\u{201d}: needs at least one satin column, so it is sewn as drawn."));
            continue;
        }
        let mut warnings = Vec::new();
        let mut point = |cmd: &str, what: &str| {
            let mut found = picked.iter().flat_map(|&(i, _)| design.objects[i].commands.iter().filter(|c| c.name == cmd).map(move |c| (i, c.target_point)));
            let first = found.next();
            if first.is_some() && found.next().is_some() {
                warnings.push(format!("more than one {what} is set; the one on {} is used", name(&design.objects[first.unwrap().0], first.unwrap().0)));
            }
            first.map(|(_, p)| p)
        };
        let opts = Options {
            preserve_order: picked.iter().any(|&(i, _)| design.objects[i].get_boolean_param(AUTO_ROUTE_ORDER, false)),
            starting_point: point("autoroute_start", "route start"),
            ending_point: point("autoroute_end", "route end"),
            trim: picked.iter().any(|&(i, _)| design.objects[i].get_boolean_param(AUTO_ROUTE_TRIM, false)),
        };
        let elements: Vec<Element> =
            picked.iter().map(|&(i, kind)| Element { index: i as u32, obj: &design.objects[i], kind, metadata }).collect();
        let routed = match auto_satin::auto_satin(&elements, &opts) {
            Ok(r) if !r.is_empty() => r,
            Ok(_) => {
                say(&mut notes, &format!("Auto-route \u{201c}{group}\u{201d}: no route found, so it is sewn as drawn."));
                continue;
            }
            Err(e) => {
                say(&mut notes, &format!("Auto-route \u{201c}{group}\u{201d} failed ({e}), so it is sewn as drawn."));
                continue;
            }
        };
        drop(elements);
        let (first, _) = picked[0];
        let unit = format!("{group}\u{1f}{first}");
        let mut satins: BTreeMap<usize, usize> = BTreeMap::new();
        let mut runs: BTreeMap<usize, usize> = BTreeMap::new();
        let mut trims = 0;
        let mut out: Vec<(SourceObject, usize)> = Vec::with_capacity(routed.len());
        for r in routed {
            let (src, kind) = picked[r.source];
            let original = &design.objects[src];
            let mut obj = r.obj;
            // only the routed part: the rest of the object stays where it is
            if r.satin && kind == ElementKind::ShapeSatin && shape::is_shape_satin(&obj) && obj.fill.is_some() {
                obj.stroke = None;
            } else {
                obj.fill = None;
            }
            for key in AUTO_ROUTE_KEYS {
                obj.params.remove(key);
            }
            obj.commands.retain(|c| !c.name.starts_with("autoroute_"));
            for key in ["_layer_index", "knockout_cover", super::BASTING_PARAM] {
                if let Some(v) = original.params.get(key) {
                    obj.params.insert(key.to_string(), v.clone());
                }
            }
            obj.params.insert(UNIT.into(), unit.clone());
            if r.trim_after {
                obj.params.insert("trim_after".into(), "True".into());
                trims += 1;
            }
            obj.id = original.id.clone();
            *if r.satin { satins.entry(src).or_default() } else { runs.entry(src).or_default() } += 1;
            out.push((obj, src));
        }
        for &(i, kind) in &picked {
            replaced[i] = Some(remainder(&design.objects[i], kind, threshold).map(|o| vec![(o, i)]).unwrap_or_default());
        }
        if let Some(r) = replaced[first].as_mut() {
            r.extend(out);
        }
        let how = match (opts.preserve_order, opts.trim) {
            (true, true) => " in layer order, trimming where a jump would show",
            (true, false) => " in layer order",
            (false, true) => ", trimming where a jump would show",
            (false, false) => "",
        };
        let others = picked.len() - 1;
        for &(i, kind) in &picked {
            let (s, n) = (satins.get(&i).copied().unwrap_or(0), runs.get(&i).copied().unwrap_or(0));
            let with = if others == 0 { String::new() } else { format!(" with {}", plural(others, "other object", "other objects")) };
            let where_ = if i == first { String::new() } else { format!(", sewn where {} is", name(&design.objects[first], first)) };
            let this = if kind == ElementKind::Stroke {
                // like Ink/Stitch: a line is a way for the route to travel, not stitching of its own
                if n == 0 {
                    "This line is a path the route may travel along; it is not needed, so it is not sewn.".to_string()
                } else {
                    format!("This line is a path the route travels along: {} along it.", plural(n, "running stitch", "running stitches"))
                }
            } else {
                format!(
                    "This one becomes {}{}.",
                    plural(s, "satin piece", "satin pieces"),
                    if n == 0 { String::new() } else { format!(" and {} under the satins", plural(n, "running stitch", "running stitches")) }
                )
            };
            let mut text = format!("Auto-route \u{201c}{group}\u{201d}: routed{with}{how}{where_}. {this}");
            if i == first && trims > 0 {
                text.push_str(&format!(" The route has {}.", plural(trims, "trim", "trims")));
            }
            for w in &warnings {
                text.push_str(&format!(" Note: {w}."));
            }
            notes.entry(i).or_default().push(text);
        }
        for &i in &members {
            if !picked.iter().any(|&(p, _)| p == i) {
                notes.entry(i).or_default().push(format!("Auto-route \u{201c}{group}\u{201d}: left out, as it has no length."));
            }
        }
    }
    if replaced.iter().all(Option::is_none) {
        return Some((design.clone(), (0..design.objects.len()).collect(), notes));
    }
    let mut objects = Vec::with_capacity(design.objects.len());
    let mut origin = Vec::with_capacity(design.objects.len());
    for (i, (obj, r)) in design.objects.iter().zip(replaced).enumerate() {
        match r {
            None => {
                objects.push(obj.clone());
                origin.push(i);
            }
            Some(list) => {
                for (o, src) in list {
                    objects.push(o);
                    origin.push(src);
                }
            }
        }
    }
    Some((Design { objects, ..design.clone() }, origin, notes))
}
