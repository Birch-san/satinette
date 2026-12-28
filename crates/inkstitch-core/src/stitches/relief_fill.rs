//! Relief fill (ours): rows that wrap round a form, from a depth image.
//!
//! The image (brighter = nearer) is read under the shape and smoothed. Its
//! downhill direction is the way a row should *not* run: rows follow lines of
//! equal height, round a dome's top or along a limb. Lines of equal height
//! themselves bunch up where the surface turns away, so rows are instead the
//! level lines of a field `phi` whose slope matches the downhill direction at
//! a steady rate (least squares on a grid: `grad phi ≈ n`, `|n| = 1`), which
//! keeps them close to evenly spaced. Rows that close on themselves round a
//! top are opened by a short cut to the outline, so that every row starts and
//! ends on an edge; the rows are then sewn and joined as circular fill's are.

use super::circular_fill::route_rows;
use crate::design::RasterImage;
use crate::error::Result;
use crate::geom::{Point, PIXELS_PER_MM};
use crate::kernel::{self, Geom, Geometry, GeometryTypes};
use crate::plan::Stitch;
use std::collections::HashMap;

#[derive(Clone, Debug)]
pub struct ReliefParams {
    pub row_spacing: f64,
    pub stitch_length: f64,
    pub staggers: f64,
    pub running_stitch_length: f64,
    pub running_stitch_tolerance: f64,
    /// Smoothing of the depth image (Gaussian sigma), in pixels.
    pub smoothing: f64,
    /// Smooth only across small differences in depth (a bilateral filter),
    /// so steps in depth (a limb in front of the body) stay sharp.
    pub keep_edges: bool,
    pub skip_last: bool,
    pub starting_point: Option<Point>,
    pub ending_point: Option<Point>,
    pub underpath: bool,
}

/// What a relief fill made, besides its stitches.
#[derive(Clone, Debug, Default)]
pub struct ReliefInfo {
    pub rows: usize,
    /// Cuts made to open rows that close round a top.
    pub cuts: usize,
    /// Stacks of rings round a top sewn as a spiral.
    pub spirals: usize,
    /// Typical row spacing (5th and 95th percentile), in pixels.
    pub spacing: (f64, f64),
    /// Share of the shape the image covered.
    pub covered: f64,
    /// Share of the shape where the depth was left out (under objects on
    /// top) and filled in from around.
    pub ignored: f64,
    /// Short rows added where the rows fan apart.
    pub short_rows: usize,
}

/// The grid the field is solved on.
struct Grid {
    nx: usize,
    ny: usize,
    x0: f64,
    y0: f64,
    cell: f64,
}

impl Grid {
    fn at(&self, i: usize, j: usize) -> Point {
        Point::new(self.x0 + i as f64 * self.cell, self.y0 + j as f64 * self.cell)
    }
    fn idx(&self, i: usize, j: usize) -> usize {
        j * self.nx + i
    }
}

/// Brightness (0..1) of the image at a document point, bilinear between pixel centres.
fn sample(img: &RasterImage, inv: &crate::geom::Affine, p: Point) -> Option<f64> {
    let q = inv.apply(p);
    let (fx, fy) = (q.x - 0.5, q.y - 0.5);
    let (i0, j0) = (fx.floor() as i64, fy.floor() as i64);
    let (tx, ty) = (fx - i0 as f64, fy - j0 as f64);
    let lum = |i: i64, j: i64| {
        let i = i.clamp(0, img.width as i64 - 1);
        let j = j.clamp(0, img.height as i64 - 1);
        img.pixel(i, j).map(|c| (c[0] as f64 + c[1] as f64 + c[2] as f64) / (3.0 * 255.0))
    };
    if q.x < 0.0 || q.y < 0.0 || q.x > img.width as f64 || q.y > img.height as f64 {
        return None;
    }
    let (a, b, c, d) = (lum(i0, j0)?, lum(i0 + 1, j0)?, lum(i0, j0 + 1)?, lum(i0 + 1, j0 + 1)?);
    Some((a * (1.0 - tx) + b * tx) * (1.0 - ty) + (c * (1.0 - tx) + d * tx) * ty)
}

/// Gaussian smoothing of `v` over the cells where `w` > 0 (normalised, so
/// nothing outside the shape bleeds in). Separable.
fn smooth(g: &Grid, v: &[f64], w: &[f64], sigma: f64) -> Vec<f64> {
    if sigma < 0.3 {
        return v.to_vec();
    }
    let r = (3.0 * sigma).ceil() as i64;
    let k: Vec<f64> = (-r..=r).map(|d| (-(d * d) as f64 / (2.0 * sigma * sigma)).exp()).collect();
    let pass = |src: &[f64], wt: &[f64], horizontal: bool| -> (Vec<f64>, Vec<f64>) {
        let mut out = vec![0.0; src.len()];
        let mut ow = vec![0.0; src.len()];
        for j in 0..g.ny {
            for i in 0..g.nx {
                let (mut s, mut sw) = (0.0, 0.0);
                for (n, kv) in k.iter().enumerate() {
                    let d = n as i64 - r;
                    let (ii, jj) = if horizontal { (i as i64 + d, j as i64) } else { (i as i64, j as i64 + d) };
                    if ii < 0 || jj < 0 || ii >= g.nx as i64 || jj >= g.ny as i64 {
                        continue;
                    }
                    let c = g.idx(ii as usize, jj as usize);
                    s += kv * wt[c] * src[c];
                    sw += kv * wt[c];
                }
                let c = g.idx(i, j);
                out[c] = if sw > 0.0 { s / sw } else { 0.0 };
                ow[c] = sw;
            }
        }
        (out, ow)
    };
    let (a, aw) = pass(v, w, true);
    let aw: Vec<f64> = aw.iter().map(|x| if *x > 1e-9 { 1.0 } else { 0.0 }).collect();
    let (b, _) = pass(&a, &aw, false);
    b
}

/// Fill the cells marked `todo` in from the cells around them that have a
/// value (`w` > 0 and not `todo`): each takes the mean of its neighbours
/// (a harmonic fill, the smoothest surface across the gap that meets the
/// depth all round it). Cells no known value reaches keep theirs.
fn fill_in(g: &Grid, h: &mut [f64], w: &[f64], todo: &[bool]) {
    let n = h.len();
    let neighbours = |k: usize| {
        let (i, j) = (k % g.nx, k / g.nx);
        let mut out = [usize::MAX; 4];
        if i > 0 {
            out[0] = k - 1;
        }
        if i + 1 < g.nx {
            out[1] = k + 1;
        }
        if j > 0 {
            out[2] = k - g.nx;
        }
        if j + 1 < g.ny {
            out[3] = k + g.nx;
        }
        out
    };
    // a first guess, peeling the gaps from their edges inwards
    let mut known: Vec<bool> = (0..n).map(|k| w[k] > 0.0 && !todo[k]).collect();
    let mut left: Vec<usize> = (0..n).filter(|&k| todo[k] && w[k] > 0.0).collect();
    while !left.is_empty() {
        let mut next = Vec::new();
        let mut set = Vec::new();
        for &k in &left {
            let (mut s, mut c) = (0.0, 0);
            for m in neighbours(k) {
                if m != usize::MAX && known[m] {
                    s += h[m];
                    c += 1;
                }
            }
            if c > 0 {
                set.push((k, s / c as f64));
            } else {
                next.push(k);
            }
        }
        if set.is_empty() {
            break;
        }
        for (k, v) in set {
            h[k] = v;
            known[k] = true;
        }
        left = next;
    }
    // then relax to the mean of the neighbours (over-relaxed Gauss–Seidel)
    let cells: Vec<usize> = (0..n).filter(|&k| todo[k] && known[k]).collect();
    for _ in 0..2000 {
        let mut change: f64 = 0.0;
        for &k in &cells {
            let (mut s, mut c) = (0.0, 0);
            for m in neighbours(k) {
                if m != usize::MAX && known[m] {
                    s += h[m];
                    c += 1;
                }
            }
            if c > 0 {
                let v = h[k] + 1.8 * (s / c as f64 - h[k]);
                change = change.max((v - h[k]).abs());
                h[k] = v;
            }
        }
        if change < 1e-6 {
            break;
        }
    }
}

/// Edge-preserving smoothing (a bilateral filter, on a bilateral grid): as
/// [`smooth`], over the cells where `w` > 0, but each cell's neighbours count
/// less the more their depth differs from its own (Gaussian, `sigma_r`), so
/// the pile's ripples are smoothed while steps in depth stay sharp.
fn smooth_keeping_edges(g: &Grid, v: &[f64], w: &[f64], sigma: f64, sigma_r: f64) -> Vec<f64> {
    if sigma < 0.3 || !(sigma_r > 0.0) {
        return v.to_vec();
    }
    let (lo, hi) = v.iter().zip(w).filter(|(_, &w)| w > 0.0).fold((f64::MAX, f64::MIN), |a, (&x, _)| (a.0.min(x), a.1.max(x)));
    if !(lo < hi) {
        return v.to_vec();
    }
    // the grid: one cell per sigma across, per sigma_r in depth, with a margin of two for the blur
    let sigma_r = sigma_r.max((hi - lo) / 400.0);
    let (gx, gy, gz) = ((g.nx as f64 / sigma).ceil() as usize + 5, (g.ny as f64 / sigma).ceil() as usize + 5, ((hi - lo) / sigma_r).ceil() as usize + 5);
    let at = |x: usize, y: usize, z: usize| (z * gy + y) * gx + x;
    let mut num = vec![0.0; gx * gy * gz];
    let mut den = vec![0.0; gx * gy * gz];
    let coords = |k: usize| {
        let (i, j) = (k % g.nx, k / g.nx);
        (i as f64 / sigma + 2.0, j as f64 / sigma + 2.0, (v[k] - lo) / sigma_r + 2.0)
    };
    // trilinear weights round a point of the grid
    let corners = |x: f64, y: f64, z: f64| {
        let (x0, y0, z0) = (x.floor(), y.floor(), z.floor());
        let (fx, fy, fz) = (x - x0, y - y0, z - z0);
        let mut out = [(0usize, 0.0f64); 8];
        for c in 0..8 {
            let (dx, dy, dz) = (c & 1, (c >> 1) & 1, (c >> 2) & 1);
            let wt = (if dx == 1 { fx } else { 1.0 - fx }) * (if dy == 1 { fy } else { 1.0 - fy }) * (if dz == 1 { fz } else { 1.0 - fz });
            out[c] = (at(x0 as usize + dx, y0 as usize + dy, z0 as usize + dz), wt);
        }
        out
    };
    for k in 0..v.len() {
        if w[k] <= 0.0 {
            continue;
        }
        let (x, y, z) = coords(k);
        for (c, wt) in corners(x, y, z) {
            num[c] += wt * w[k] * v[k];
            den[c] += wt * w[k];
        }
    }
    // a Gaussian of one grid cell along each axis: [1 4 6 4 1] / 16
    let kernel = [1.0, 4.0, 6.0, 4.0, 1.0].map(|x| x / 16.0);
    let blur = |src: &[f64], axis: usize| -> Vec<f64> {
        let mut out = vec![0.0; src.len()];
        let (stride, len) = match axis {
            0 => (1, gx),
            1 => (gx, gy),
            _ => (gx * gy, gz),
        };
        for idx in 0..src.len() {
            let pos = (idx / stride) % len;
            let mut s = 0.0;
            for (t, kv) in kernel.iter().enumerate() {
                let p = pos as i64 + t as i64 - 2;
                if p >= 0 && (p as usize) < len {
                    s += kv * src[(idx as i64 + (t as i64 - 2) * stride as i64) as usize];
                }
            }
            out[idx] = s;
        }
        out
    };
    for axis in 0..3 {
        num = blur(&num, axis);
        den = blur(&den, axis);
    }
    (0..v.len())
        .map(|k| {
            if w[k] <= 0.0 {
                return 0.0;
            }
            let (x, y, z) = coords(k);
            let (mut n, mut d) = (0.0, 0.0);
            for (c, wt) in corners(x, y, z) {
                n += wt * num[c];
                d += wt * den[c];
            }
            if d > 1e-12 {
                n / d
            } else {
                v[k]
            }
        })
        .collect()
}

/// How far apart in depth two cells may be and still be smoothed together:
/// three times the spread of the ripples that plain smoothing over `sigma`
/// takes out (their median absolute size, so the few large differences at
/// real steps do not count). Measured at a fine scale (`sigma` at most 1 mm),
/// so the form itself, which a wide smoothing also takes out, is not counted
/// as ripple.
fn ripple_threshold(g: &Grid, v: &[f64], w: &[f64], sigma: f64) -> f64 {
    let plain = smooth(g, v, w, sigma);
    let mut d: Vec<f64> = (0..v.len()).filter(|&k| w[k] > 0.0).map(|k| (v[k] - plain[k]).abs()).collect();
    if d.is_empty() {
        return 0.0;
    }
    3.0 * 1.4826 * percentile(&mut d, 0.5)
}

/// Least squares: `phi[b] - phi[a] ≈ t` over the grid's edges inside the
/// domain (conjugate gradients, Jacobi-preconditioned).
fn solve(g: &Grid, inside: &[bool], tx: &[f64], ty: &[f64]) -> Vec<f64> {
    let n = g.nx * g.ny;
    let ex = |i: usize, j: usize| i + 1 < g.nx && inside[g.idx(i, j)] && inside[g.idx(i + 1, j)];
    let ey = |i: usize, j: usize| j + 1 < g.ny && inside[g.idx(i, j)] && inside[g.idx(i, j + 1)];
    let eps = 1e-6;
    let apply = |x: &[f64], out: &mut [f64]| {
        for v in out.iter_mut() {
            *v = 0.0;
        }
        for j in 0..g.ny {
            for i in 0..g.nx {
                let a = g.idx(i, j);
                if !inside[a] {
                    continue;
                }
                out[a] += eps * x[a];
                if ex(i, j) {
                    let b = g.idx(i + 1, j);
                    let f = x[b] - x[a];
                    out[b] += f;
                    out[a] -= f;
                }
                if ey(i, j) {
                    let b = g.idx(i, j + 1);
                    let f = x[b] - x[a];
                    out[b] += f;
                    out[a] -= f;
                }
            }
        }
    };
    let mut rhs = vec![0.0; n];
    let mut diag = vec![eps; n];
    for j in 0..g.ny {
        for i in 0..g.nx {
            let a = g.idx(i, j);
            if ex(i, j) {
                let b = g.idx(i + 1, j);
                rhs[b] += tx[a];
                rhs[a] -= tx[a];
                diag[a] += 1.0;
                diag[b] += 1.0;
            }
            if ey(i, j) {
                let b = g.idx(i, j + 1);
                rhs[b] += ty[a];
                rhs[a] -= ty[a];
                diag[a] += 1.0;
                diag[b] += 1.0;
            }
        }
    }
    let mut x = vec![0.0; n];
    let mut r = rhs.clone();
    let mut z: Vec<f64> = r.iter().zip(&diag).map(|(r, d)| r / d).collect();
    let mut p = z.clone();
    let mut rz: f64 = r.iter().zip(&z).map(|(a, b)| a * b).sum();
    let norm0: f64 = rhs.iter().map(|v| v * v).sum::<f64>().max(1e-30);
    let mut ap = vec![0.0; n];
    for _ in 0..6000 {
        apply(&p, &mut ap);
        let pap: f64 = p.iter().zip(&ap).map(|(a, b)| a * b).sum();
        if pap.abs() < 1e-30 {
            break;
        }
        let alpha = rz / pap;
        for k in 0..n {
            x[k] += alpha * p[k];
            r[k] -= alpha * ap[k];
        }
        let rr: f64 = r.iter().map(|v| v * v).sum();
        if rr < 1e-12 * norm0 {
            break;
        }
        for k in 0..n {
            z[k] = r[k] / diag[k];
        }
        let rz2: f64 = r.iter().zip(&z).map(|(a, b)| a * b).sum();
        let beta = rz2 / rz;
        rz = rz2;
        for k in 0..n {
            p[k] = z[k] + beta * p[k];
        }
    }
    x
}

/// Level lines of `phi` at `level` (marching squares, over squares whose four
/// corners are inside), joined into polylines.
fn level_lines(g: &Grid, inside: &[bool], phi: &[f64], level: f64) -> Vec<Vec<Point>> {
    // edge ids: 2*(cell) for the edge to the right of a corner, 2*(cell)+1 for the edge below it
    let point_on = |id: usize| -> Point {
        let c = id / 2;
        let (i, j) = (c % g.nx, c / g.nx);
        let (b_i, b_j) = if id % 2 == 0 { (i + 1, j) } else { (i, j + 1) };
        let (va, vb) = (phi[g.idx(i, j)], phi[g.idx(b_i, b_j)]);
        let t = if (vb - va).abs() > 1e-12 { ((level - va) / (vb - va)).clamp(0.0, 1.0) } else { 0.5 };
        let (pa, pb) = (g.at(i, j), g.at(b_i, b_j));
        Point::new(pa.x + (pb.x - pa.x) * t, pa.y + (pb.y - pa.y) * t)
    };
    let mut links: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut pieces: Vec<(usize, usize)> = Vec::new();
    for j in 0..g.ny.saturating_sub(1) {
        for i in 0..g.nx.saturating_sub(1) {
            let c = [g.idx(i, j), g.idx(i + 1, j), g.idx(i + 1, j + 1), g.idx(i, j + 1)];
            if !c.iter().all(|&k| inside[k]) {
                continue;
            }
            let above: Vec<bool> = c.iter().map(|&k| phi[k] > level).collect();
            let case = above.iter().enumerate().fold(0, |acc, (n, &a)| acc | ((a as usize) << n));
            if case == 0 || case == 15 {
                continue;
            }
            // the square's edges: top (0-1), right (1-2), bottom (3-2), left (0-3)
            let top = 2 * g.idx(i, j);
            let right = 2 * g.idx(i + 1, j) + 1;
            let bottom = 2 * g.idx(i, j + 1);
            let left = 2 * g.idx(i, j) + 1;
            let centre_above = c.iter().map(|&k| phi[k]).sum::<f64>() / 4.0 > level;
            let segs: Vec<(usize, usize)> = match case {
                1 | 14 => vec![(left, top)],
                2 | 13 => vec![(top, right)],
                3 | 12 => vec![(left, right)],
                4 | 11 => vec![(right, bottom)],
                6 | 9 => vec![(top, bottom)],
                7 | 8 => vec![(left, bottom)],
                5 => if centre_above { vec![(left, bottom), (top, right)] } else { vec![(left, top), (right, bottom)] },
                10 => if centre_above { vec![(left, top), (right, bottom)] } else { vec![(left, bottom), (top, right)] },
                _ => vec![],
            };
            for s in segs {
                let k = pieces.len();
                pieces.push(s);
                links.entry(s.0).or_default().push(k);
                links.entry(s.1).or_default().push(k);
            }
        }
    }
    let mut used = vec![false; pieces.len()];
    let mut lines = Vec::new();
    for start in 0..pieces.len() {
        if used[start] {
            continue;
        }
        used[start] = true;
        // grow both ways from this piece
        let mut chain: std::collections::VecDeque<usize> = [pieces[start].0, pieces[start].1].into_iter().collect();
        for forward in [true, false] {
            loop {
                let end = if forward { *chain.back().unwrap() } else { *chain.front().unwrap() };
                let next = links.get(&end).and_then(|ks| ks.iter().copied().find(|&k| !used[k]));
                let Some(k) = next else { break };
                used[k] = true;
                let (a, b) = pieces[k];
                let other = if a == end { b } else { a };
                if forward {
                    chain.push_back(other);
                } else {
                    chain.push_front(other);
                }
            }
        }
        if chain.len() >= 2 {
            lines.push(chain.into_iter().map(point_on).collect());
        }
    }
    lines
}

fn length(line: &[Point]) -> f64 {
    line.windows(2).map(|w| w[0].distance(w[1])).sum()
}

/// Stitches along a row: its start, then every `step` from `offset`, then its end. Where the row
/// curves, a stitch is split in two (and again) until it keeps within `tolerance` of the row, so a
/// tight ring round a top is not cut across by straight stitches.
fn stitch_row(line: &[Point], step: f64, offset: f64, tolerance: f64) -> Vec<Point> {
    let mut cum = Vec::with_capacity(line.len());
    let mut acc = 0.0;
    cum.push(0.0);
    for w in line.windows(2) {
        acc += w[0].distance(w[1]);
        cum.push(acc);
    }
    let total = acc;
    let mut out = vec![line[0]];
    if total <= 0.0 {
        return out;
    }
    let at = |d: f64| -> Point {
        let k = cum.partition_point(|&c| c < d).clamp(1, line.len() - 1);
        let (a, b) = (line[k - 1], line[k]);
        let seg = (cum[k] - cum[k - 1]).max(1e-12);
        let t = ((d - cum[k - 1]) / seg).clamp(0.0, 1.0);
        Point::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t)
    };
    // how far the row strays from the straight stitch between two places along it
    let deviation = |a: f64, b: f64| -> f64 {
        let (pa, pb) = (at(a), at(b));
        let (vx, vy) = (pb.x - pa.x, pb.y - pa.y);
        let len = vx.hypot(vy).max(1e-12);
        let lo = cum.partition_point(|&c| c <= a);
        let hi = cum.partition_point(|&c| c < b);
        (lo..hi).map(|k| ((line[k].x - pa.x) * vy - (line[k].y - pa.y) * vx).abs() / len).fold(0.0, f64::max)
    };
    // the longest stitch from `from` towards `to` that keeps within the tolerance (at least a
    // short minimum, so a tight curve is not chopped into specks)
    let least = (2.5 * tolerance).max(0.6 * PIXELS_PER_MM);
    let reach = |from: f64, to: f64| -> f64 {
        if deviation(from, to) <= tolerance || to - from <= least {
            return to;
        }
        let (mut lo, mut hi) = ((from + least).min(to), to);
        for _ in 0..12 {
            let mid = (lo + hi) / 2.0;
            if deviation(from, mid) <= tolerance {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        lo
    };
    let mut places = vec![0.0];
    let mut cur = 0.0;
    let mut next = if offset > 0.25 * step { offset } else { offset + step };
    // regular places every `step` (staggered by `offset`); where the row curves, shorter stitches
    // until the next regular place can be reached
    loop {
        let target = if next < total - 0.25 * step { next } else { total };
        while cur < target - 1e-9 {
            let t = reach(cur, target);
            // a last short piece before the target: share the distance instead
            let t = if t < target && target - t < least { (cur + target) / 2.0 } else { t };
            out.push(at(t));
            places.push(t);
            cur = t;
        }
        if target >= total {
            break;
        }
        next += step;
    }
    straddle(&mut out, &places, line, &cum);
    out
}

/// Move each needle point (but the row's ends) out by half the larger sag of
/// the stitches either side of it, so a stitch crosses its curve, straying half as
/// far either side, instead of cutting inside it by the whole sag; rows then
/// keep their spacing where they bend.
fn straddle(out: &mut [Point], places: &[f64], line: &[Point], cum: &[f64]) {
    if out.len() < 3 || places.len() != out.len() {
        return;
    }
    // each stitch's sag: the curve's furthest point from it, as a vector from the stitch
    let sags: Vec<(f64, f64)> = (0..out.len() - 1)
        .map(|i| {
            let (pa, pb) = (out[i], out[i + 1]);
            let (vx, vy) = (pb.x - pa.x, pb.y - pa.y);
            let len = vx.hypot(vy);
            if len < 1e-9 {
                return (0.0, 0.0);
            }
            let (nx, ny) = (-vy / len, vx / len);
            let lo = cum.partition_point(|&c| c <= places[i]);
            let hi = cum.partition_point(|&c| c < places[i + 1]);
            let mut best = 0.0f64;
            for k in lo..hi {
                let d = (line[k].x - pa.x) * nx + (line[k].y - pa.y) * ny;
                if d.abs() > best.abs() {
                    best = d;
                }
            }
            (nx * best, ny * best)
        })
        .collect();
    let original = out.to_vec();
    for i in 1..out.len() - 1 {
        let (a, b) = (sags[i - 1], sags[i]);
        let (sum_x, sum_y) = (a.0 + b.0, a.1 + b.1);
        let along = sum_x.hypot(sum_y);
        let shift = if a.0 * b.0 + a.1 * b.1 >= 0.0 && along > 1e-12 {
            // both stitches sag the same way: half the larger sag, so neither cuts in by more than half
            let half = a.0.hypot(a.1).max(b.0.hypot(b.1)) / 2.0;
            (sum_x / along * half, sum_y / along * half)
        } else {
            // the curve turns the other way here: split the difference
            (sum_x / 4.0, sum_y / 4.0)
        };
        out[i] = Point::new(original[i].x + shift.0, original[i].y + shift.1);
    }
}

/// A double spiral over rings (outermost first): in over every other ring, out over the rest, as
/// contour fill's. Each half first goes once round its outermost ring and ends once round its
/// innermost, so the spiral's drift (two rows a turn) leaves no gap by the rows round it.
fn fermat_spiral(rings: &[Vec<Point>], sample: f64, start: Point) -> Result<Vec<Point>> {
    use super::contour_fill::make_spiral;
    let half = |from: usize| -> Vec<Vec<Point>> {
        let mut v: Vec<Vec<Point>> = rings.iter().skip(from).step_by(2).cloned().collect();
        if let (Some(first), Some(last)) = (v.first().cloned(), v.last().cloned()) {
            v.insert(0, first);
            v.push(last);
        }
        v
    };
    let mut path = make_spiral(&half(0), sample, start)?;
    let mut back = make_spiral(&half(1), sample, start)?;
    back.reverse();
    path.extend(back);
    Ok(path)
}

fn percentile(v: &mut [f64], q: f64) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    v[((v.len() - 1) as f64 * q).round() as usize]
}

/// The relief fill of `shape`, its depth read from `img`.
///
/// `ignore`: where the depth is left out and filled in from around it (under
/// objects sewn on top, which flatten the pile in the photo it came from).
pub fn relief_fill(shape: &Geometry, img: &RasterImage, ignore: Option<&Geometry>, p: &ReliefParams) -> Result<(Vec<Stitch>, ReliefInfo)> {
    let (area, segments, info) = relief_rows(shape, img, ignore, p, None)?;
    let stitches = route_rows(
        &area,
        &segments,
        p.starting_point,
        p.ending_point,
        0.0,
        p.running_stitch_length,
        p.running_stitch_tolerance,
        p.skip_last,
        p.underpath,
        true,
    )?;
    Ok((stitches, info))
}

/// What a relief fill of `shape` would make of the image (for explaining it).
pub fn relief_field(shape: &Geometry, img: &RasterImage, ignore: Option<&Geometry>, p: &ReliefParams) -> Option<ReliefInfo> {
    relief_rows(shape, img, ignore, p, None).ok().map(|r| r.2)
}

/// Rows further apart than this many times the row spacing get a short row
/// between them.
const SHORT_ROWS_FROM: f64 = 1.25;

/// The most a row's stitch may stray from its curve, as a share of the row
/// spacing (whatever the running stitch tolerance), so neighbouring rows keep
/// their spacing where they bend.
const ROW_TOLERANCE_SHARE: f64 = 0.4;

/// Sew each short row out and back from the needle point of a row nearest
/// one of its ends (within `reach`), so it needs no routing of its own.
/// Returns how many were placed.
fn splice_short_rows(segments: &mut [Vec<Point>], short_rows: &[Vec<Point>], reach: f64) -> usize {
    let mut placed = 0;
    // where each short row goes in: (segment, needle point, short row, from its far end)
    let mut inserts: Vec<(usize, usize, usize, bool)> = Vec::new();
    for (r, row) in short_rows.iter().enumerate() {
        if row.len() < 2 {
            continue;
        }
        let ends = [row[0], row[row.len() - 1]];
        let mut best: Option<(f64, usize, usize, bool)> = None;
        for (s, seg) in segments.iter().enumerate() {
            for (i, q) in seg.iter().enumerate() {
                for (e, end) in ends.iter().enumerate() {
                    let d = q.distance(*end);
                    if d <= reach && best.is_none_or(|b| d < b.0) {
                        best = Some((d, s, i, e == 1));
                    }
                }
            }
        }
        if let Some((_, s, i, reversed)) = best {
            inserts.push((s, i, r, reversed));
        }
    }
    // from the back of each segment, so earlier indices stay put
    inserts.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
    for (s, i, r, reversed) in inserts {
        let mut out_and_back: Vec<Point> = short_rows[r].clone();
        if reversed {
            out_and_back.reverse();
        }
        let back: Vec<Point> = out_and_back.iter().rev().skip(1).copied().collect();
        out_and_back.extend(back);
        // back on the row's own needle point
        out_and_back.push(segments[s][i]);
        let tail = segments[s].split_off(i + 1);
        segments[s].extend(out_and_back);
        segments[s].extend(tail);
        placed += 1;
    }
    placed
}

/// The depth a relief fill follows, on its grid (for looking at it).
#[derive(Clone, Debug, Default)]
pub struct DepthGrid {
    pub nx: usize,
    pub ny: usize,
    pub x0: f64,
    pub y0: f64,
    pub cell: f64,
    /// Smoothed depth (0..1, brighter nearer); NaN outside the shape's domain.
    pub depth: Vec<f64>,
    /// Cells left out and filled in from around.
    pub ignored: Vec<bool>,
}

/// The smoothed depth a relief fill of `shape` follows.
pub fn relief_depth(shape: &Geometry, img: &RasterImage, ignore: Option<&Geometry>, p: &ReliefParams) -> Option<DepthGrid> {
    let mut grid = DepthGrid::default();
    relief_rows(shape, img, ignore, p, Some(&mut grid)).ok()?;
    Some(grid)
}

/// The rows of a relief fill, stitched, and the area they are routed in (the
/// shape less the cuts that open closed rows).
fn relief_rows(shape: &Geometry, img: &RasterImage, ignore: Option<&Geometry>, p: &ReliefParams, peek: Option<&mut DepthGrid>) -> Result<(Geometry, Vec<Vec<Point>>, ReliefInfo)> {
    let mut info = ReliefInfo::default();
    let (x0, y0, x1, y1) = kernel::bounds(shape)?;
    // a grid of at most ~120 000 cells, 0.4 mm or coarser
    let mut cell = 0.4 * PIXELS_PER_MM;
    let span = ((x1 - x0) * (y1 - y0)).max(1.0);
    if span / (cell * cell) > 120_000.0 {
        cell = (span / 120_000.0).sqrt();
    }
    let margin = 2.0 * cell;
    let g = Grid {
        nx: ((x1 - x0 + 2.0 * margin) / cell).ceil() as usize + 1,
        ny: ((y1 - y0 + 2.0 * margin) / cell).ceil() as usize + 1,
        x0: x0 - margin,
        y0: y0 - margin,
        cell,
    };
    let n = g.nx * g.ny;
    // the domain: the shape and a cell and a half round it, so level lines run past the outline
    let domain = shape.buffer(1.5 * cell, 4)?;
    let prepared = domain.to_prepared_geom()?;
    let core = shape.to_prepared_geom()?;
    let mut inside = vec![false; n];
    let mut in_shape = vec![false; n];
    for j in 0..g.ny {
        for i in 0..g.nx {
            let pt = kernel::point(g.at(i, j))?;
            let k = g.idx(i, j);
            inside[k] = prepared.contains(&pt).unwrap_or(false);
            in_shape[k] = inside[k] && core.contains(&pt).unwrap_or(false);
        }
    }
    // height, where the image covers
    let inv = img.transform.inverse().unwrap_or(crate::geom::Affine::IDENTITY);
    let mut h = vec![0.0; n];
    let mut w = vec![0.0; n];
    let (mut covered, mut total) = (0usize, 0usize);
    for j in 0..g.ny {
        for i in 0..g.nx {
            let k = g.idx(i, j);
            if !inside[k] {
                continue;
            }
            if let Some(v) = sample(img, &inv, g.at(i, j)) {
                h[k] = v;
                w[k] = 1.0;
                if in_shape[k] {
                    covered += 1;
                }
            }
            if in_shape[k] {
                total += 1;
            }
        }
    }
    info.covered = if total > 0 { covered as f64 / total as f64 } else { 0.0 };
    // the depth under objects on top, left out and filled in from around
    let mut todo = vec![false; n];
    if let Some(ignore) = ignore {
        let mask = ignore.to_prepared_geom()?;
        let mut ignored = 0usize;
        for j in 0..g.ny {
            for i in 0..g.nx {
                let k = g.idx(i, j);
                if w[k] > 0.0 && mask.contains(&kernel::point(g.at(i, j))?).unwrap_or(false) {
                    todo[k] = true;
                    if in_shape[k] {
                        ignored += 1;
                    }
                }
            }
        }
        info.ignored = if total > 0 { ignored as f64 / total as f64 } else { 0.0 };
        if ignored > 0 {
            fill_in(&g, &mut h, &w, &todo);
        }
    }
    let hs = if p.keep_edges {
        let threshold = ripple_threshold(&g, &h, &w, p.smoothing.min(PIXELS_PER_MM) / cell);
        let kept = smooth_keeping_edges(&g, &h, &w, p.smoothing / cell, threshold);
        // then a light plain smoothing (half as wide, at most 2.5 mm, narrower than a limb), as
        // the edge-keeping one leaves tops flat in terraces, where the rows would wander
        smooth(&g, &kept, &w, (p.smoothing / 2.0).min(2.5 * PIXELS_PER_MM) / cell)
    } else {
        smooth(&g, &h, &w, p.smoothing / cell)
    };
    if let Some(out) = peek {
        *out = DepthGrid {
            nx: g.nx,
            ny: g.ny,
            x0: g.x0,
            y0: g.y0,
            cell,
            depth: (0..n).map(|k| if inside[k] && w[k] > 0.0 { hs[k] } else { f64::NAN }).collect(),
            ignored: todo.clone(),
        };
    }
    // downhill unit direction, per cell; target differences along the grid's edges
    let mut nxv = vec![0.0; n];
    let mut nyv = vec![0.0; n];
    for j in 0..g.ny {
        for i in 0..g.nx {
            let k = g.idx(i, j);
            if !inside[k] || w[k] == 0.0 {
                continue;
            }
            let val = |ii: usize, jj: usize| {
                let c = g.idx(ii, jj);
                (inside[c] && w[c] > 0.0).then_some(hs[c])
            };
            let gx = match (i.checked_sub(1).and_then(|a| val(a, j)), (i + 1 < g.nx).then(|| val(i + 1, j)).flatten()) {
                (Some(a), Some(b)) => (b - a) / 2.0,
                (None, Some(b)) => b - hs[k],
                (Some(a), None) => hs[k] - a,
                _ => 0.0,
            };
            let gy = match (j.checked_sub(1).and_then(|a| val(i, a)), (j + 1 < g.ny).then(|| val(i, j + 1)).flatten()) {
                (Some(a), Some(b)) => (b - a) / 2.0,
                (None, Some(b)) => b - hs[k],
                (Some(a), None) => hs[k] - a,
                _ => 0.0,
            };
            let m = gx.hypot(gy);
            if m > 1e-9 {
                // brighter is nearer: downhill is towards darker
                nxv[k] = -gx / m;
                nyv[k] = -gy / m;
            }
        }
    }
    let mut tx = vec![0.0; n];
    let mut ty = vec![0.0; n];
    for j in 0..g.ny {
        for i in 0..g.nx {
            let k = g.idx(i, j);
            if i + 1 < g.nx {
                tx[k] = (nxv[k] + nxv[g.idx(i + 1, j)]) / 2.0 * cell;
            }
            if j + 1 < g.ny {
                ty[k] = (nyv[k] + nyv[g.idx(i, j + 1)]) / 2.0 * cell;
            }
        }
    }
    let phi = solve(&g, &inside, &tx, &ty);
    // how steep phi is (1 = rows exactly evenly spaced)
    let mut slopes = Vec::new();
    for j in 1..g.ny.saturating_sub(1) {
        for i in 1..g.nx.saturating_sub(1) {
            let k = g.idx(i, j);
            let around = [g.idx(i - 1, j), g.idx(i + 1, j), g.idx(i, j - 1), g.idx(i, j + 1)];
            if !in_shape[k] || !around.iter().all(|&c| inside[c]) {
                continue;
            }
            let sx = (phi[around[1]] - phi[around[0]]) / (2.0 * cell);
            let sy = (phi[around[3]] - phi[around[2]]) / (2.0 * cell);
            slopes.push(sx.hypot(sy));
        }
    }
    let typical = percentile(&mut slopes.clone(), 0.3).max(0.2);
    let step = p.row_spacing * typical;
    let spacing_of = |q: f64| step / percentile(&mut slopes.clone(), q).max(1e-6);
    info.spacing = (spacing_of(0.95), spacing_of(0.05));

    // the level lines, clipped to the shape
    let (lo, hi) = phi.iter().zip(&inside).filter(|(_, &i)| i).fold((f64::MAX, f64::MIN), |a, (v, _)| (a.0.min(*v), a.1.max(*v)));
    let mut rows: Vec<(i64, Vec<Point>)> = Vec::new();
    if lo < hi {
        let (k0, k1) = ((lo / step).floor() as i64, (hi / step).ceil() as i64);
        for k in k0..=k1 {
            for line in level_lines(&g, &inside, &phi, (k as f64 + 0.5) * step) {
                if line.len() >= 2 {
                    rows.push((k, line));
                }
            }
        }
    }
    let clip = |area: &Geometry, line: &[Point]| -> Vec<Vec<Point>> {
        let Ok(ls) = kernel::line_string(line) else { return Vec::new() };
        let Ok(cut) = ls.intersection(area) else { return Vec::new() };
        let mut out = Vec::new();
        let count = cut.get_num_geometries().unwrap_or(0);
        for m in 0..count {
            if let Ok(part) = cut.get_geometry_n(m) {
                if part.geometry_type().ok() == Some(GeometryTypes::LineString) {
                    if let Ok(c) = kernel::coords(&part) {
                        out.push(c);
                    }
                }
            }
        }
        out
    };
    // rows that close round a top: a stack of rings, one inside the next, is sewn as a double
    // spiral (in over every other ring, out over the rest), so no seam forms where rings would
    // start and end; a short cut from its outermost ring to the outline gives the spiral its ends.
    // Other closed rows (round more than one top, or round a hole) are opened by a cut of their
    // own, smallest first, as one cut also opens every row round it on the way out.
    let mut clipped: Vec<(i64, Vec<Point>)> = Vec::new();
    for (k, line) in &rows {
        for c in clip(shape, line) {
            clipped.push((*k, c));
        }
    }
    let closed = |l: &[Point]| l.len() >= 4 && l[0].distance(*l.last().unwrap()) < 1e-6;
    let signed = |l: &[Point]| {
        let mut a = 0.0;
        for w in l.windows(2) {
            a += w[0].x * w[1].y - w[1].x * w[0].y;
        }
        a / 2.0
    };
    let ring_ids: Vec<usize> = (0..clipped.len()).filter(|&i| closed(&clipped[i].1)).collect();
    let areas: Vec<f64> = ring_ids.iter().map(|&i| signed(&clipped[i].1).abs()).collect();
    let ring_polys: Vec<Option<Geometry>> =
        ring_ids.iter().map(|&i| kernel::polygon(&clipped[i].1, &[]).ok().and_then(|g| g.make_valid().ok())).collect();
    let polys: Vec<Option<geos::PreparedGeometry>> = ring_polys.iter().map(|g| g.as_ref().and_then(|g| g.to_prepared_geom().ok())).collect();
    // each ring's parent: the smallest ring round it
    let mut parent: Vec<Option<usize>> = vec![None; ring_ids.len()];
    for a in 0..ring_ids.len() {
        let probe = kernel::point(clipped[ring_ids[a]].1[0])?;
        let mut best: Option<usize> = None;
        for b in 0..ring_ids.len() {
            if b == a || areas[b] <= areas[a] || best.is_some_and(|c| areas[b] >= areas[c]) {
                continue;
            }
            if polys[b].as_ref().is_some_and(|pg| pg.contains(&probe).unwrap_or(false)) {
                best = Some(b);
            }
        }
        parent[a] = best;
    }
    let mut children = vec![0usize; ring_ids.len()];
    for q in parent.iter().flatten() {
        children[*q] += 1;
    }
    // stacks: from each innermost ring outwards while each ring holds just the one inside it
    let mut in_stack = vec![false; ring_ids.len()];
    let mut stacks: Vec<Vec<usize>> = Vec::new();
    for leaf in 0..ring_ids.len() {
        if children[leaf] != 0 {
            continue;
        }
        let mut stack = vec![leaf];
        let mut at = leaf;
        while let Some(q) = parent[at] {
            if children[q] != 1 {
                break;
            }
            stack.push(q);
            at = q;
        }
        if stack.len() >= 3 {
            for &r in &stack {
                in_stack[r] = true;
            }
            stacks.push(stack);
        }
    }
    let boundary = shape.boundary()?;
    // how far a row's stitch may stray from its curve: at most a share of the row spacing
    let tolerance = p.running_stitch_tolerance.min(ROW_TOLERANCE_SHARE * p.row_spacing).max(0.05 * PIXELS_PER_MM);
    let mut cuts: Vec<Geometry> = Vec::new();
    let mut spirals: Vec<Vec<Point>> = Vec::new();
    for stack in &stacks {
        // outermost first, all turning the same way
        let rings: Vec<Vec<Point>> = stack
            .iter()
            .rev()
            .map(|&r| {
                let mut l = clipped[ring_ids[r]].1.clone();
                if signed(&l) < 0.0 {
                    l.reverse();
                }
                l
            })
            .collect();
        let outer = kernel::line_string(&rings[0])?;
        let (a, b) = kernel::nearest_points(&outer, &boundary)?;
        let spiral = fermat_spiral(&rings, 0.5 * PIXELS_PER_MM, a)?;
        if spiral.len() < 2 {
            continue;
        }
        // the cut runs from just inside the second ring (where the spiral ends) out past the outline
        let second = kernel::line_string(&rings[1])?;
        let (inner, _) = kernel::nearest_points(&second, &kernel::point(a)?)?;
        let third = kernel::line_string(&rings[2])?;
        let (deeper, _) = kernel::nearest_points(&third, &kernel::point(inner)?)?;
        let from = Point::new(inner.x + (deeper.x - inner.x) * 0.3, inner.y + (deeper.y - inner.y) * 0.3);
        let d = a.distance(b).max(1e-9);
        let (ux, uy) = ((b.x - a.x) / d, (b.y - a.y) / d);
        let to = Point::new(b.x + ux * cell, b.y + uy * cell);
        cuts.push(kernel::line_string(&[from, inner, a, b, to])?.buffer(0.01 * PIXELS_PER_MM, 2)?);
        spirals.push(spiral);
    }
    let mut lone: Vec<usize> = (0..ring_ids.len()).filter(|&r| !in_stack[r]).collect();
    lone.sort_by(|&x, &y| areas[x].total_cmp(&areas[y]));
    for r in lone {
        let ring_g = kernel::line_string(&clipped[ring_ids[r]].1)?;
        if cuts.iter().any(|c| ring_g.intersects(c).unwrap_or(false)) {
            continue;
        }
        let (a, b) = kernel::nearest_points(&ring_g, &boundary)?;
        let d = a.distance(b).max(1e-9);
        let (ux, uy) = ((b.x - a.x) / d, (b.y - a.y) / d);
        // from a little inside the ring to a little past the outline
        let from = Point::new(a.x - ux * 2.0 * cell, a.y - uy * 2.0 * cell);
        let to = Point::new(b.x + ux * cell, b.y + uy * cell);
        cuts.push(kernel::line_string(&[from, to])?.buffer(0.01 * PIXELS_PER_MM, 2)?);
    }
    info.cuts = cuts.len();
    let area = if cuts.is_empty() {
        Geom::clone(shape)?
    } else {
        let mut all = Geom::clone(&cuts[0])?;
        for c in &cuts[1..] {
            all = all.union(c)?;
        }
        shape.difference(&all)?
    };
    let mut segments: Vec<Vec<Point>> = Vec::new();
    let staggers = p.staggers.max(1.0);
    let stacked: std::collections::HashSet<usize> = (0..ring_ids.len()).filter(|&r| in_stack[r]).map(|r| ring_ids[r]).collect();
    for (i, (k, line)) in clipped.iter().enumerate() {
        if stacked.contains(&i) {
            continue;
        }
        for c in clip(&area, line) {
            if length(&c) < 0.1 * PIXELS_PER_MM || c.len() < 2 {
                continue;
            }
            let offset = (k.rem_euclid(staggers.round().max(1.0) as i64) as f64 / staggers) * p.stitch_length;
            segments.push(stitch_row(&c, p.stitch_length, offset, tolerance));
        }
    }
    for spiral in &spirals {
        for c in clip(&area, spiral) {
            if length(&c) < 0.1 * PIXELS_PER_MM || c.len() < 2 {
                continue;
            }
            segments.push(stitch_row(&c, p.stitch_length, 0.0, tolerance));
        }
    }
    // short rows: where the rows fan apart, more than SHORT_ROWS_FROM times the spacing, a row
    // halfway between (and, twice that, a quarter of the way), sewn out and back from the nearest
    // full row
    let mut gm = vec![0.0; n];
    for j in 1..g.ny.saturating_sub(1) {
        for i in 1..g.nx.saturating_sub(1) {
            let k = g.idx(i, j);
            let around = [g.idx(i - 1, j), g.idx(i + 1, j), g.idx(i, j - 1), g.idx(i, j + 1)];
            if inside[k] && around.iter().all(|&c| inside[c]) {
                gm[k] = ((phi[around[1]] - phi[around[0]]) / (2.0 * cell)).hypot((phi[around[3]] - phi[around[2]]) / (2.0 * cell));
            }
        }
    }
    let spacing_at = |q: Point| -> f64 {
        let i = ((q.x - g.x0) / cell).round();
        let j = ((q.y - g.y0) / cell).round();
        if i < 0.0 || j < 0.0 || i as usize >= g.nx || j as usize >= g.ny {
            return 0.0;
        }
        let v = gm[g.idx(i as usize, j as usize)];
        if v > 1e-9 {
            step / v
        } else {
            0.0
        }
    };
    let mut short_rows: Vec<Vec<Point>> = Vec::new();
    if lo < hi {
        let (k0, k1) = ((lo / step).floor() as i64, (hi / step).ceil() as i64);
        for (fraction, wider) in [(0.0, SHORT_ROWS_FROM), (0.25, 2.0 * SHORT_ROWS_FROM), (0.75, 2.0 * SHORT_ROWS_FROM)] {
            let threshold = wider * p.row_spacing;
            for k in k0..=k1 {
                for line in level_lines(&g, &inside, &phi, (k as f64 + fraction) * step) {
                    for c in clip(&area, &line) {
                        // the runs of the line where the rows are that far apart
                        let mut run: Vec<Point> = Vec::new();
                        let mut flush = |run: &mut Vec<Point>| {
                            if run.len() >= 2 && length(run) >= 0.8 * PIXELS_PER_MM {
                                let offset = (k.rem_euclid(staggers.round().max(1.0) as i64) as f64 / staggers) * p.stitch_length;
                                short_rows.push(stitch_row(run, p.stitch_length, offset, tolerance));
                            }
                            run.clear();
                        };
                        for &q in &c {
                            if spacing_at(q) > threshold {
                                run.push(q);
                            } else {
                                flush(&mut run);
                            }
                        }
                        flush(&mut run);
                    }
                }
            }
        }
    }
    info.short_rows = splice_short_rows(&mut segments, &short_rows, 2.2 * p.row_spacing);
    info.spirals = spirals.len();
    info.rows = segments.len();
    Ok((area, segments, info))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A quarter circle of radius `r` (px), finely sampled.
    fn arc(r: f64) -> Vec<Point> {
        (0..=400).map(|k| {
            let a = std::f64::consts::FRAC_PI_2 * k as f64 / 400.0;
            Point::new(r * a.cos(), r * a.sin())
        }).collect()
    }

    #[test]
    fn stitches_cross_their_curve() {
        let px = PIXELS_PER_MM;
        let r = 6.0 * px;
        let tol = 0.1 * px;
        let row = stitch_row(&arc(r), 3.0 * px, 0.0, tol);
        assert!(row.len() > 4);
        // the curve's distance from the centre, along each stitch: it lies within ±tol/2 of the radius
        let stray = |w: &[Point]| {
            let (mut inside, mut outside) = (0.0f64, 0.0f64);
            for k in 0..=50 {
                let t = k as f64 / 50.0;
                let q = Point::new(w[0].x + (w[1].x - w[0].x) * t, w[0].y + (w[1].y - w[0].y) * t);
                let d = q.distance(Point::new(0.0, 0.0)) - r;
                inside = inside.min(d);
                outside = outside.max(d);
            }
            (inside, outside)
        };
        let n = row.len() - 1;
        let (mut inside, mut outside) = (0.0f64, 0.0f64);
        for (i, w) in row.windows(2).enumerate() {
            let (a, b) = stray(w);
            if i == 0 || i == n - 1 {
                // a row's ends stay on the curve, so its end stitches may cut in by more than half
                assert!(a > -tol, "an end stitch cuts {:.3} mm inside the curve", -a / px);
            } else {
                inside = inside.min(a);
                outside = outside.max(b);
            }
        }
        assert!(inside > -0.6 * tol, "a stitch cuts {:.3} mm inside the curve", -inside / px);
        assert!(outside < 0.6 * tol, "a stitch strays {:.3} mm outside the curve", outside / px);
        assert!(outside > 0.2 * tol, "the stitches do not cross the curve ({:.3} mm out)", outside / px);
    }

    #[test]
    fn short_rows_are_sewn_out_and_back_from_a_row() {
        let p = |x: f64, y: f64| Point::new(x, y);
        let mut segments = vec![vec![p(0.0, 0.0), p(10.0, 0.0), p(20.0, 0.0), p(30.0, 0.0)]];
        let short = vec![vec![p(10.5, 1.0), p(15.0, 1.0), p(19.0, 1.0)], vec![p(100.0, 100.0), p(101.0, 100.0)]];
        assert_eq!(splice_short_rows(&mut segments, &short, 2.0), 1);
        let s = &segments[0];
        // from the row's needle point at 10: out along the short row, back, and on along the row
        assert_eq!(s[..2], [p(0.0, 0.0), p(10.0, 0.0)]);
        assert_eq!(s[2..7], [p(10.5, 1.0), p(15.0, 1.0), p(19.0, 1.0), p(15.0, 1.0), p(10.5, 1.0)]);
        assert_eq!(s[7..], [p(10.0, 0.0), p(20.0, 0.0), p(30.0, 0.0)]);
    }
}
