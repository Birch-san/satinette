//! How much of the rim thread a pooled-edge fill should use at each point,
//! read from an aligned image of the painting (ours, not Ink/Stitch's).
//!
//! The paper is the image's typical colour just outside the shape. The
//! pigment is the dominant colour inside it, as a direction of optical
//! density (`-ln(colour / paper)` per channel, in linear light): watercolour
//! is one pigment at varying strength, which moves along one direction. A
//! pixel whose density points elsewhere (black eyes, pink cheeks) is left
//! out, and so is anything over holes in the fill or under an `ignore`
//! area (objects sewn on top, such as veins); such gaps, and edges
//! where the image and the outline do not quite meet, are filled from the
//! pixels around them.
//!
//! Each kept pixel's colour is matched with the two threads: the share of
//! the dark thread whose mix with the light one (averaged in linear light,
//! as the eye averages fine stitches) comes closest to it. The shares are
//! then blurred to the finest detail thread can show, and can be given more
//! or less contrast and made lighter or darker.

use crate::design::{Color, RasterImage};
use crate::error::Result;
use crate::geom::{Affine, Point, PIXELS_PER_MM};
use crate::kernel::{self, Geom, Geometry};

/// Optical density below which a pixel counts as bare paper.
const PAPER_OD: f64 = 0.08;

#[derive(Clone, Debug)]
pub struct DensityParams {
    /// The fill's own (light) thread and the rim (dark) thread.
    pub light: Color,
    pub dark: Color,
    /// Blur radius, document pixels.
    pub detail: f64,
    /// 1 = as measured.
    pub contrast: f64,
    /// Added lightness: −1–1 (positive = less dark thread).
    pub lightness: f64,
    /// Allow for the light thread, sewn on top, covering the edges of the
    /// dark: `(thread width − row spacing) / row spacing`, or 0 for none.
    pub overlap: f64,
    /// Match against the image's paper instead of `light`: the light thread
    /// is not sewn and the fabric shows in its place.
    pub light_is_paper: bool,
}

/// The dark-thread share that *looks* like `visible` once the light rings,
/// sewn on top, cover `overlap` of a ring at each run of dark. With dark
/// spread evenly, a share `s` makes about `min(s, 1 − s)` runs per ring, so
/// it shows as `s − overlap · min(s, 1 − s)`; this inverts that.
pub fn compensate(visible: f64, overlap: f64) -> f64 {
    let c = overlap.clamp(0.0, 0.95);
    let v = visible.clamp(0.0, 1.0);
    let knee = 0.5 * (1.0 - c);
    if v <= knee { v / (1.0 - c) } else { (v + c) / (1.0 + c) }.clamp(0.0, 1.0)
}

/// What was found, for "How this is stitched".
#[derive(Clone, Debug, Default)]
pub struct DensityStats {
    pub paper: [u8; 3],
    pub pigment: [u8; 3],
    pub used: usize,
    pub ignored: usize,
    /// Pixels under the shape left out because of the `ignore` area.
    pub masked: usize,
    /// Dark-thread share: 5th percentile, mean, 95th percentile.
    pub low: f64,
    pub mean: f64,
    pub high: f64,
}

/// Dark-thread shares on a grid of image pixels.
pub struct DensityMap {
    /// Document → image pixel.
    to_pixel: Affine,
    x0: i64,
    y0: i64,
    w: usize,
    h: usize,
    share: Vec<f32>,
    pub stats: DensityStats,
}

impl DensityMap {
    /// The dark-thread share (0–1) at a document point.
    pub fn at(&self, q: Point) -> f64 {
        let p = self.to_pixel.apply(q);
        let fx = (p.x - 0.5 - self.x0 as f64).clamp(0.0, (self.w - 1) as f64);
        let fy = (p.y - 0.5 - self.y0 as f64).clamp(0.0, (self.h - 1) as f64);
        let (i, j) = (fx.floor() as usize, fy.floor() as usize);
        let (i1, j1) = ((i + 1).min(self.w - 1), (j + 1).min(self.h - 1));
        let (u, v) = (fx - i as f64, fy - j as f64);
        let g = |i: usize, j: usize| self.share[j * self.w + i] as f64;
        let top = g(i, j) * (1.0 - u) + g(i1, j) * u;
        let bottom = g(i, j1) * (1.0 - u) + g(i1, j1) * u;
        top * (1.0 - v) + bottom * v
    }
}

fn linear(c: u8) -> f64 {
    let v = c as f64 / 255.0;
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

fn lin3(c: [u8; 3]) -> [f64; 3] {
    [linear(c[0]), linear(c[1]), linear(c[2])]
}

fn median(mut v: Vec<f64>) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    v[v.len() / 2]
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    sorted[((sorted.len() - 1) as f64 * p).round() as usize]
}

/// Build the map for a fill. `outline` is the shape as drawn (before
/// knock-out); `shape` is what is actually filled (holes where other objects
/// cover it); the image under `ignore` is not read (filled from around it).
pub fn density_map(img: &RasterImage, outline: &Geometry, shape: &Geometry, ignore: Option<&Geometry>, p: &DensityParams) -> Result<Option<DensityMap>> {
    let Some(to_pixel) = img.transform.inverse() else { return Ok(None) };
    if img.width == 0 || img.height == 0 || img.rgb.len() < img.width * img.height * 3 {
        return Ok(None);
    }
    let mm = PIXELS_PER_MM;
    // image pixels covering the outline plus a margin for the paper
    let (bx0, by0, bx1, by1) = kernel::bounds(outline)?;
    let margin = 8.0 * mm;
    let corners = [Point::new(bx0 - margin, by0 - margin), Point::new(bx1 + margin, by0 - margin), Point::new(bx0 - margin, by1 + margin), Point::new(bx1 + margin, by1 + margin)];
    let px: Vec<Point> = corners.iter().map(|&c| to_pixel.apply(c)).collect();
    let x0 = px.iter().map(|q| q.x).fold(f64::INFINITY, f64::min).floor().max(0.0) as i64;
    let y0 = px.iter().map(|q| q.y).fold(f64::INFINITY, f64::min).floor().max(0.0) as i64;
    let x1 = (px.iter().map(|q| q.x).fold(f64::NEG_INFINITY, f64::max).ceil() as i64).min(img.width as i64);
    let y1 = (px.iter().map(|q| q.y).fold(f64::NEG_INFINITY, f64::max).ceil() as i64).min(img.height as i64);
    if x1 - x0 < 2 || y1 - y0 < 2 {
        return Ok(None);
    }
    let (w, h) = ((x1 - x0) as usize, (y1 - y0) as usize);
    let centre = |i: usize, j: usize| img.transform.apply(Point::new((x0 + i as i64) as f64 + 0.5, (y0 + j as i64) as f64 + 0.5));
    // document size of one image pixel
    let pixel = img.transform.apply(Point::new(1.0, 0.0)).distance(img.transform.apply(Point::new(0.0, 0.0))).max(1e-9);

    // where each pixel is: 0 elsewhere, 1 paper band, 2 inside (to measure)
    let paper_band = outline.buffer(6.0 * mm, 8)?.difference(&outline.buffer(1.5 * mm, 8)?)?;
    let paper_band = paper_band.to_prepared_geom()?;
    let inside = shape.buffer(0.3 * mm, 8)?;
    let inside = inside.to_prepared_geom()?;
    let ignore = match ignore {
        Some(g) => Some(g.to_prepared_geom()?),
        None => None,
    };
    let mut kind = vec![0u8; w * h];
    let mut masked = 0usize;
    let mut paper_px: [Vec<f64>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    for j in 0..h {
        for i in 0..w {
            let q = kernel::point(centre(i, j))?;
            let c = img.pixel(x0 + i as i64, y0 + j as i64).expect("in range");
            if let Some(ig) = &ignore {
                if ig.contains(&q)? {
                    if inside.contains(&q)? {
                        masked += 1;
                    }
                    continue;
                }
            }
            if inside.contains(&q)? {
                kind[j * w + i] = 2;
            } else if paper_band.contains(&q)? {
                kind[j * w + i] = 1;
                let l = lin3(c);
                for k in 0..3 {
                    paper_px[k].push(l[k]);
                }
            }
        }
    }
    let paper_lin = if paper_px[0].len() >= 20 {
        [median(paper_px[0].clone()), median(paper_px[1].clone()), median(paper_px[2].clone())]
    } else {
        // no paper around the shape in the image: take its lightest pixels
        let mut lum: Vec<(f64, [f64; 3])> =
            (0..w * h).map(|k| lin3(img.pixel(x0 + (k % w) as i64, y0 + (k / w) as i64).unwrap())).map(|l| (0.2126 * l[0] + 0.7152 * l[1] + 0.0722 * l[2], l)).collect();
        lum.sort_by(|a, b| b.0.total_cmp(&a.0));
        lum[lum.len() / 50].1
    };
    let od = |c: [u8; 3]| {
        let l = lin3(c);
        let v: [f64; 3] = std::array::from_fn(|k| -(l[k].max(1e-4) / paper_lin[k].max(1e-4)).ln());
        v
    };
    let norm = |v: [f64; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();

    // the pigment's direction: median of the stronger pixels' directions
    let mut dirs: [Vec<f64>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    for k in (0..w * h).filter(|&k| kind[k] == 2) {
        let v = od(img.pixel(x0 + (k % w) as i64, y0 + (k / w) as i64).unwrap());
        let n = norm(v);
        if n > 0.15 {
            for c in 0..3 {
                dirs[c].push(v[c] / n);
            }
        }
    }
    if dirs[0].len() < 20 {
        return Ok(None);
    }
    let u = {
        let m = [median(dirs[0].clone()), median(dirs[1].clone()), median(dirs[2].clone())];
        let n = norm(m).max(1e-9);
        [m[0] / n, m[1] / n, m[2] / n]
    };

    // each kept pixel: the dark-thread share that matches its colour
    let light = if p.light_is_paper { paper_lin } else { lin3([p.light.r, p.light.g, p.light.b]) };
    let dark = lin3([p.dark.r, p.dark.g, p.dark.b]);
    let axis: [f64; 3] = std::array::from_fn(|k| dark[k] - light[k]);
    let axis2 = (axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2]).max(1e-9);
    let cos_limit = (25.0f64).to_radians().cos();
    let mut share = vec![0f64; w * h];
    let mut weight = vec![0f64; w * h];
    let (mut used, mut ignored) = (0usize, 0usize);
    let mut pigment_sum = [0f64; 3];
    let mut pigment_n = 0usize;
    for k in (0..w * h).filter(|&k| kind[k] == 2) {
        let c = img.pixel(x0 + (k % w) as i64, y0 + (k / w) as i64).unwrap();
        let v = od(c);
        let n = norm(v);
        // bare paper inside the outline (where the painting and the outline
        // do not quite meet): not painted, so filled from around it
        if n < PAPER_OD {
            ignored += 1;
            continue;
        }
        // faint pixels have no reliable direction: count them as thin pigment
        let along = (v[0] * u[0] + v[1] * u[1] + v[2] * u[2]) / n;
        if n > 0.12 && along < cos_limit {
            ignored += 1;
            continue;
        }
        let l = lin3(c);
        let s = ((l[0] - light[0]) * axis[0] + (l[1] - light[1]) * axis[1] + (l[2] - light[2]) * axis[2]) / axis2;
        share[k] = s.clamp(0.0, 1.0);
        weight[k] = 1.0;
        used += 1;
        if n > 0.15 {
            for c2 in 0..3 {
                pigment_sum[c2] += c[c2] as f64;
            }
            pigment_n += 1;
        }
    }
    if used < 20 {
        return Ok(None);
    }

    // contrast and lightness around the mean
    let mean = (0..w * h).filter(|&k| weight[k] > 0.0).map(|k| share[k]).sum::<f64>() / used as f64;
    for k in 0..w * h {
        if weight[k] > 0.0 {
            share[k] = compensate((mean + (share[k] - mean) * p.contrast - p.lightness).clamp(0.0, 1.0), p.overlap);
        }
    }

    // blur to the detail thread can show, filling gaps from around them
    let radius = ((p.detail / pixel).round() as usize).max(1);
    let mut num: Vec<f64> = share.iter().zip(&weight).map(|(s, w)| s * w).collect();
    let mut den = weight.clone();
    blur(&mut num, w, h, radius);
    blur(&mut den, w, h, radius);
    let mut wide_num: Vec<f64> = share.iter().zip(&weight).map(|(s, w)| s * w).collect();
    let mut wide_den = weight.clone();
    blur(&mut wide_num, w, h, radius * 6);
    blur(&mut wide_den, w, h, radius * 6);
    let global = (0..w * h).filter(|&k| weight[k] > 0.0).map(|k| share[k]).sum::<f64>() / used as f64;
    let out: Vec<f32> = (0..w * h)
        .map(|k| {
            if den[k] > 0.05 {
                num[k] / den[k]
            } else if wide_den[k] > 0.01 {
                wide_num[k] / wide_den[k]
            } else {
                global
            }
        })
        .map(|v| v.clamp(0.0, 1.0) as f32)
        .collect();

    let mut inside_shares: Vec<f64> = (0..w * h).filter(|&k| kind[k] == 2).map(|k| out[k] as f64).collect();
    inside_shares.sort_by(|a, b| a.total_cmp(b));
    let back = |l: f64| {
        let v = if l <= 0.0031308 { 12.92 * l } else { 1.055 * l.powf(1.0 / 2.4) - 0.055 };
        (v.clamp(0.0, 1.0) * 255.0).round() as u8
    };
    let stats = DensityStats {
        paper: [back(paper_lin[0]), back(paper_lin[1]), back(paper_lin[2])],
        // the average colour of the strongly pigmented pixels
        pigment: std::array::from_fn(|k| (pigment_sum[k] / pigment_n.max(1) as f64).round() as u8),
        used,
        ignored,
        masked,
        low: percentile(&inside_shares, 0.05),
        mean: inside_shares.iter().sum::<f64>() / inside_shares.len().max(1) as f64,
        high: percentile(&inside_shares, 0.95),
    };
    Ok(Some(DensityMap { to_pixel, x0, y0, w, h, share: out, stats }))
}

/// Box blur, three passes (close to a Gaussian), in place.
fn blur(v: &mut [f64], w: usize, h: usize, r: usize) {
    let mut tmp = vec![0f64; v.len()];
    for _ in 0..3 {
        // rows
        for j in 0..h {
            let row = &v[j * w..(j + 1) * w];
            let mut acc = 0.0;
            let mut n = 0usize;
            for i in 0..=r.min(w - 1) {
                acc += row[i];
                n += 1;
            }
            for i in 0..w {
                tmp[j * w + i] = acc / n as f64;
                if i + r + 1 < w {
                    acc += row[i + r + 1];
                    n += 1;
                }
                if i >= r {
                    acc -= row[i - r];
                    n -= 1;
                }
            }
        }
        // columns
        for i in 0..w {
            let mut acc = 0.0;
            let mut n = 0usize;
            for j in 0..=r.min(h - 1) {
                acc += tmp[j * w + i];
                n += 1;
            }
            for j in 0..h {
                v[j * w + i] = acc / n as f64;
                if j + r + 1 < h {
                    acc += tmp[(j + r + 1) * w + i];
                    n += 1;
                }
                if j >= r {
                    acc -= tmp[(j - r) * w + i];
                    n -= 1;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    /// A 40×40 px image, 1 px = 1 doc px: cream paper, a blue disc darker
    /// at the bottom, and a black dot (an "eye") in the middle.
    fn painting() -> RasterImage {
        let (w, h) = (80usize, 80usize);
        let mut rgb = Vec::with_capacity(w * h * 3);
        for j in 0..h {
            for i in 0..w {
                let (x, y) = (i as f64 + 0.5 - 40.0, j as f64 + 0.5 - 40.0);
                let c = if x * x + y * y > 30.0 * 30.0 {
                    [232, 226, 212]
                } else if x * x + y * y < 3.0 * 3.0 {
                    [30, 30, 30]
                } else {
                    // 0 at the top of the disc .. 1 at the bottom: more pigment
                    let t = ((y + 30.0) / 60.0).clamp(0.0, 1.0);
                    let mix = |a: f64, b: f64| (a + (b - a) * t).round() as u8;
                    [mix(150.0, 40.0), mix(175.0, 90.0), mix(215.0, 160.0)]
                };
                rgb.extend_from_slice(&c);
            }
        }
        RasterImage { id: "img".into(), name: "Image.png".into(), hidden: true, width: w, height: h, rgb: Arc::new(rgb), transform: Affine::IDENTITY }
    }

    #[test]
    fn darker_painting_means_more_dark_thread_and_eyes_are_ignored() {
        let img = painting();
        let circle = kernel::point(Point::new(40.0, 40.0)).unwrap().buffer(30.0, 32).unwrap();
        let p = DensityParams { light: Color::new(122, 174, 213), dark: Color::new(0, 85, 149), detail: 2.0, contrast: 1.0, lightness: 0.0, overlap: 0.0, light_is_paper: false };
        let map = density_map(&img, &circle, &circle, None, &p).unwrap().expect("a map");
        let top = map.at(Point::new(40.0, 15.0));
        let bottom = map.at(Point::new(40.0, 65.0));
        assert!(bottom > top + 0.3, "top {top:.2}, bottom {bottom:.2}");
        // the black dot is not taken as dark pigment
        let eye = map.at(Point::new(40.0, 40.0));
        let beside = map.at(Point::new(48.0, 40.0));
        assert!((eye - beside).abs() < 0.15, "eye {eye:.2}, beside {beside:.2}");
        assert!(map.stats.ignored > 0);
        assert!(map.stats.paper[0] > 220);
    }

    #[test]
    fn overlap_compensation_is_monotonic_and_ends_fixed() {
        assert_eq!(compensate(0.0, 0.6), 0.0);
        assert!((compensate(1.0, 0.6) - 1.0).abs() < 1e-12);
        assert!((compensate(0.2, 0.6) - 0.5).abs() < 1e-12);
        let mut last = 0.0;
        for i in 0..=100 {
            let s = compensate(i as f64 / 100.0, 0.6);
            assert!(s >= last);
            last = s;
        }
        assert_eq!(compensate(0.3, 0.0), 0.3);
    }
}
