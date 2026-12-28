//! Meander fill (port of `lib/stitches/meander_fill.py` from Ink/Stitch
//! v3.3.0, GPL-3.0-or-later).
//!
//! A tile pattern ([`crate::tiles`]) is laid over the shape and turned into a
//! graph of the segments that fit inside it. Starting from the shortest path
//! between a start and an end node, edges (and pairs of consecutive edges) of
//! the path are repeatedly replaced by longer detours through unused nodes,
//! picked with Ink/Stitch's hash-based random numbers, until no detour is left.
//! The resulting path is smoothed and stitched.
//!
//! The result depends on networkx's iteration orders, which are reproduced:
//! nodes and neighbours keep insertion order ([`Graph`]), the depth-first
//! search of `all_simple_edge_paths` and the bidirectional BFS of
//! `shortest_path` are ported line by line, and `ensure_connected` builds its
//! point sets in CPython's `set` iteration order (`connected_components`
//! returns sets of `(int, int)` tuples), which decides ties between equally
//! near node pairs.

use crate::error::{Error, Result};
use crate::geom::Point;
use crate::kernel;
use crate::stitches::running_stitch::{bean_stitch, even_running_stitch};
use crate::tiles;
use crate::utils::clamp_path::clamp_path_to_polygon;
use crate::utils::list::poprandom;
use crate::utils::prng::{iter_uniform_floats, join_args};
use crate::utils::smoothing::smooth_path;
use geos::{Geom, Geometry};
use crate::utils::py_set::{py_hash_tuple2, py_set_order};
use std::collections::HashMap;

/// The fill parameters meander fill reads (lengths in px, angle in radians).
#[derive(Clone, Debug)]
pub struct MeanderParams<'a> {
    pub pattern: &'a str,
    /// `meander_scale`: (x, y) factors, already clamped to ≥ 0.01.
    pub scale: (f64, f64),
    pub angle: f64,
    pub smoothness: f64,
    pub zigzag_spacing: f64,
    pub zigzag_width: f64,
    pub clip: bool,
    pub running_stitch_length: f64,
    pub running_stitch_tolerance: f64,
    pub bean_stitch_repeats: &'a [i64],
    pub repeats: i64,
    pub random_seed: &'a str,
}

/// Why a meander fill could not be made.
#[derive(Debug)]
pub enum MeanderFailure {
    /// `fill.fatal(...)` in Ink/Stitch: the tile left no closed loops inside the shape.
    NoGraph,
}

pub const NO_GRAPH_MESSAGE: &str =
    "Could not build graph for meander stitching. Try to enlarge your shape or scale your meander pattern down.";

// ---------------------------------------------------------------------------
// networkx.Graph with insertion-ordered nodes and neighbours

/// An undirected simple graph whose nodes are integer points, with networkx
/// `Graph` iteration order: nodes in insertion order, each node's neighbours
/// in the order they were connected.
#[derive(Clone, Debug, Default)]
pub struct Graph {
    keys: Vec<(i64, i64)>,
    index: HashMap<(i64, i64), usize>,
    alive: Vec<bool>,
    adj: Vec<Vec<usize>>,
}

impl Graph {
    pub fn new() -> Graph {
        Graph::default()
    }

    fn node(&mut self, k: (i64, i64)) -> usize {
        if let Some(&n) = self.index.get(&k) {
            if self.alive[n] {
                return n;
            }
        }
        // a new node (or one removed earlier) goes to the end of the order
        let n = self.keys.len();
        self.keys.push(k);
        self.alive.push(true);
        self.adj.push(Vec::new());
        self.index.insert(k, n);
        n
    }

    /// `G.add_edge(u, v)`
    pub fn add_edge(&mut self, u: (i64, i64), v: (i64, i64)) {
        let a = self.node(u);
        let b = self.node(v);
        self.add_edge_ids(a, b);
    }

    fn add_edge_ids(&mut self, a: usize, b: usize) {
        if !self.adj[a].contains(&b) {
            self.adj[a].push(b);
            if a != b {
                self.adj[b].push(a);
            }
        }
    }

    fn remove_edge(&mut self, a: usize, b: usize) {
        if let Some(i) = self.adj[a].iter().position(|&x| x == b) {
            self.adj[a].remove(i);
            if a != b {
                if let Some(j) = self.adj[b].iter().position(|&x| x == a) {
                    self.adj[b].remove(j);
                }
            }
        }
    }

    fn remove_node(&mut self, n: usize) {
        let nbrs = std::mem::take(&mut self.adj[n]);
        for u in nbrs {
            if u != n {
                if let Some(j) = self.adj[u].iter().position(|&x| x == n) {
                    self.adj[u].remove(j);
                }
            }
        }
        self.alive[n] = false;
    }

    /// Nodes in networkx order.
    pub fn nodes(&self) -> impl Iterator<Item = usize> + '_ {
        (0..self.keys.len()).filter(move |&n| self.alive[n])
    }

    pub fn node_count(&self) -> usize {
        self.alive.iter().filter(|&&a| a).count()
    }

    pub fn is_empty(&self) -> bool {
        self.node_count() == 0
    }

    pub fn point(&self, n: usize) -> Point {
        let (x, y) = self.keys[n];
        Point::new(x as f64, y as f64)
    }

    fn degree(&self, n: usize) -> usize {
        // a self-loop counts twice
        self.adj[n].len() + self.adj[n].iter().filter(|&&x| x == n).count()
    }

    /// `Tile._remove_dead_ends`: drop self-loops, then nodes of degree ≤ 1 until none are left.
    pub fn remove_dead_ends(&mut self) {
        let loops: Vec<usize> = self.nodes().filter(|&n| self.adj[n].contains(&n)).collect();
        for n in loops {
            self.remove_edge(n, n);
        }
        loop {
            let dead: Vec<usize> = self.nodes().filter(|&n| self.degree(n) <= 1).collect();
            if dead.is_empty() {
                return;
            }
            for n in dead {
                self.remove_node(n);
            }
        }
    }

    /// `nx.connected_components(G)`: each component's nodes in BFS (insertion) order.
    fn connected_components_bfs(&self) -> Vec<Vec<usize>> {
        let mut seen = vec![false; self.keys.len()];
        let mut out = Vec::new();
        for v in self.nodes() {
            if seen[v] {
                continue;
            }
            // _plain_bfs
            let mut comp = vec![v];
            seen[v] = true;
            let mut nextlevel = vec![v];
            while !nextlevel.is_empty() {
                let thislevel = std::mem::take(&mut nextlevel);
                for u in thislevel {
                    for &w in &self.adj[u] {
                        if !seen[w] {
                            seen[w] = true;
                            comp.push(w);
                            nextlevel.push(w);
                        }
                    }
                }
            }
            out.push(comp);
        }
        out
    }

    /// `nx.shortest_path(G, source, target)` (unweighted: `bidirectional_shortest_path`).
    fn shortest_path(&self, source: usize, target: usize) -> Option<Vec<usize>> {
        if source == target {
            return Some(vec![source]);
        }
        const UNSET: usize = usize::MAX;
        const ROOT: usize = usize::MAX - 1;
        let mut pred = vec![UNSET; self.keys.len()];
        let mut succ = vec![UNSET; self.keys.len()];
        pred[source] = ROOT;
        succ[target] = ROOT;
        let mut forward_fringe = vec![source];
        let mut reverse_fringe = vec![target];
        let mut meet = None;
        'outer: while !forward_fringe.is_empty() && !reverse_fringe.is_empty() {
            if forward_fringe.len() <= reverse_fringe.len() {
                let this_level = std::mem::take(&mut forward_fringe);
                for v in this_level {
                    for &w in &self.adj[v] {
                        if pred[w] == UNSET {
                            forward_fringe.push(w);
                            pred[w] = v;
                        }
                        if succ[w] != UNSET {
                            meet = Some(w);
                            break 'outer;
                        }
                    }
                }
            } else {
                let this_level = std::mem::take(&mut reverse_fringe);
                for v in this_level {
                    for &w in &self.adj[v] {
                        if succ[w] == UNSET {
                            succ[w] = v;
                            reverse_fringe.push(w);
                        }
                        if pred[w] != UNSET {
                            meet = Some(w);
                            break 'outer;
                        }
                    }
                }
            }
        }
        let w = meet?;
        let mut path = Vec::new();
        let mut x = w;
        loop {
            path.push(x);
            let p = pred[x];
            if p == ROOT {
                break;
            }
            x = p;
        }
        path.reverse();
        let mut x = succ[w];
        while x != ROOT {
            path.push(x);
            x = succ[x];
        }
        Some(path)
    }

    /// The first path yielded by `nx.all_simple_edge_paths(G.subgraph(nodes),
    /// source, target, cutoff)` with more than `min_edges` edges, where the
    /// subgraph's nodes are those `allowed` plus `source` and `target`.
    fn first_simple_edge_path(&self, allowed: &[bool], source: usize, target: usize, cutoff: usize, min_edges: usize) -> Option<Vec<(usize, usize)>> {
        if source == target {
            return None;
        }
        let ok = |n: usize| allowed[n] || n == source || n == target;
        let mut in_path = vec![false; self.keys.len()];
        // current path (without the dummy entry) and, per node on it, the next neighbour index to try
        let mut path: Vec<usize> = vec![source];
        let mut next: Vec<usize> = vec![0];
        in_path[source] = true;
        if cutoff == 0 {
            return None;
        }
        while let Some(&node) = path.last() {
            let depth = path.len() - 1;
            // 1. try to extend the current path
            let nbrs = &self.adj[node];
            let mut found = None;
            while next[depth] < nbrs.len() {
                let w = nbrs[next[depth]];
                next[depth] += 1;
                if ok(w) && !in_path[w] {
                    found = Some(w);
                    break;
                }
            }
            let Some(w) = found else {
                path.pop();
                next.pop();
                in_path[node] = false;
                continue;
            };
            // 2. reached the target?
            if w == target {
                if path.len() > min_edges {
                    let mut edges: Vec<(usize, usize)> = path.windows(2).map(|p| (p[0], p[1])).collect();
                    edges.push((node, w));
                    return Some(edges);
                }
                continue;
            }
            // 3. expand through w
            if path.len() < cutoff {
                path.push(w);
                next.push(0);
                in_path[w] = true;
            }
        }
        None
    }
}

// ---------------------------------------------------------------------------
// meander_fill.py

/// `meander_fill(fill, shape, original_shape, shape_index, starting_point, ending_point)`.
pub fn meander_fill(
    p: &MeanderParams,
    shape: &Geometry,
    original_shape: &Geometry,
    shape_index: usize,
    starting_point: Option<Point>,
    ending_point: Option<Point>,
) -> Result<std::result::Result<Vec<Point>, MeanderFailure>> {
    let Some(tile) = tiles::get_tile(p.pattern) else {
        return Ok(Ok(Vec::new()));
    };
    let mut graph = tile.to_graph(shape, p.scale, p.angle)?;
    if graph.is_empty() {
        return Ok(Err(MeanderFailure::NoGraph));
    }
    ensure_connected(&mut graph);
    let (start, end) = find_starting_and_ending_nodes(&graph, shape, starting_point, ending_point)?;
    let mut rng = iter_uniform_floats(&join_args(&[&p.random_seed, &"meander-fill", &shape_index]));
    let points = generate_meander_path(&mut graph, start, end, &mut rng)?;
    Ok(Ok(post_process(points, original_shape, p)?))
}

/// `ensure_connected(graph)`: join the components with the cheapest set of
/// shortest connections (`nx.k_edge_augmentation(graph, 1, avail=...)`).
fn ensure_connected(graph: &mut Graph) {
    let comps: Vec<Vec<usize>> = graph
        .connected_components_bfs()
        .into_iter()
        .map(|c| {
            let hashes: Vec<u64> = c.iter().map(|&n| py_hash_tuple2(graph.keys[n].0, graph.keys[n].1)).collect();
            py_set_order(&hashes).into_iter().map(|i| c[i]).collect()
        })
        .collect();
    if comps.len() < 2 {
        return;
    }

    // possible connections, in itertools.combinations order; GEOS nearest_points
    // of two MultiPoints keeps the first pair at the smallest distance
    let mut avail: Vec<(usize, usize, usize, usize, f64)> = Vec::new();
    for i in 0..comps.len() {
        for j in i + 1..comps.len() {
            let mut best = (usize::MAX, usize::MAX, f64::INFINITY);
            for &a in &comps[i] {
                let pa = graph.point(a);
                for &b in &comps[j] {
                    let d = graph.point(b) - pa;
                    let dist = (d.x * d.x + d.y * d.y).sqrt();
                    if dist < best.2 {
                        best = (a, b, dist);
                    }
                }
            }
            avail.push((i, j, best.0, best.1, best.2));
        }
    }

    // weighted_one_edge_augmentation: Kruskal over the component graph (stable
    // sort by weight), then the tree's edges in networkx's `edges()` order
    let mut order: Vec<usize> = (0..avail.len()).collect();
    order.sort_by(|&x, &y| avail[x].4.partial_cmp(&avail[y].4).unwrap_or(std::cmp::Ordering::Equal));
    let mut parent: Vec<usize> = (0..comps.len()).collect();
    fn find(parent: &mut [usize], mut x: usize) -> usize {
        while parent[x] != x {
            parent[x] = parent[parent[x]];
            x = parent[x];
        }
        x
    }
    let mut accepted: Vec<usize> = Vec::new();
    for k in order {
        let (i, j) = (avail[k].0, avail[k].1);
        let (ri, rj) = (find(&mut parent, i), find(&mut parent, j));
        if ri != rj {
            parent[ri] = rj;
            accepted.push(k);
        }
    }
    // T.edges(): by the smaller component index, then in acceptance order
    accepted.sort_by_key(|&k| avail[k].0);
    for k in accepted {
        let (_, _, a, b, _) = avail[k];
        graph.add_edge_ids(a, b);
    }
}

/// `find_starting_and_ending_nodes(graph, shape, starting_point, ending_point)`.
fn find_starting_and_ending_nodes(graph: &Graph, shape: &Geometry, starting_point: Option<Point>, ending_point: Option<Point>) -> Result<(usize, usize)> {
    let exterior = shape.get_exterior_ring()?;
    let starting_point = match starting_point {
        Some(p) => p,
        None => kernel::coords(&exterior)?.first().copied().ok_or_else(|| Error::Other("empty shape".into()))?,
    };
    let start_geom = kernel::point(starting_point)?;
    let ending_geom = match ending_point {
        Some(p) => kernel::point(p)?,
        None => {
            // pick a spot on the opposite side of the shape
            let projection = (exterior.project_normalized(&start_geom)? + 0.5) % 1.0;
            exterior.interpolate_normalized(projection)?
        }
    };

    let nodes: Vec<usize> = graph.nodes().collect();
    let multipoint = |ids: &[usize]| -> Result<Geometry> {
        let pts = ids.iter().map(|&n| kernel::point(graph.point(n))).collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(Geometry::create_multipoint(pts)?)
    };
    let all_points = multipoint(&nodes)?;
    let node_at = |p: Point| -> Result<usize> {
        let key = (p.x as i64, p.y as i64);
        graph.index.get(&key).copied().filter(|&n| graph.alive[n]).ok_or_else(|| Error::Other("meander: nearest point is not a node".into()))
    };
    let starting_node = node_at(kernel::nearest_points(&start_geom, &all_points)?.1)?;
    let mut ending_node = node_at(kernel::nearest_points(&ending_geom, &all_points)?.1)?;

    if starting_node == ending_node {
        // we need a path to start with, so pick a new ending node
        let rest = all_points.difference(&kernel::point(graph.point(starting_node))?)?;
        ending_node = node_at(kernel::nearest_points(&ending_geom, &rest)?.1)?;
    }
    Ok((starting_node, ending_node))
}

/// `generate_meander_path(graph, start, end, rng)`
fn generate_meander_path(graph: &mut Graph, start: usize, end: usize, rng: &mut impl Iterator<Item = f64>) -> Result<Vec<Point>> {
    let path = graph.shortest_path(start, end).ok_or_else(|| Error::Other("meander: no path between start and end".into()))?;
    let path_edges: Vec<(usize, usize)> = path.windows(2).map(|w| (w[0], w[1])).collect();
    for &(a, b) in &path_edges {
        graph.remove_edge(a, b);
    }
    let mut graph_nodes = graph.alive.clone();
    for &n in &path {
        graph_nodes[n] = false;
    }

    let mut edges_to_consider = path_edges.clone();
    let mut meander_path = path_edges;
    while !edges_to_consider.is_empty() {
        while let Some(edge) = poprandom(&mut edges_to_consider, rng) {
            let new = replace_edge(&mut meander_path, edge, graph, &mut graph_nodes)?;
            edges_to_consider.extend(new);
        }

        let mut edge_pairs: Vec<((usize, usize), (usize, usize))> = meander_path.windows(2).map(|w| (w[0], w[1])).collect();
        while let Some((edge1, edge2)) = poprandom(&mut edge_pairs, rng) {
            let new = replace_edge_pair(&mut meander_path, edge1, edge2, graph, &mut graph_nodes)?;
            if !new.is_empty() {
                edges_to_consider.extend(new);
                break;
            }
        }
    }

    // path_to_points
    let mut points: Vec<Point> = meander_path.iter().map(|&(s, _)| graph.point(s)).collect();
    if let Some(&(_, e)) = meander_path.last() {
        points.push(graph.point(e));
    }
    Ok(points)
}

fn splice(path: &mut Vec<(usize, usize)>, edge: (usize, usize), remove: usize, new_path: &[(usize, usize)]) -> Result<()> {
    let i = path.iter().position(|&e| e == edge).ok_or_else(|| Error::Other("meander: edge not on path".into()))?;
    path.splice(i..i + remove, new_path.iter().copied());
    Ok(())
}

/// `replace_edge(path, edge, graph, graph_nodes)`
fn replace_edge(path: &mut Vec<(usize, usize)>, edge: (usize, usize), graph: &mut Graph, graph_nodes: &mut [bool]) -> Result<Vec<(usize, usize)>> {
    let Some(new_path) = graph.first_simple_edge_path(graph_nodes, edge.0, edge.1, 7, 1) else {
        return Ok(Vec::new());
    };
    splice(path, edge, 1, &new_path)?;
    for &(a, b) in &new_path {
        graph.remove_edge(a, b);
        graph_nodes[a] = false;
    }
    Ok(new_path)
}

/// `replace_edge_pair(path, edge1, edge2, graph, graph_nodes)`
fn replace_edge_pair(
    path: &mut Vec<(usize, usize)>,
    edge1: (usize, usize),
    edge2: (usize, usize),
    graph: &mut Graph,
    graph_nodes: &mut [bool],
) -> Result<Vec<(usize, usize)>> {
    let Some(new_path) = graph.first_simple_edge_path(graph_nodes, edge1.0, edge2.1, 10, 2) else {
        return Ok(Vec::new());
    };
    splice(path, edge1, 2, &new_path)?;
    for &(a, b) in &new_path {
        graph.remove_edge(a, b);
        graph_nodes[a] = false;
    }
    Ok(new_path)
}

/// `post_process(points, shape, original_shape, fill)`
fn post_process(points: Vec<Point>, original_shape: &Geometry, p: &MeanderParams) -> Result<Vec<Point>> {
    let smoothed_points = smooth_path(&points, p.smoothness, 5)?;

    let mut stitches = if p.zigzag_spacing > 0.0 {
        let mut s = even_running_stitch(&smoothed_points, &[p.zigzag_spacing / 2.0], p.running_stitch_tolerance)?;
        zigzag_stitch(&mut s, p.zigzag_width);
        s
    } else {
        smoothed_points
    };

    if p.clip {
        // the stitch path may have self intersections, so the distance to the
        // start of a segment is not checked
        stitches = clamp_path_to_polygon(&stitches, original_shape, p.running_stitch_length, false)?;
    }

    if p.clip || p.zigzag_spacing == 0.0 {
        stitches = even_running_stitch(&stitches, &[p.running_stitch_length], p.running_stitch_tolerance)?;
    }

    // `if fill.bean_stitch_repeats:` is true for any non-empty list
    if !p.bean_stitch_repeats.is_empty() {
        stitches = bean_stitch(&stitches, p.bean_stitch_repeats);
    }

    for i in 1..p.repeats.max(1) {
        if i % 2 == 1 {
            // reverse every other pass
            let rev: Vec<Point> = stitches.iter().rev().copied().collect();
            stitches.extend(rev);
        } else {
            let copy = stitches.clone();
            stitches.extend(copy);
        }
    }
    Ok(stitches)
}

/// The module's own `zigzag_stitch(stitches, zigzag_spacing, stroke_width)`:
/// move every stitch but the last alternately left and right of the segment
/// that starts at it.
fn zigzag_stitch(stitches: &mut [Point], stroke_width: f64) {
    let offset1 = stroke_width / 2.0;
    let offset2 = stroke_width / 2.0;
    for i in 0..stitches.len().saturating_sub(1) {
        let start = stitches[i];
        let end = stitches[i + 1];
        // a zero-length stitch would divide by zero; Ink/Stitch skips it
        if (end - start).length() == 0.0 {
            continue;
        }
        let segment_direction = (end - start).unit_py();
        let zigzag_direction = segment_direction.rotate_left();
        if i % 2 == 1 {
            stitches[i] = stitches[i] + zigzag_direction * -offset1;
        } else {
            stitches[i] = stitches[i] + zigzag_direction * offset2;
        }
    }
}
