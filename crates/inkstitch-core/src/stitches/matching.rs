//! Maximum weight matching for `networkx.eulerize` (placeholder: exact only
//! for a single candidate pair; see `max_weight_matching`).

use super::graph::NodeId;

/// `networkx.max_weight_matching(Gp)` for the complete graph given as
/// `(u, v, weight)` edges, returned as `(u, v)` pairs.
///
/// TODO: port networkx's blossom algorithm. With two odd nodes (the common
/// case) the answer is the single edge; otherwise this falls back to a greedy
/// matching by descending weight, which may differ from networkx.
pub fn max_weight_matching(edges: &[(NodeId, NodeId, i64)]) -> Vec<(NodeId, NodeId)> {
    let mut sorted: Vec<&(NodeId, NodeId, i64)> = edges.iter().collect();
    sorted.sort_by_key(|e| std::cmp::Reverse(e.2));
    let mut used = std::collections::HashSet::new();
    let mut out = Vec::new();
    for &&(u, v, _) in &sorted {
        if !used.contains(&u) && !used.contains(&v) {
            used.insert(u);
            used.insert(v);
            out.push((u, v));
        }
    }
    out
}
