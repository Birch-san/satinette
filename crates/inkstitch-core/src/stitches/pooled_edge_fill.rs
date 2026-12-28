//! Pooled-edge fill (ours, not in Ink/Stitch): a two-colour contour fill that
//! imitates watercolour, where pigment collects at the edge of a wash.
//!
//! The shape is covered by isocontours (the rings of a contour fill, from
//! [`offset_polygon`]), every ring sewn exactly once. Each point of a ring is
//! given to the *rim* colour when it lies closer to the shape's edge than a
//! threshold, and to the *centre* colour otherwise, so the two colours trade
//! places while the total density stays that of one contour fill. The
//! threshold is the rim width plus two layers of smooth noise: a slow one
//! (blotchiness: large, irregular pools) and a quick one (softness: rings of
//! both colours interleave across the change instead of meeting in a line).
//! Runs shorter than `min_arc` are absorbed by their neighbours so that no
//! speck of colour is left by itself.
//!
//! Away from the edge the rim colour keeps a share of its own (a wash),
//! varied in blotches and settling towards the bottom of the shape, so the
//! middle is not flat (measured on a watercolour: darkest a few millimetres
//! in from the edge, blotches about a third as strong as the edge effect,
//! and the lower part darker than the top).
//!
//! The result is one list of paths per colour; a caller sews the rim colour
//! first, then the centre colour, as two colour blocks.
//!
//! With the centre left unsewn (`unsewn`), only the rim colour is sewn and the
//! fabric shows where the centre colour would have been, like paper through a
//! thin wash. Rows of one thread spread far apart read as separate lines
//! rather than a lighter tone, so the share is held at `faintest` or more,
//! and below half of that the fabric is left bare. Nothing covers the rim
//! colour afterwards, so it never travels across bare fabric: only over its
//! own stitches, or short hops between rings; otherwise it jumps (and the
//! caller cuts the thread). Small islands of it are dropped.

use std::collections::HashMap;

use crate::error::Result;
use crate::geom::Point;
use crate::kernel::{self, Geom, Geometry};
use crate::stitches::contour_fill::offset_polygon;
use crate::stitches::running_stitch::running_stitch;
use crate::stitches::image_density::DensityMap;
use crate::utils::prng::{join_args, uniform_floats};

/// Lengths are in document pixels.
#[derive(Clone, Debug)]
pub struct PooledEdgeParams {
    pub row_spacing: f64,
    pub max_stitch_length: f64,
    pub tolerance: f64,
    /// Mean distance from the edge at which the rim colour gives way.
    pub rim_width: f64,
    /// How far the change moves in and out, in large blotches.
    pub blotchiness: f64,
    /// Typical size of a blotch.
    pub blotch_size: f64,
    /// Width of the band in which both colours interleave.
    pub softness: f64,
    /// Share of the rim colour away from the edge (0–1): a thin wash of it
    /// all over, so the middle is not flat.
    pub wash: f64,
    /// How much that share varies in blotches of `blotch_size` (0–1).
    pub mottling: f64,
    /// Extra share at the bottom of the shape and less at the top, as
    /// pigment settles downwards (−1–1; negative settles upwards).
    pub settling: f64,
    /// Shortest run of one colour along a ring.
    pub min_arc: f64,
    /// Join style as [`offset_polygon`] takes it (Ink/Stitch's `join_style` + 1).
    pub join_style: i64,
    pub seed: String,
    /// Leave the centre colour out: the fabric shows instead.
    pub unsewn: bool,
    /// With `unsewn`: the lowest rim share sewn (0–1); half of it and less
    /// is left bare.
    pub faintest: f64,
    /// With `unsewn`: the least thread an island of rim colour (not joined
    /// to the rest) must have to be kept, as a length.
    pub min_island: f64,
}

/// Stitch paths per colour. Paths within a colour are separated by jumps.
#[derive(Clone, Debug, Default)]
pub struct PooledEdge {
    pub rim: Vec<Vec<Point>>,
    pub centre: Vec<Vec<Point>>,
    /// For each stitch of `rim` / `centre`: whether it is travel (reached by
    /// running over stitches already sewn, or straight across under the
    /// centre colour) rather than part of a ring.
    pub rim_travel: Vec<Vec<bool>>,
    pub centre_travel: Vec<Vec<bool>>,
}

/// Fill one polygon. Distances from the edge are measured to `edge` when
/// given (for example the outline before knock-out cut holes in it, so that
/// those holes do not grow rims), otherwise to the polygon's own boundary.
///
/// With a `density` map (taken from an image of the painting), the rim
/// colour's share at each point comes from it instead of from the edge and
/// wash settings.
pub fn pooled_edge_fill(shape: &Geometry, p: &PooledEdgeParams, start: Option<Point>, edge: Option<&Geometry>, density: Option<&DensityMap>) -> Result<PooledEdge> {
    let boundary = match edge {
        Some(e) => e.boundary()?,
        None => shape.boundary()?,
    };
    let tree = offset_polygon(shape, p.row_spacing, p.join_style, true)?;
    let mut contours: Vec<Vec<Point>> = tree.nodes.iter().map(|n| n.val.clone()).collect();
    contours.extend(missed_contours(shape, &contours, p)?);
    let mut noise = Noise::new(&p.seed);
    let (_, top, _, bottom) = kernel::bounds(match edge {
        Some(e) => e,
        None => shape,
    })?;
    let height = (bottom - top).max(1e-6);
    let grain = (p.row_spacing * 8.0).max(p.blotch_size / 6.0).max(1e-6);
    let step = (p.row_spacing * 1.2).min(p.max_stitch_length / 4.0).max(1e-6);

    // (ring points, rim flags, point depths)
    let mut rings: Vec<(Vec<Point>, Vec<bool>, Vec<f64>)> = Vec::new();
    for contour in &contours {
        let ring = densify(&open_ring(contour), step);
        if ring.len() < 3 {
            continue;
        }
        let mut is_rim = Vec::with_capacity(ring.len());
        let mut depths = Vec::with_capacity(ring.len());
        for &q in &ring {
            let depth = boundary.distance(&kernel::point(q)?)?;
            let down = ((q.y - top) / height).clamp(0.0, 1.0);
            is_rim.push(match density {
                // with the centre unsewn, the outline is always sewn: without
                // it the shape dissolves into loose lines
                Some(_) if p.unsewn && depth < p.row_spacing * 1.5 => true,
                Some(map) => dithered(p, &mut noise, q, depth, grain, map.at(q)),
                None => rim_at(p, &mut noise, q, depth, grain, down),
            });
            depths.push(depth);
        }
        absorb_short_runs(&ring, &mut is_rim, p.min_arc);
        rings.push((ring, is_rim, depths));
    }

    // Longest hop between rings. The rim colour, sewn first, may hop about
    // four rings (whatever it crosses is covered later). The centre colour is
    // sewn on top, so it crosses at most one ring of the rim colour (a hop of
    // about half a millimetre): any further and its hops show, any less and
    // where it is the minority (every other ring) it falls apart.
    let connect = p.row_spacing * 4.5;
    let connect_top = p.row_spacing * 2.6;
    // with the centre unsewn, the rim colour's hops between rings show on
    // the bare fabric: keep them to about two rings
    let connect = if p.unsewn { p.row_spacing * 3.2 } else { connect };
    // The rim colour is sewn first, so it can travel anywhere inside the shape
    // (the centre colour covers the travel afterwards) and its islands are
    // fine. Islands of the centre colour, sewn last, would each cost a jump
    // (and look like specks): hand them to the rim colour around them.
    for _ in 0..4 {
        let changed = if p.unsewn {
            absorb_rim_islands(&mut rings, connect, p.row_spacing * 0.6, p.min_island)
        } else {
            absorb_islands(&mut rings, connect_top, p.row_spacing * 0.6)
        };
        if !changed {
            break;
        }
        for (ring, flags, _) in &mut rings {
            absorb_short_runs(ring, flags, p.min_arc);
        }
    }

    let mut rim_arcs = Vec::new();
    let mut centre_arcs = Vec::new();
    for (ring, flags, _) in &rings {
        for arc in split_ring(ring, flags) {
            if arc.rim {
                rim_arcs.push(arc);
            } else {
                centre_arcs.push(arc);
            }
        }
    }
    let start = start.or_else(|| contours.first().and_then(|c| c.first().copied()));
    // rim colour first (with the underlay, so it is still one colour change):
    // it travels straight across the shape where it must, under the centre
    // colour that follows
    let inside = shape.buffer(p.row_spacing * 0.5, 4)?;
    let inside = inside.to_prepared_geom()?;
    // with the centre unsewn, running back over sewn stitches may only step
    // to the next row: further, and a run of such steps across rows spread
    // apart is a line across bare fabric
    let reach = if p.unsewn { p.row_spacing * 1.6 } else { connect };
    // and it keeps to the rows: a step across lies on top of them
    let hop_cost = if p.unsewn { 4.0 } else { 1.0 };
    let rim_paths = chain(rim_arcs, start, connect, reach, hop_cost, (!p.unsewn).then_some(&inside));
    let centre_start = rim_paths.last().and_then(|path| path.last().map(|q| q.0)).or(start);
    let centre_paths = if p.unsewn { Vec::new() } else { chain(centre_arcs, centre_start, connect_top, connect_top, 1.0, None) };

    // each path is stitched in runs of ring and of travel, so travel can be told apart
    let stitch = |paths: Vec<Vec<(Point, bool)>>| -> Result<(Vec<Vec<Point>>, Vec<Vec<bool>>)> {
        let mut out = (Vec::new(), Vec::new());
        for path in paths.into_iter().filter(|path| path.len() >= 2) {
            let (mut pts, mut flags) = (vec![path[0].0], vec![false]);
            let mut k = 1;
            while k < path.len() {
                let travel = path[k].1;
                let mut run = vec![path[k - 1].0];
                while k < path.len() && path[k].1 == travel {
                    run.push(path[k].0);
                    k += 1;
                }
                let sewn = running_stitch(&run, &[p.max_stitch_length], p.tolerance, false, 0.0, "")?;
                for q in sewn.into_iter().skip(1) {
                    pts.push(q);
                    flags.push(travel);
                }
            }
            out.0.push(pts);
            out.1.push(flags);
        }
        Ok(out)
    };
    let (rim, rim_travel) = stitch(rim_paths)?;
    let (centre, centre_travel) = stitch(centre_paths)?;
    Ok(PooledEdge { rim, centre, rim_travel, centre_travel })
}

/// Rings for the parts of `shape` that `contours` leave bare.
///
/// The isocontours can miss a whole region: when holes (knocked out by eyes,
/// brows, cheeks) grow into one another, the merged hole's outline can touch
/// itself and enclose a pocket of the fill; offsetting that outline outwards
/// then swallows the pocket, and no ring is ever made there (on a real
/// cloud at 1.9×, a 7 mm² triangle between the eyes, sewn as underlay only).
/// Every point of the shape should lie within half a row of a ring, so any
/// piece further than ¾ of a row from all of them is filled with rings of
/// its own (and those are checked again, a few times at most).
fn missed_contours(shape: &Geometry, contours: &[Vec<Point>], p: &PooledEdgeParams) -> Result<Vec<Vec<Point>>> {
    let mut found: Vec<Vec<Point>> = Vec::new();
    let mut rings: Vec<Vec<Point>> = contours.to_vec();
    for _ in 0..3 {
        let lines: Vec<Geometry> = rings.iter().filter(|r| r.len() >= 2).map(|r| kernel::line_string(r)).collect::<kernel::GResult<_>>()?;
        if lines.is_empty() {
            break;
        }
        let covered = Geometry::create_geometry_collection(lines)?.buffer(p.row_spacing * 0.75, 4)?;
        let bare = shape.difference(&covered)?;
        let mut new_rings = Vec::new();
        for piece in kernel::polygons(&bare)? {
            // slivers along the outline, or where rings meet at an angle,
            // are covered by the rows beside them
            if piece.area()? < 4.0 * p.row_spacing * p.row_spacing {
                continue;
            }
            match offset_polygon(&piece, p.row_spacing, p.join_style, true) {
                Ok(tree) => new_rings.extend(tree.nodes.into_iter().map(|n| n.val)),
                Err(_) => continue,
            }
        }
        if new_rings.is_empty() {
            break;
        }
        found.extend(new_rings.iter().cloned());
        rings.extend(new_rings);
    }
    Ok(found)
}

/// Whether the point `q`, at `depth` from the edge, takes the rim colour.
///
/// The rim's share falls from 1 to 0 across a band `softness` wide centred
/// on the rim width (moved in and out by the blotch noise, and a little by
/// fine grain). Away from the edge the share is the wash, mottled and
/// settling towards the bottom (`down` is 0 at the top of the shape, 1 at
/// the bottom); the two combine as `edge + (1 − edge) · wash`. Within the band, rings are given to the rim by an ordered
/// dither over the ring number (golden-ratio steps), so dark rings spread
/// evenly through it and the mix reads as a gradual change of tone. The two
/// outermost rings are always rim, so the rim never breaks.
fn rim_at(p: &PooledEdgeParams, noise: &mut Noise, q: Point, depth: f64, grain: f64, down: f64) -> bool {
    if depth < p.row_spacing * 1.5 {
        return true;
    }
    let centre = p.rim_width + p.blotchiness * noise.at(q, p.blotch_size, 0) + 0.25 * p.softness * noise.at(q, grain, 1);
    let edge = if p.softness > 0.0 { 0.5 - (depth - centre) / p.softness } else if depth < centre { 1.0 } else { 0.0 };
    let edge = edge.clamp(0.0, 1.0);
    // away from the edge: a wash, mottled in blotches, settling downwards
    let wash = (p.wash + p.mottling * noise.at(q, p.blotch_size, 3) + p.settling * (2.0 * down - 1.0)).clamp(0.0, 1.0);
    let share = edge + (1.0 - edge) * wash;
    dithered(p, noise, q, depth, grain, share)
}

/// Whether a point takes the rim colour, for a rim-colour share there.
fn dithered(p: &PooledEdgeParams, noise: &mut Noise, q: Point, depth: f64, grain: f64, share: f64) -> bool {
    let share = if p.unsewn { held_up(share, p.faintest) } else { share };
    let ring = (depth / p.row_spacing).round();
    // the dither drifts along the rings, so dark rings break into strokes
    // instead of running all the way round like contour lines
    let drift = 2.0 * noise.at(q, grain * 2.0, 2);
    let dither = (ring * 0.618_033_988_749_895 + drift).rem_euclid(1.0);
    share > dither
}

/// With the centre unsewn: a share below `faintest` is raised to it, and
/// below half of it the fabric is left bare, so that what is sewn reads as a
/// tone rather than as lines.
fn held_up(share: f64, faintest: f64) -> f64 {
    if share < faintest * 0.5 {
        0.0
    } else {
        share.max(faintest)
    }
}

/// A closed ring's points without the repeated end point.
fn open_ring(ring: &[Point]) -> Vec<Point> {
    let mut pts = ring.to_vec();
    if pts.len() > 1 && pts[0].distance(pts[pts.len() - 1]) < 1e-9 {
        pts.pop();
    }
    pts
}

/// Insert points so that no step along the (closed) ring is longer than `step`.
fn densify(ring: &[Point], step: f64) -> Vec<Point> {
    let mut out = Vec::with_capacity(ring.len() * 2);
    for i in 0..ring.len() {
        let a = ring[i];
        let b = ring[(i + 1) % ring.len()];
        out.push(a);
        let n = (a.distance(b) / step).floor() as usize;
        for k in 1..=n {
            let t = k as f64 / (n + 1) as f64;
            out.push(a.lerp(b, t));
        }
    }
    out
}

/// Cyclic runs of equal values: `(start index, count)`.
fn runs(flags: &[bool]) -> Vec<(usize, usize)> {
    let n = flags.len();
    let Some(first_change) = (0..n).find(|&i| flags[i] != flags[(i + n - 1) % n]) else {
        return vec![(0, n)];
    };
    let mut out = Vec::new();
    let mut i = first_change;
    let mut seen = 0;
    while seen < n {
        let mut count = 1;
        while count < n - seen && flags[(i + count) % n] == flags[i] {
            count += 1;
        }
        out.push((i, count));
        seen += count;
        i = (i + count) % n;
    }
    out
}

fn run_length(ring: &[Point], start: usize, count: usize) -> f64 {
    let n = ring.len();
    (0..count).map(|k| ring[(start + k) % n].distance(ring[(start + k + 1) % n])).sum()
}

/// Flip runs shorter than `min_arc`, shortest first, until none is left (or
/// the whole ring is one colour).
fn absorb_short_runs(ring: &[Point], flags: &mut [bool], min_arc: f64) {
    loop {
        let rs = runs(flags);
        if rs.len() < 2 {
            return;
        }
        let shortest = rs
            .iter()
            .map(|&(s, c)| (run_length(ring, s, c), s, c))
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .expect("at least two runs");
        if shortest.0 >= min_arc {
            return;
        }
        let n = flags.len();
        for k in 0..shortest.2 {
            let i = (shortest.1 + k) % n;
            flags[i] = !flags[i];
        }
    }
}

/// Rings of the centre colour (mm of thread) a piece cut off from the rest
/// of that colour must hold to be sewn as a path of its own (one jump)
/// rather than given to the rim colour. Specks left by the dither hold a few
/// millimetres (at most 31 on a 1.9× test cloud); a region beyond a
/// knocked-out vein whose ends nearly reach the outline (only rim colour
/// there) holds metres, and giving it to the rim turned all of it dark.
const KEEP_CENTRE_PIECE: f64 = 100.0;

/// Find runs of one colour that are cut off from the main body of that
/// colour and flip them. Two runs of a colour belong together when any of
/// their points are within `connect`. The rim's main body is whatever
/// touches the shape's edge (depth below `edge`); the centre's is its
/// largest piece, and any other piece holding [`KEEP_CENTRE_PIECE`] is kept
/// too. Returns whether anything changed.
fn absorb_islands(rings: &mut [(Vec<Point>, Vec<bool>, Vec<f64>)], connect: f64, edge: f64) -> bool {
    // runs: (ring, start, count, rim)
    let mut all_runs: Vec<(usize, usize, usize, bool)> = Vec::new();
    for (r, (_, flags, _)) in rings.iter().enumerate() {
        for (s, c) in runs(flags) {
            all_runs.push((r, s, c, flags[s]));
        }
    }
    let mut parent: Vec<usize> = (0..all_runs.len()).collect();
    fn find(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    // spatial hash of every point, tagged with its run
    let cell = connect.max(1e-6);
    let key = |q: Point| ((q.x / cell).floor() as i64, (q.y / cell).floor() as i64);
    let mut grid: HashMap<(i64, i64), Vec<(Point, usize)>> = HashMap::new();
    for (id, &(r, s, c, _)) in all_runs.iter().enumerate() {
        let ring = &rings[r].0;
        for k in 0..c {
            let q = ring[(s + k) % ring.len()];
            grid.entry(key(q)).or_default().push((q, id));
        }
    }
    for (&(cx, cy), points) in &grid {
        for dx in -1..=1 {
            for dy in -1..=1 {
                let Some(others) = grid.get(&(cx + dx, cy + dy)) else { continue };
                for &(q, a) in points {
                    for &(o, b) in others {
                        if a < b && all_runs[a].3 == all_runs[b].3 && q.distance(o) <= connect {
                            let (ra, rb) = (find(&mut parent, a), find(&mut parent, b));
                            if ra != rb {
                                parent[ra] = rb;
                            }
                        }
                    }
                }
            }
        }
    }
    // the main body of each colour
    let mut touches_edge: HashMap<usize, bool> = HashMap::new();
    let mut centre_size: HashMap<usize, f64> = HashMap::new();
    for (id, &(r, s, c, rim)) in all_runs.iter().enumerate() {
        let root = find(&mut parent, id);
        let (ring, _, depths) = &rings[r];
        if rim {
            let at_edge = (0..c).any(|k| depths[(s + k) % ring.len()] < edge);
            *touches_edge.entry(root).or_default() |= at_edge;
        } else {
            *centre_size.entry(root).or_default() += run_length(ring, s, c);
        }
    }
    let main_centre = centre_size.iter().max_by(|a, b| a.1.total_cmp(b.1)).map(|(&root, _)| root);
    let mut changed = false;
    for (id, &(r, s, c, rim)) in all_runs.iter().enumerate() {
        let root = find(&mut parent, id);
        // rim runs can all be reached (see `chain`'s free travel); a large
        // piece of the centre colour is worth a jump of its own
        let keep = rim || Some(root) == main_centre || centre_size.get(&root).is_some_and(|&l| l >= KEEP_CENTRE_PIECE * crate::PIXELS_PER_MM);
        if !keep {
            let flags = &mut rings[r].1;
            let n = flags.len();
            for k in 0..c {
                flags[(s + k) % n] = !rim;
            }
            changed = true;
        }
    }
    changed
}

/// With the centre unsewn: islands of rim colour (runs within `connect` of
/// each other) that neither touch the edge nor hold `min_island` of thread
/// are left bare, since each would cost a jump and a cut. Returns whether
/// anything changed.
fn absorb_rim_islands(rings: &mut [(Vec<Point>, Vec<bool>, Vec<f64>)], connect: f64, edge: f64, min_island: f64) -> bool {
    let mut all_runs: Vec<(usize, usize, usize)> = Vec::new();
    for (r, (_, flags, _)) in rings.iter().enumerate() {
        for (s, c) in runs(flags) {
            if flags[s] {
                all_runs.push((r, s, c));
            }
        }
    }
    let mut parent: Vec<usize> = (0..all_runs.len()).collect();
    fn find(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    let cell = connect.max(1e-6);
    let key = |q: Point| ((q.x / cell).floor() as i64, (q.y / cell).floor() as i64);
    let mut grid: HashMap<(i64, i64), Vec<(Point, usize)>> = HashMap::new();
    for (id, &(r, s, c)) in all_runs.iter().enumerate() {
        let ring = &rings[r].0;
        for k in 0..c {
            let q = ring[(s + k) % ring.len()];
            grid.entry(key(q)).or_default().push((q, id));
        }
    }
    for (&(cx, cy), points) in &grid {
        for dx in -1..=1 {
            for dy in -1..=1 {
                let Some(others) = grid.get(&(cx + dx, cy + dy)) else { continue };
                for &(q, a) in points {
                    for &(o, b) in others {
                        if a < b && q.distance(o) <= connect {
                            let (ra, rb) = (find(&mut parent, a), find(&mut parent, b));
                            if ra != rb {
                                parent[ra] = rb;
                            }
                        }
                    }
                }
            }
        }
    }
    let mut at_edge: HashMap<usize, bool> = HashMap::new();
    let mut length: HashMap<usize, f64> = HashMap::new();
    for (id, &(r, s, c)) in all_runs.iter().enumerate() {
        let root = find(&mut parent, id);
        let (ring, _, depths) = &rings[r];
        *at_edge.entry(root).or_default() |= (0..c).any(|k| depths[(s + k) % ring.len()] < edge);
        *length.entry(root).or_default() += run_length(ring, s, c);
    }
    let mut changed = false;
    for (id, &(r, s, c)) in all_runs.iter().enumerate() {
        let root = find(&mut parent, id);
        if !at_edge[&root] && length[&root] < min_island {
            let flags = &mut rings[r].1;
            let n = flags.len();
            for k in 0..c {
                flags[(s + k) % n] = false;
            }
            changed = true;
        }
    }
    changed
}

struct Arc {
    points: Vec<Point>,
    closed: bool,
    rim: bool,
}

/// The ring cut into runs of one colour. Neighbouring runs share their end
/// point, so together they cover the whole ring.
fn split_ring(ring: &[Point], flags: &[bool]) -> Vec<Arc> {
    let n = ring.len();
    let rs = runs(flags);
    if rs.len() == 1 {
        return vec![Arc { points: ring.to_vec(), closed: true, rim: flags[0] }];
    }
    rs.into_iter()
        .map(|(s, c)| Arc { points: (0..=c).map(|k| ring[(s + k) % n]).collect(), closed: false, rim: flags[s] })
        .collect()
}

/// Where an arc can be entered: `(point, index, reversed)`. A closed arc
/// anywhere; an open one anywhere too, sewing on to its end (`reversed`:
/// back to its start). Entering an open arc part-way leaves the rest of it
/// for later (see [`entered`]).
fn entries(arc: &Arc) -> Vec<(Point, usize, bool)> {
    if arc.closed {
        arc.points.iter().enumerate().map(|(k, &q)| (q, k, false)).collect()
    } else {
        let last = arc.points.len() - 1;
        let mut out = vec![(arc.points[0], 0, false), (arc.points[last], last, true)];
        for k in 1..last {
            out.push((arc.points[k], k, false));
            out.push((arc.points[k], k, true));
        }
        out
    }
}

/// The arc's points in sewing order, entered at `entry`, and what is left of
/// it when an open arc is entered part-way.
fn entered(arc: Arc, entry: usize, reversed: bool) -> (Vec<Point>, Option<Arc>) {
    if arc.closed {
        let n = arc.points.len();
        return ((0..=n).map(|k| arc.points[(entry + k) % n]).collect(), None);
    }
    let last = arc.points.len() - 1;
    let (mut sewn, rest) = if reversed {
        (arc.points[..=entry].to_vec(), (entry < last).then(|| arc.points[entry..].to_vec()))
    } else {
        (arc.points[entry..].to_vec(), (entry > 0).then(|| arc.points[..=entry].to_vec()))
    };
    if reversed {
        sewn.reverse();
    }
    let rest = rest.filter(|r| r.len() >= 2).map(|points| Arc { points, closed: false, rim: arc.rim });
    (sewn, rest)
}

/// A path being sewn, with its length so far and a grid of its points, so
/// that a way back along it can be found quickly.
struct Sewn {
    points: Vec<Point>,
    cum: Vec<f64>,
    cell: f64,
    grid: HashMap<(i64, i64), Vec<usize>>,
}

impl Sewn {
    fn new(cell: f64) -> Sewn {
        Sewn { points: Vec::new(), cum: Vec::new(), cell: cell.max(1e-6), grid: HashMap::new() }
    }

    fn key(&self, q: Point) -> (i64, i64) {
        ((q.x / self.cell).floor() as i64, (q.y / self.cell).floor() as i64)
    }

    fn push(&mut self, q: Point) {
        let len = match (self.points.last(), self.cum.last()) {
            (Some(&last), Some(&c)) => c + last.distance(q),
            _ => 0.0,
        };
        let k = self.key(q);
        self.grid.entry(k).or_default().push(self.points.len());
        self.points.push(q);
        self.cum.push(len);
    }

    fn near(&self, q: Point, reach: f64) -> Vec<usize> {
        let (cx, cy) = self.key(q);
        let mut out = Vec::new();
        for dx in -1..=1 {
            for dy in -1..=1 {
                for &j in self.grid.get(&(cx + dx, cy + dy)).into_iter().flatten() {
                    if self.points[j].distance(q) <= reach {
                        out.push(j);
                    }
                }
            }
        }
        out
    }

    /// The shortest walk over what is sewn (along it, and across to sewn
    /// points within `reach`) from the end to a point that `goal` accepts,
    /// no longer than `limit`. Returns the points to walk through, from just
    /// after the end to the goal point.
    /// A step across from one sewn stitch to another costs `hop_cost` times
    /// its length, so that the walk keeps to the rows where it can.
    fn travel(&self, reach: f64, hop_cost: f64, limit: f64, goal: impl Fn(Point) -> bool) -> Option<Vec<usize>> {
        use std::cmp::Reverse;
        use std::collections::BinaryHeap;
        let n = self.points.len();
        let start = n.checked_sub(1)?;
        let mut dist = vec![f64::INFINITY; n];
        let mut prev = vec![usize::MAX; n];
        let mut heap = BinaryHeap::new();
        dist[start] = 0.0;
        heap.push(Reverse((Ordered(0.0), start)));
        while let Some(Reverse((Ordered(d), i))) = heap.pop() {
            if d > dist[i] {
                continue;
            }
            if d > limit {
                return None;
            }
            if goal(self.points[i]) {
                let mut route = vec![i];
                let mut j = i;
                while prev[j] != usize::MAX && prev[j] != start {
                    j = prev[j];
                    route.push(j);
                }
                route.reverse();
                if i == start {
                    route.clear();
                }
                return Some(route);
            }
            let mut next: Vec<(usize, f64)> = self.near(self.points[i], reach).into_iter().map(|j| (j, hop_cost)).collect();
            if i > 0 {
                next.push((i - 1, 1.0));
            }
            if i + 1 < n {
                next.push((i + 1, 1.0));
            }
            for (j, cost) in next {
                let nd = d + cost * self.points[i].distance(self.points[j]);
                if nd < dist[j] {
                    dist[j] = nd;
                    prev[j] = i;
                    heap.push(Reverse((Ordered(nd), j)));
                }
            }
        }
        None
    }
}

/// A float that sorts (no NaNs arise here).
#[derive(Copy, Clone, PartialEq, PartialOrd)]
struct Ordered(f64);
impl Eq for Ordered {}
impl Ord for Ordered {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.0.total_cmp(&other.0)
    }
}

/// Join arcs into paths, always going on with the arc nearest to where the
/// last one ended. When the nearest is further than `connect`, run back along
/// the stitches just sewn (they hide the travel) to the point nearest an
/// unsewn arc, if that is no more than `max_back`; otherwise start a new path
/// (a jump). Running back may step across to other sewn stitches within
/// `reach`, at `hop_cost` times the length.
/// Each point comes with whether the stitch arriving at it is travel.
fn chain(mut arcs: Vec<Arc>, start: Option<Point>, connect: f64, reach: f64, hop_cost: f64, free: Option<&geos::PreparedGeometry>) -> Vec<Vec<(Point, bool)>> {
    // travelling over its own stitches is hidden, so it may go a long way
    let max_back = (connect * 400.0).max(300.0 * crate::PIXELS_PER_MM);
    let mut paths: Vec<Vec<(Point, bool)>> = Vec::new();
    let mut sewn = Sewn::new(connect);
    let mut here = match start {
        Some(p) => p,
        None => match arcs.first() {
            Some(a) => a.points[0],
            None => return paths,
        },
    };
    while !arcs.is_empty() {
        // nearest entry to where we are: (distance, arc, entry index, reversed)
        let mut best = (f64::INFINITY, 0usize, 0usize, false);
        for (i, arc) in arcs.iter().enumerate() {
            for (q, k, rev) in entries(arc) {
                let d = here.distance(q);
                if d < best.0 {
                    best = (d, i, k, rev);
                }
            }
        }
        let mut route: Vec<Point> = Vec::new();
        let mut new_path = paths.is_empty() || best.0 > connect;
        let mut travelled = false;
        // free travel: straight to the nearest arc when that stays inside
        if best.0 > connect && !paths.is_empty() {
            if let Some(inside) = free {
                let entry = entries(&arcs[best.1]).into_iter().find(|e| e.1 == best.2 && e.2 == best.3).map(|e| e.0);
                if let Some(to) = entry {
                    let line = kernel::line_string(&[here, to]).ok();
                    if line.is_some_and(|l| inside.covers(&l).unwrap_or(false)) {
                        new_path = false;
                        best.0 = 0.0;
                        travelled = true;
                    }
                }
            }
        }
        if best.0 > connect && !sewn.points.is_empty() {
            // travel over what is sewn to the nearest point within reach of an arc
            let mut targets: HashMap<(i64, i64), Vec<Point>> = HashMap::new();
            for arc in &arcs {
                for (q, _, _) in entries(arc) {
                    targets.entry(sewn.key(q)).or_default().push(q);
                }
            }
            let goal = |q: Point| {
                let (cx, cy) = sewn.key(q);
                (-1..=1).any(|dx| {
                    (-1..=1).any(|dy| targets.get(&(cx + dx, cy + dy)).is_some_and(|v| v.iter().any(|t| t.distance(q) <= connect)))
                })
            };
            if let Some(walk) = sewn.travel(reach, hop_cost, max_back, goal) {
                route.extend(walk.iter().map(|&m| sewn.points[m]));
                let from = route.last().copied().unwrap_or(here);
                best = (f64::INFINITY, 0, 0, false);
                for (i, arc) in arcs.iter().enumerate() {
                    for (q, k, rev) in entries(arc) {
                        let d = from.distance(q);
                        if d < best.0 {
                            best = (d, i, k, rev);
                        }
                    }
                }
                new_path = false;
                travelled = true;
            }
        }
        let (_, index, entry, reversed) = best;
        let (pts, rest) = entered(arcs.swap_remove(index), entry, reversed);
        arcs.extend(rest);
        if new_path {
            paths.push(Vec::new());
            sewn = Sewn::new(connect);
        }
        let path = paths.last_mut().expect("a path");
        let fresh = path.is_empty();
        // the route and the step onto the arc are travel; the arc itself is not
        let route_len = route.len();
        for (n, q) in route.into_iter().chain(pts).enumerate() {
            path.push((q, !fresh && travelled && n <= route_len));
            sewn.push(q);
        }
        here = path.last().expect("points").0;
    }
    paths
}

/// Smooth value noise in about `[-1, 1]` (two octaves), seeded like the
/// rest of the engine's randomness so a design always stitches the same.
struct Noise {
    seed: String,
    cache: HashMap<(i64, i64, u8), f64>,
}

impl Noise {
    fn new(seed: &str) -> Noise {
        Noise { seed: seed.to_string(), cache: HashMap::new() }
    }

    fn lattice(&mut self, i: i64, j: i64, octave: u8) -> f64 {
        let seed = &self.seed;
        *self.cache.entry((i, j, octave)).or_insert_with(|| {
            let key = join_args(&[&seed.as_str(), &"pooled-edge", &octave, &i, &j]);
            uniform_floats(&key)[0] * 2.0 - 1.0
        })
    }

    fn octave(&mut self, q: Point, size: f64, octave: u8) -> f64 {
        let (x, y) = (q.x / size, q.y / size);
        let (i, j) = (x.floor() as i64, y.floor() as i64);
        let fade = |t: f64| t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
        let (u, v) = (fade(x - i as f64), fade(y - j as f64));
        let a = self.lattice(i, j, octave);
        let b = self.lattice(i + 1, j, octave);
        let c = self.lattice(i, j + 1, octave);
        let d = self.lattice(i + 1, j + 1, octave);
        let top = a + (b - a) * u;
        let bottom = c + (d - c) * u;
        top + (bottom - top) * v
    }

    /// Noise of feature size `size` from its own `stream`, so that two
    /// layers (blotches and grain) do not follow each other.
    fn at(&mut self, q: Point, size: f64, stream: u8) -> f64 {
        if !(size > 0.0) {
            return 0.0;
        }
        let o = stream * 2;
        (self.octave(q, size, o) + 0.5 * self.octave(q, size / 2.0, o + 1)) / 1.5
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(size: f64) -> Geometry {
        let s = size;
        kernel::polygon(&[Point::new(0.0, 0.0), Point::new(s, 0.0), Point::new(s, s), Point::new(0.0, s), Point::new(0.0, 0.0)], &[]).unwrap()
    }

    fn params() -> PooledEdgeParams {
        let mm = crate::PIXELS_PER_MM;
        PooledEdgeParams {
            row_spacing: 0.25 * mm,
            max_stitch_length: 3.0 * mm,
            tolerance: 0.2 * mm,
            rim_width: 2.5 * mm,
            blotchiness: 1.5 * mm,
            blotch_size: 10.0 * mm,
            softness: 3.0 * mm,
            wash: 0.15,
            mottling: 0.2,
            settling: 0.15,
            min_arc: 1.5 * mm,
            join_style: 1,
            seed: "test".into(),
            unsewn: false,
            faintest: 0.3,
            min_island: 10.0 * mm,
        }
    }

    #[test]
    fn unsewn_centre_leaves_the_fabric_bare() {
        let mm = crate::PIXELS_PER_MM;
        let shape = square(30.0 * mm);
        let p = PooledEdgeParams { unsewn: true, wash: 0.1, mottling: 0.0, settling: 0.0, ..params() };
        let out = pooled_edge_fill(&shape, &p, None, None, None).unwrap();
        assert!(out.centre.is_empty());
        assert!(!out.rim.is_empty());
        // the middle (a wash of 10%, under half the faintest 30%) is left bare
        let middle = |q: &Point| (q.x - 15.0 * mm).abs() < 7.0 * mm && (q.y - 15.0 * mm).abs() < 7.0 * mm;
        let n = out.rim.iter().flatten().filter(|q| middle(q)).count();
        assert_eq!(n, 0, "{n} stitches in the bare middle");
        // and nothing crosses bare fabric: no stitch is longer than a short hop
        // between rings, other than along a ring
        for path in &out.rim {
            for w in path.windows(2) {
                assert!(w[0].distance(w[1]) <= p.max_stitch_length + 0.01, "{:?} {:?} {}", w[0], w[1], w[0].distance(w[1]) / mm);
            }
        }
    }

    #[test]
    fn unsewn_centre_holds_a_faint_share_up() {
        assert_eq!(held_up(0.1, 0.3), 0.0);
        assert_eq!(held_up(0.2, 0.3), 0.3);
        assert_eq!(held_up(0.6, 0.3), 0.6);
    }

    #[test]
    fn runs_wrap_around() {
        assert_eq!(runs(&[true, true, true]), vec![(0, 3)]);
        assert_eq!(runs(&[true, false, false, true]), vec![(1, 2), (3, 2)]);
    }

    #[test]
    fn rim_hugs_the_edge_and_centre_fills_the_middle() {
        let mm = crate::PIXELS_PER_MM;
        let shape = square(30.0 * mm);
        let out = pooled_edge_fill(&shape, &params(), None, None, None).unwrap();
        assert!(!out.rim.is_empty() && !out.centre.is_empty());
        let boundary = shape.boundary().unwrap();
        let depth = |q: Point| boundary.distance(&kernel::point(q).unwrap()).unwrap();
        let mean = |paths: &[Vec<Point>]| {
            let all: Vec<f64> = paths.iter().flatten().map(|&q| depth(q)).collect();
            all.iter().sum::<f64>() / all.len() as f64
        };
        assert!(mean(&out.rim) < 4.0 * mm, "rim mean depth {}", mean(&out.rim) / mm);
        assert!(mean(&out.centre) > 5.0 * mm, "centre mean depth {}", mean(&out.centre) / mm);
        // the rim is a band all round, so it needs few jumps
        assert!(out.rim.len() <= 6, "{} rim paths", out.rim.len());
    }

    /// A knocked-out vein whose ends nearly reach the outline leaves only
    /// rim colour around them, so the centre colour on one side of it is cut
    /// off from the rest. It is still sewn (with a jump), not turned to rim.
    #[test]
    fn centre_colour_beyond_a_vein_is_kept() {
        let mm = crate::PIXELS_PER_MM;
        let s = 40.0 * mm;
        let outer = [Point::new(0.0, 0.0), Point::new(s, 0.0), Point::new(s, s), Point::new(0.0, s), Point::new(0.0, 0.0)];
        let (a, b, y0, y1) = (1.5 * mm, s - 1.5 * mm, 15.0 * mm, 16.5 * mm);
        let vein = vec![Point::new(a, y0), Point::new(b, y0), Point::new(b, y1), Point::new(a, y1), Point::new(a, y0)];
        let shape = kernel::polygon(&outer, &[vein]).unwrap();
        // the rim is measured from the outline before knock-out, as for a fill
        let edge = kernel::polygon(&outer, &[]).unwrap();
        let out = pooled_edge_fill(&shape, &params(), None, Some(&edge), None).unwrap();
        let above = out.centre.iter().flatten().filter(|q| q.y < 12.0 * mm).count();
        let below = out.centre.iter().flatten().filter(|q| q.y > 20.0 * mm).count();
        assert!(above > 300 && below > 300, "centre stitches above the vein {above}, below {below}");
        assert!(out.centre.len() <= 3, "{} centre paths", out.centre.len());
    }

    /// Holes growing into one another can enclose a pocket of the fill that
    /// the isocontours never reach (the ported `offset_polygon` swallows it
    /// when it offsets the merged hole). It gets rings of its own.
    #[test]
    fn pocket_between_holes_is_filled() {
        let mm = crate::PIXELS_PER_MM;
        let s = 60.0 * mm;
        let outer = [Point::new(0.0, 0.0), Point::new(s, 0.0), Point::new(s, s), Point::new(0.0, s), Point::new(0.0, 0.0)];
        // three "eyes" 20.4 mm apart; without the extra rings 10.9 mm² of the
        // middle is not sewn
        let gap = 20.43 * mm;
        let centres = [Point::new(30.0 * mm - gap / 2.0, 25.0 * mm), Point::new(30.0 * mm + gap / 2.0, 25.0 * mm), Point::new(30.0 * mm, 25.0 * mm + gap * 0.8)];
        let holes: Vec<Vec<Point>> = centres.iter().map(|&q| kernel::polygon_rings(&kernel::point(q).unwrap().buffer(2.0 * mm, 8).unwrap()).unwrap().0).collect();
        let shape = kernel::polygon(&outer, &holes).unwrap();
        let p = params();
        let out = pooled_edge_fill(&shape, &p, None, None, None).unwrap();
        let rings: Vec<Geometry> = out.rim.iter().zip(&out.rim_travel).chain(out.centre.iter().zip(&out.centre_travel)).flat_map(|(path, travel)| {
            // the stitches along rings only, not travel
            let mut runs = Vec::new();
            for k in 1..path.len() {
                if !travel[k] {
                    runs.push(kernel::line_string(&[path[k - 1], path[k]]).unwrap());
                }
            }
            runs
        }).collect();
        let covered = Geometry::create_geometry_collection(rings).unwrap().buffer(p.row_spacing * 0.75, 4).unwrap();
        // between the three holes
        let (cx, cy) = (30.0 * mm, 25.0 * mm + gap * 0.8 / 3.0);
        let middle = kernel::polygon(&[Point::new(cx - 6.0 * mm, cy - 6.0 * mm), Point::new(cx + 6.0 * mm, cy - 6.0 * mm), Point::new(cx + 6.0 * mm, cy + 6.0 * mm), Point::new(cx - 6.0 * mm, cy + 6.0 * mm), Point::new(cx - 6.0 * mm, cy - 6.0 * mm)], &[]).unwrap();
        let bare = shape.difference(&covered).unwrap().intersection(&middle).unwrap().area().unwrap() / (mm * mm);
        assert!(bare < 1.0, "{bare:.2} mm² between the holes not sewn");
    }

    #[test]
    fn same_seed_same_stitches() {
        let shape = square(20.0 * crate::PIXELS_PER_MM);
        let a = pooled_edge_fill(&shape, &params(), None, None, None).unwrap();
        let b = pooled_edge_fill(&shape, &params(), None, None, None).unwrap();
        assert_eq!(a.rim, b.rim);
        assert_eq!(a.centre, b.centre);
    }
}
