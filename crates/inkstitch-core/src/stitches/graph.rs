//! A small undirected multigraph with the iteration-order semantics of
//! networkx 3.x `MultiGraph` (insertion-ordered dicts of dicts of dicts),
//! plus the few networkx algorithms the fills use (`copy`, `compose`,
//! `bidirectional_dijkstra`, `bidirectional_shortest_path`, `is_connected`).
//!
//! The tatami fill's result depends on the order in which networkx visits
//! nodes, neighbours and parallel edges, so this mirrors networkx exactly:
//! nodes keep insertion order, each node's neighbours keep the order in which
//! they were first connected (removing the last edge between two nodes
//! forgets the neighbour), and the parallel edges between a pair share one
//! insertion-ordered key list. Nodes are points, identified by their exact
//! coordinates like Python tuples.

use crate::geom::Point;
use crate::utils::py_set::{py_hash_float_tuple2, py_set_order};
use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap};

pub type NodeId = u32;

/// The kind of an edge key (the part before any `-suffix`).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Segment,
    Outline,
    Extra,
    Initial,
    Travel,
    Collapsed,
}

/// A networkx edge key as used by the tatami fill.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    /// `"segment"`, `"outline"`, …
    Named(Kind),
    /// `f"{kind}-{n}"` (edges duplicated by `graph_make_valid`).
    Dup(Kind, u32),
    /// `f"{kind}-start{i}"`.
    Start(Kind, u32),
    /// An integer key assigned by networkx (`new_edge_key`).
    Int(u32),
}

impl Key {
    pub fn kind(self) -> Option<Kind> {
        match self {
            Key::Named(k) | Key::Dup(k, _) | Key::Start(k, _) => Some(k),
            Key::Int(_) => None,
        }
    }
    /// `key.startswith(("outline", "extra", "initial"))`
    pub fn is_outline(self) -> bool {
        matches!(self.kind(), Some(Kind::Outline | Kind::Extra | Kind::Initial))
    }
    /// `key.startswith("segment")`
    pub fn is_segment(self) -> bool {
        self.kind() == Some(Kind::Segment)
    }
}

/// Attribute dicts: `update` merges like Python's `dict.update`.
pub trait Attrs: Clone + Default {
    fn update(&mut self, other: &Self);
}

/// No attributes.
impl Attrs for () {
    fn update(&mut self, _: &Self) {}
}

#[inline]
fn point_key(p: Point) -> (u64, u64) {
    // Python: 0.0 == -0.0 (and they hash alike)
    ((p.x + 0.0).to_bits(), (p.y + 0.0).to_bits())
}

#[derive(Clone, Debug)]
pub struct MultiGraph<N: Attrs, E: Attrs> {
    points: Vec<Point>,
    node_data: Vec<N>,
    index: HashMap<(u64, u64), NodeId>,
    /// per node: (neighbour, keydict index), insertion-ordered
    adj: Vec<Vec<(NodeId, u32)>>,
    /// shared keydicts: (key, data), insertion-ordered
    kds: Vec<Vec<(Key, E)>>,
}

impl<N: Attrs, E: Attrs> Default for MultiGraph<N, E> {
    fn default() -> Self {
        MultiGraph { points: Vec::new(), node_data: Vec::new(), index: HashMap::new(), adj: Vec::new(), kds: Vec::new() }
    }
}

impl<N: Attrs, E: Attrs> MultiGraph<N, E> {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn node_count(&self) -> usize {
        self.points.len()
    }

    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }

    /// `networkx.is_empty`: no edges.
    pub fn has_no_edges(&self) -> bool {
        self.adj.iter().all(|a| a.is_empty())
    }

    pub fn point(&self, n: NodeId) -> Point {
        self.points[n as usize]
    }

    pub fn points(&self) -> &[Point] {
        &self.points
    }

    pub fn data(&self, n: NodeId) -> &N {
        &self.node_data[n as usize]
    }

    pub fn data_mut(&mut self, n: NodeId) -> &mut N {
        &mut self.node_data[n as usize]
    }

    pub fn node_id(&self, p: Point) -> Option<NodeId> {
        self.index.get(&point_key(p)).copied()
    }

    pub fn nodes(&self) -> impl Iterator<Item = NodeId> {
        0..self.points.len() as NodeId
    }

    /// `add_node(p, **data)`: adds the node or updates its attributes.
    pub fn add_node(&mut self, p: Point, data: &N) -> NodeId {
        let id = self.ensure_node(p);
        self.node_data[id as usize].update(data);
        id
    }

    fn ensure_node(&mut self, p: Point) -> NodeId {
        if let Some(&id) = self.index.get(&point_key(p)) {
            return id;
        }
        let id = self.points.len() as NodeId;
        self.points.push(p);
        self.node_data.push(N::default());
        self.adj.push(Vec::new());
        self.index.insert(point_key(p), id);
        id
    }

    fn kd_index(&self, u: NodeId, v: NodeId) -> Option<u32> {
        self.adj[u as usize].iter().find(|(n, _)| *n == v).map(|&(_, k)| k)
    }

    /// The parallel edges between two nodes (`G[u][v]`), in key order.
    pub fn keydict(&self, u: NodeId, v: NodeId) -> Option<&[(Key, E)]> {
        self.kd_index(u, v).map(|k| self.kds[k as usize].as_slice())
    }

    pub fn edge_data(&self, u: NodeId, v: NodeId, key: Key) -> Option<&E> {
        self.keydict(u, v)?.iter().find(|(k, _)| *k == key).map(|(_, d)| d)
    }

    pub fn edge_data_mut(&mut self, u: NodeId, v: NodeId, key: Key) -> Option<&mut E> {
        let k = self.kd_index(u, v)?;
        self.kds[k as usize].iter_mut().find(|(kk, _)| *kk == key).map(|(_, d)| d)
    }

    /// `add_edge(u, v, key=key, **data)` by point; nodes are created as needed.
    pub fn add_edge(&mut self, u: Point, v: Point, key: Key, data: &E) -> (NodeId, NodeId) {
        let a = self.ensure_node(u);
        let b = self.ensure_node(v);
        self.add_edge_ids(a, b, key, data);
        (a, b)
    }

    pub fn add_edge_ids(&mut self, u: NodeId, v: NodeId, key: Key, data: &E) {
        if let Some(k) = self.kd_index(u, v) {
            let kd = &mut self.kds[k as usize];
            if let Some((_, d)) = kd.iter_mut().find(|(kk, _)| *kk == key) {
                d.update(data);
            } else {
                let mut d = E::default();
                d.update(data);
                kd.push((key, d));
            }
        } else {
            let mut d = E::default();
            d.update(data);
            let k = self.kds.len() as u32;
            self.kds.push(vec![(key, d)]);
            self.adj[u as usize].push((v, k));
            if u != v {
                self.adj[v as usize].push((u, k));
            }
        }
    }

    /// networkx `new_edge_key`: the first unused integer from `len(keydict)`.
    pub fn new_edge_key(&self, u: NodeId, v: NodeId) -> Key {
        match self.keydict(u, v) {
            None => Key::Int(0),
            Some(kd) => {
                let mut n = kd.len() as u32;
                while kd.iter().any(|(k, _)| *k == Key::Int(n)) {
                    n += 1;
                }
                Key::Int(n)
            }
        }
    }

    /// `remove_edge(u, v, key)`; false if there is no such edge.
    pub fn remove_edge(&mut self, u: NodeId, v: NodeId, key: Key) -> bool {
        let Some(k) = self.kd_index(u, v) else {
            return false;
        };
        let kd = &mut self.kds[k as usize];
        let Some(pos) = kd.iter().position(|(kk, _)| *kk == key) else {
            return false;
        };
        kd.remove(pos);
        if kd.is_empty() {
            self.adj[u as usize].retain(|(n, _)| *n != v);
            if u != v {
                self.adj[v as usize].retain(|(n, _)| *n != u);
            }
        }
        true
    }

    pub fn has_edge(&self, u: NodeId, v: NodeId) -> bool {
        self.kd_index(u, v).is_some()
    }

    pub fn has_edge_key(&self, u: NodeId, v: NodeId, key: Key) -> bool {
        self.edge_data(u, v, key).is_some()
    }

    /// `G.degree(n)` (self-loops count twice).
    pub fn degree(&self, n: NodeId) -> usize {
        self.adj[n as usize]
            .iter()
            .map(|&(m, k)| {
                let l = self.kds[k as usize].len();
                if m == n {
                    2 * l
                } else {
                    l
                }
            })
            .sum()
    }

    /// Neighbours of a node in networkx order (`G[n]`).
    pub fn neighbors(&self, n: NodeId) -> impl Iterator<Item = (NodeId, &[(Key, E)])> + '_ {
        self.adj[n as usize].iter().map(move |&(m, k)| (m, self.kds[k as usize].as_slice()))
    }

    /// `G.edges(n, keys=True)`: (neighbour, key) in networkx order.
    pub fn edges_of(&self, n: NodeId) -> Vec<(NodeId, Key)> {
        let mut out = Vec::new();
        for &(m, k) in &self.adj[n as usize] {
            for (key, _) in &self.kds[k as usize] {
                out.push((m, *key));
            }
        }
        out
    }

    /// `G.edges(keys=True, data=True)` in networkx order.
    pub fn edges(&self) -> Vec<(NodeId, NodeId, Key, &E)> {
        let mut seen = vec![false; self.points.len()];
        let mut out = Vec::new();
        for u in 0..self.points.len() {
            for &(v, k) in &self.adj[u] {
                if !seen[v as usize] {
                    for (key, d) in &self.kds[k as usize] {
                        out.push((u as NodeId, v, *key, d));
                    }
                }
            }
            seen[u] = true;
        }
        out
    }

    /// `G.copy()`: note that networkx's copy re-adds every edge from both
    /// ends, which can change the order of a node's neighbours.
    pub fn copy(&self) -> Self {
        let mut g = Self::new();
        for (p, d) in self.points.iter().zip(&self.node_data) {
            g.add_node(*p, d);
        }
        for u in 0..self.points.len() {
            for &(v, k) in &self.adj[u] {
                for (key, d) in &self.kds[k as usize] {
                    g.add_edge_ids(u as NodeId, v, *key, d);
                }
            }
        }
        g
    }

    /// `networkx.connected_components(G)`: the nodes of each component in
    /// the order the search meets them (networkx's own components are sets;
    /// [`Self::subgraph_copy`] works out the order those iterate in).
    pub fn connected_components(&self) -> Vec<Vec<NodeId>> {
        let mut seen = vec![false; self.points.len()];
        let mut out = Vec::new();
        for start in self.nodes() {
            if seen[start as usize] {
                continue;
            }
            seen[start as usize] = true;
            let mut component = vec![start];
            let mut next = 0;
            while let Some(&u) = component.get(next) {
                next += 1;
                for &(v, _) in &self.adj[u as usize] {
                    if !seen[v as usize] {
                        seen[v as usize] = true;
                        component.push(v);
                    }
                }
            }
            out.push(component);
        }
        out
    }

    /// `G.subgraph(component).copy()` for a component of
    /// [`Self::connected_components`]. networkx walks a small subgraph's nodes
    /// in the iteration order of its node set, a large one's in `G`'s order.
    pub fn subgraph_copy(&self, component: &[NodeId]) -> Self {
        let order: Vec<NodeId> = if 2 * component.len() < self.node_count() {
            // set(iter(set)): the component's set, copied into the node filter's
            let hash = |n: &NodeId| py_hash_float_tuple2(self.point(*n).x, self.point(*n).y);
            let mut nodes = component.to_vec();
            for _ in 0..2 {
                let hashes: Vec<u64> = nodes.iter().map(hash).collect();
                nodes = py_set_order(&hashes).into_iter().map(|i| nodes[i]).collect();
            }
            nodes
        } else {
            let mut nodes = component.to_vec();
            nodes.sort_unstable();
            nodes
        };
        let mut g = Self::new();
        for &n in &order {
            g.add_node(self.point(n), self.data(n));
        }
        for &u in &order {
            for &(v, k) in &self.adj[u as usize] {
                for (key, d) in &self.kds[k as usize] {
                    g.add_edge(self.point(u), self.point(v), *key, d);
                }
            }
        }
        g
    }

    /// `networkx.compose(G, H)`.
    pub fn compose(&self, h: &Self) -> Self {
        let mut r = Self::new();
        for (p, d) in self.points.iter().zip(&self.node_data) {
            r.add_node(*p, d);
        }
        for (p, d) in h.points.iter().zip(&h.node_data) {
            r.add_node(*p, d);
        }
        for (u, v, key, d) in self.edges() {
            r.add_edge(self.point(u), self.point(v), key, d);
        }
        for (u, v, key, d) in h.edges() {
            r.add_edge(h.point(u), h.point(v), key, d);
        }
        r
    }

    /// `networkx.is_connected` (false for an empty graph, which networkx
    /// rejects with an exception).
    pub fn is_connected(&self) -> bool {
        let n = self.points.len();
        if n == 0 {
            return false;
        }
        let mut seen = vec![false; n];
        let mut stack = vec![0 as NodeId];
        seen[0] = true;
        let mut count = 1;
        while let Some(u) = stack.pop() {
            for &(v, _) in &self.adj[u as usize] {
                if !seen[v as usize] {
                    seen[v as usize] = true;
                    count += 1;
                    stack.push(v);
                }
            }
        }
        count == n
    }

    /// `networkx.bidirectional_dijkstra(G, source, target, weight)` path, with
    /// the multigraph weight `min(weight(d) for d in G[u][v].values())`.
    /// `None` means `NetworkXNoPath`.
    pub fn bidirectional_dijkstra(&self, source: NodeId, target: NodeId, weight: impl Fn(&E) -> f64) -> Option<Vec<NodeId>> {
        if source == target {
            return Some(vec![source]);
        }
        let n = self.points.len();
        let mut dists: [Vec<Option<f64>>; 2] = [vec![None; n], vec![None; n]];
        let mut preds: [Vec<Option<NodeId>>; 2] = [vec![None; n], vec![None; n]];
        let mut seen: [Vec<Option<f64>>; 2] = [vec![None; n], vec![None; n]];
        seen[0][source as usize] = Some(0.0);
        seen[1][target as usize] = Some(0.0);
        let mut fringe: [BinaryHeap<HeapItem>; 2] = [BinaryHeap::new(), BinaryHeap::new()];
        let mut c: u64 = 0;
        fringe[0].push(HeapItem { dist: 0.0, count: c, node: source });
        c += 1;
        fringe[1].push(HeapItem { dist: 0.0, count: c, node: target });
        c += 1;
        let mut finaldist: Option<f64> = None;
        let mut meetnode: Option<NodeId> = None;
        let mut direction = 1usize;
        while !fringe[0].is_empty() && !fringe[1].is_empty() {
            direction = 1 - direction;
            let Some(HeapItem { dist, node: v, .. }) = fringe[direction].pop() else {
                break;
            };
            if dists[direction][v as usize].is_some() {
                continue;
            }
            dists[direction][v as usize] = Some(dist);
            if dists[1 - direction][v as usize].is_some() {
                let meet = meetnode?;
                let mut path = Vec::new();
                // path(meetnode, 0)
                let mut cur = Some(meet);
                while let Some(x) = cur {
                    path.push(x);
                    cur = if x == source { None } else { preds[0][x as usize] };
                }
                path.reverse();
                // path(preds[1][meetnode], 1)
                let mut cur = if meet == target { None } else { preds[1][meet as usize] };
                while let Some(x) = cur {
                    path.push(x);
                    cur = if x == target { None } else { preds[1][x as usize] };
                }
                return Some(path);
            }
            for &(w, k) in &self.adj[v as usize] {
                let cost = self.kds[k as usize].iter().map(|(_, d)| weight(d)).fold(f64::INFINITY, f64::min);
                let vw_length = dist + cost;
                if dists[direction][w as usize].is_some() {
                    continue;
                }
                let better = match seen[direction][w as usize] {
                    None => true,
                    Some(s) => vw_length < s,
                };
                if better {
                    seen[direction][w as usize] = Some(vw_length);
                    fringe[direction].push(HeapItem { dist: vw_length, count: c, node: w });
                    c += 1;
                    preds[direction][w as usize] = Some(v);
                    if let Some(s) = seen[1 - direction][w as usize] {
                        let finaldist_w = vw_length + s;
                        if finaldist.is_none_or(|f| f > finaldist_w) {
                            finaldist = Some(finaldist_w);
                            meetnode = Some(w);
                        }
                    }
                }
            }
        }
        None
    }

    /// `networkx.bidirectional_shortest_path(G, source, target)` (unweighted).
    pub fn bidirectional_shortest_path(&self, source: NodeId, target: NodeId) -> Option<Vec<NodeId>> {
        // _bidirectional_pred_succ
        let n = self.points.len();
        if source == target {
            return Some(vec![source]);
        }
        let mut pred: Vec<Option<Option<NodeId>>> = vec![None; n];
        let mut succ: Vec<Option<Option<NodeId>>> = vec![None; n];
        pred[source as usize] = Some(None);
        succ[target as usize] = Some(None);
        let mut forward_fringe = vec![source];
        let mut reverse_fringe = vec![target];
        let mut meet: Option<NodeId> = None;
        'outer: while !forward_fringe.is_empty() && !reverse_fringe.is_empty() {
            if forward_fringe.len() <= reverse_fringe.len() {
                let this_level = std::mem::take(&mut forward_fringe);
                for v in this_level {
                    for &(w, _) in &self.adj[v as usize] {
                        if pred[w as usize].is_none() {
                            forward_fringe.push(w);
                            pred[w as usize] = Some(Some(v));
                        }
                        if succ[w as usize].is_some() {
                            meet = Some(w);
                            break 'outer;
                        }
                    }
                }
            } else {
                let this_level = std::mem::take(&mut reverse_fringe);
                for v in this_level {
                    for &(w, _) in &self.adj[v as usize] {
                        if succ[w as usize].is_none() {
                            succ[w as usize] = Some(Some(v));
                            reverse_fringe.push(w);
                        }
                        if pred[w as usize].is_some() {
                            meet = Some(w);
                            break 'outer;
                        }
                    }
                }
            }
        }
        let w = meet?;
        let mut path = Vec::new();
        let mut cur = Some(w);
        while let Some(x) = cur {
            path.push(x);
            cur = pred[x as usize].flatten();
        }
        path.reverse();
        let mut cur = succ[w as usize].flatten();
        while let Some(x) = cur {
            path.push(x);
            cur = succ[x as usize].flatten();
        }
        Some(path)
    }
}

#[derive(Copy, Clone, Debug)]
struct HeapItem {
    dist: f64,
    count: u64,
    node: NodeId,
}

impl PartialEq for HeapItem {
    fn eq(&self, o: &Self) -> bool {
        self.cmp(o) == Ordering::Equal
    }
}
impl Eq for HeapItem {}
impl PartialOrd for HeapItem {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for HeapItem {
    // BinaryHeap is a max-heap; reverse to pop the smallest (dist, count) like heapq.
    fn cmp(&self, o: &Self) -> Ordering {
        o.dist.total_cmp(&self.dist).then_with(|| o.count.cmp(&self.count))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Default, Debug)]
    struct W(Option<f64>);
    impl Attrs for W {
        fn update(&mut self, o: &Self) {
            if o.0.is_some() {
                self.0 = o.0;
            }
        }
    }
    #[derive(Clone, Default, Debug)]
    struct NoData;
    impl Attrs for NoData {
        fn update(&mut self, _: &Self) {}
    }

    fn p(x: f64) -> Point {
        Point::new(x, 0.0)
    }

    #[test]
    fn copy_reorders_neighbours_like_networkx() {
        // G: add_edge(1,2), add_edge(0,1) with nodes added in order 1,2,0.
        let mut g: MultiGraph<NoData, W> = MultiGraph::new();
        g.add_edge(p(1.0), p(2.0), Key::Named(Kind::Segment), &W(None));
        g.add_edge(p(0.0), p(1.0), Key::Named(Kind::Segment), &W(None));
        // in G, node 1's neighbours are [2, 0]
        let n1 = g.node_id(p(1.0)).unwrap();
        assert_eq!(g.edges_of(n1).iter().map(|e| g.point(e.0).x).collect::<Vec<_>>(), vec![2.0, 0.0]);
        let c = g.copy();
        let n1 = c.node_id(p(1.0)).unwrap();
        assert_eq!(c.edges_of(n1).iter().map(|e| c.point(e.0).x).collect::<Vec<_>>(), vec![2.0, 0.0]);
        // node 0 (added last): its only neighbour is 1
        let n0 = c.node_id(p(0.0)).unwrap();
        assert_eq!(c.degree(n0), 1);
    }

    #[test]
    fn dijkstra_prefers_lighter_parallel_edge() {
        let mut g: MultiGraph<NoData, W> = MultiGraph::new();
        g.add_edge(p(0.0), p(1.0), Key::Named(Kind::Outline), &W(Some(5.0)));
        g.add_edge(p(0.0), p(1.0), Key::Named(Kind::Travel), &W(Some(1.0)));
        g.add_edge(p(1.0), p(2.0), Key::Named(Kind::Outline), &W(Some(1.0)));
        g.add_edge(p(0.0), p(2.0), Key::Named(Kind::Outline), &W(Some(3.0)));
        let path = g.bidirectional_dijkstra(0, 2, |w| w.0.unwrap_or(1.0)).unwrap();
        assert_eq!(path, vec![0, 1, 2]);
        assert_eq!(g.bidirectional_shortest_path(0, 2).unwrap(), vec![0, 2]);
    }
}
