//! A walk along the middle of a thin shape (a letter's strokes), for basting
//! that the shape's stitching covers (ours). The middle is the shape's
//! approximate medial axis: the edges of the Voronoi diagram of its densified
//! outline that lie inside it, without the short side branches that reach
//! into corners. The walk starts where it is asked to, goes down and back
//! every branch on the way, and ends where it is asked to, so it never leaves
//! the shape.

use crate::geom::{Point, PIXELS_PER_MM};
use crate::kernel::{self, Geom, Geometry};
use std::collections::HashMap;

/// Outline sample spacing.
const SAMPLE_MM: f64 = 0.2;
/// Side branches shorter than this are cut off.
const SPUR_MM: f64 = 1.0;

struct Graph {
    points: Vec<Point>,
    /// (a, b, alive)
    edges: Vec<(usize, usize, bool)>,
    adj: Vec<Vec<usize>>,
}

impl Graph {
    fn degree(&self, n: usize) -> usize {
        self.adj[n].iter().filter(|&&e| self.edges[e].2).count()
    }
    fn other(&self, e: usize, n: usize) -> usize {
        let (a, b, _) = self.edges[e];
        if a == n {
            b
        } else {
            a
        }
    }
    fn len(&self, e: usize) -> f64 {
        let (a, b, _) = self.edges[e];
        self.points[a].distance(self.points[b])
    }
    fn alive_nodes(&self) -> Vec<usize> {
        (0..self.points.len()).filter(|&n| self.degree(n) > 0).collect()
    }
}

fn densified(ring: &[Point], step: f64) -> Vec<Point> {
    let mut out = Vec::new();
    for w in ring.windows(2) {
        let n = (w[0].distance(w[1]) / step).ceil().max(1.0) as usize;
        for k in 0..n {
            let t = k as f64 / n as f64;
            out.push(Point::new(w[0].x + (w[1].x - w[0].x) * t, w[0].y + (w[1].y - w[0].y) * t));
        }
    }
    out
}

fn graph(part: &Geometry) -> Option<Graph> {
    let (shell, holes) = kernel::polygon_rings(part).ok()?;
    let mut samples = densified(&shell, SAMPLE_MM * PIXELS_PER_MM);
    for h in &holes {
        samples.extend(densified(h, SAMPLE_MM * PIXELS_PER_MM));
    }
    if samples.len() < 4 {
        return None;
    }
    let points = Geometry::create_multipoint(samples.iter().map(|&p| kernel::point(p)).collect::<Result<Vec<_>, _>>().ok()?).ok()?;
    let edges = points.voronoi(None::<&Geometry>, 0.0, true).ok()?;
    let inside = part.buffer(-0.01 * PIXELS_PER_MM, 4).ok()?;
    let prepared = inside.to_prepared_geom().ok()?;
    let mut g = Graph { points: Vec::new(), edges: Vec::new(), adj: Vec::new() };
    let mut ids: HashMap<(i64, i64), usize> = HashMap::new();
    let mut id = |g: &mut Graph, p: Point| -> usize {
        let key = ((p.x * 1000.0).round() as i64, (p.y * 1000.0).round() as i64);
        *ids.entry(key).or_insert_with(|| {
            g.points.push(p);
            g.adj.push(Vec::new());
            g.points.len() - 1
        })
    };
    for line in kernel::line_strings(&edges).ok()? {
        if line.len() < 2 {
            continue;
        }
        let Ok(seg) = kernel::line_string(&line) else { continue };
        if !prepared.contains(&seg).unwrap_or(false) {
            continue;
        }
        for w in line.windows(2) {
            let (a, b) = (id(&mut g, w[0]), id(&mut g, w[1]));
            if a != b {
                g.edges.push((a, b, true));
                let e = g.edges.len() - 1;
                g.adj[a].push(e);
                g.adj[b].push(e);
            }
        }
    }
    // cut off short side branches (from a loose end to the first fork)
    for _ in 0..3 {
        let mut cut = false;
        for leaf in 0..g.points.len() {
            if g.degree(leaf) != 1 {
                continue;
            }
            let mut chain = Vec::new();
            let mut length = 0.0;
            let (mut n, mut prev) = (leaf, usize::MAX);
            loop {
                let next: Vec<usize> = g.adj[n].iter().copied().filter(|&e| g.edges[e].2 && e != prev).collect();
                if g.degree(n) > 2 || next.is_empty() || (n != leaf && g.degree(n) == 1) {
                    break;
                }
                let e = next[0];
                chain.push(e);
                length += g.len(e);
                prev = e;
                n = g.other(e, n);
                if length >= SPUR_MM * PIXELS_PER_MM {
                    break;
                }
            }
            // a branch, not the whole of a simple line
            if length < SPUR_MM * PIXELS_PER_MM && g.degree(n) > 2 {
                for e in chain {
                    g.edges[e].2 = false;
                }
                cut = true;
            }
        }
        if !cut {
            break;
        }
    }
    (!g.alive_nodes().is_empty()).then_some(g)
}

fn nearest(g: &Graph, p: Point) -> usize {
    g.alive_nodes().into_iter().min_by(|&a, &b| g.points[a].distance(p).total_cmp(&g.points[b].distance(p))).unwrap()
}

/// Distances from `a` along the graph, and the edge each node is reached by.
fn dijkstra(g: &Graph, a: usize) -> (Vec<f64>, Vec<Option<usize>>) {
    let n = g.points.len();
    let mut dist = vec![f64::INFINITY; n];
    let mut via: Vec<Option<usize>> = vec![None; n];
    let mut heap = std::collections::BinaryHeap::new();
    dist[a] = 0.0;
    heap.push((std::cmp::Reverse(ordered(0.0)), a));
    while let Some((std::cmp::Reverse(d), u)) = heap.pop() {
        let d = f64::from_bits(d);
        if d > dist[u] {
            continue;
        }
        for &e in &g.adj[u] {
            if !g.edges[e].2 {
                continue;
            }
            let v = g.other(e, u);
            let nd = d + g.len(e);
            if nd < dist[v] {
                dist[v] = nd;
                via[v] = Some(e);
                heap.push((std::cmp::Reverse(ordered(nd)), v));
            }
        }
    }
    (dist, via)
}

/// Non-negative floats order like their bits.
fn ordered(x: f64) -> u64 {
    x.max(0.0).to_bits()
}

fn path_to(g: &Graph, via: &[Option<usize>], b: usize) -> Vec<usize> {
    let mut out = Vec::new();
    let mut v = b;
    while let Some(e) = via[v] {
        out.push(e);
        v = g.other(e, v);
    }
    out.reverse();
    out
}

/// A walk along the middle of `part` that covers all of it: from near
/// `from` (or its leftmost point) to near `to` (or as far on as it gets).
pub(super) fn centre_walk(part: &Geometry, from: Option<Point>, to: Option<&Geometry>) -> Option<Vec<Point>> {
    let mut g = graph(part)?;
    let nodes = g.alive_nodes();
    let start = match from {
        Some(p) => nearest(&g, p),
        None => nodes.iter().copied().min_by(|&a, &b| g.points[a].x.total_cmp(&g.points[b].x))?,
    };
    // only the part connected to the start
    let (dist, via) = dijkstra(&g, start);
    let reachable: Vec<usize> = nodes.iter().copied().filter(|&n| dist[n].is_finite()).collect();
    let end = match to {
        Some(next) => reachable.iter().copied().min_by(|&a, &b| {
            let d = |n: usize| kernel::point(g.points[n]).ok().and_then(|p| p.distance(next).ok()).unwrap_or(f64::INFINITY);
            d(a).total_cmp(&d(b))
        })?,
        // the far end of the longest way from the start
        None => reachable.iter().copied().max_by(|&a, &b| dist[a].total_cmp(&dist[b]))?,
    };
    let main = path_to(&g, &via, end);
    let mut reserved = vec![false; g.edges.len()];
    for &e in &main {
        reserved[e] = true;
    }
    let mut walk = vec![g.points[start]];
    // down and back every branch not on the way
    fn explore(g: &mut Graph, reserved: &[bool], n: usize, walk: &mut Vec<Point>) {
        let edges: Vec<usize> = g.adj[n].clone();
        for e in edges {
            if !g.edges[e].2 || reserved[e] {
                continue;
            }
            g.edges[e].2 = false;
            let m = g.other(e, n);
            walk.push(g.points[m]);
            explore(g, reserved, m, walk);
            walk.push(g.points[n]);
        }
    }
    let mut at = start;
    explore(&mut g, &reserved, at, &mut walk);
    for &e in &main {
        g.edges[e].2 = false;
        at = g.other(e, at);
        walk.push(g.points[at]);
        explore(&mut g, &reserved, at, &mut walk);
    }
    walk.dedup_by(|a, b| a.distance(*b) < 1e-6);
    (walk.len() >= 2).then_some(walk)
}
