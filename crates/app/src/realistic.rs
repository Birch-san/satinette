//! The realistic view: the stitches as threads of a real size, stacked into
//! a relief and lit with a sheen that depends on each thread's direction.
//!
//! Not a path tracer and not a physical simulation: each sewn stitch is laid
//! down as a flattened thread (an elliptical cross-section of the size a
//! Polyneon 40 thread takes in a stitch); thread volume adds up per pixel and
//! is smoothed a little, which gives the stacking relief (two layers of
//! thread stand twice as high as one); the thread on top at each pixel
//! (the last one sewn there) gives the colour, its direction and where across
//! it the pixel lies.
//!
//! What makes thread look like thread and not like a plastic tube is that it
//! is a bundle: about a hundred smooth filaments, in two plies twisted round
//! each other. Filament polyester has next to no loose fibres (cotton and
//! spun polyester are the fuzzy ones), so it is not matt, but the filaments
//! lie at the twist's angle to the thread and turn with it, and each reflects
//! light in its own cone. The shine is therefore spread wide along the
//! thread, broken into slanting streaks a ply long, and mostly of the
//! thread's colour, since much of it has passed through the dyed filaments.
//! So: each pixel's filament direction comes from the twist (`TWIST`,
//! `PLY_LENGTH_MM`), its shine from that direction (Kajiya–Kay, wide lobes),
//! and the light is a soft one, as from a window: wrapped shading, soft
//! shadows and a good share of light from all round. The relief of what lies
//! beneath shades only gently. Rendering runs on its own thread.

use egui::{Color32, ColorImage, Pos2, Rect, Vec2};
use inkstitch_core::geom::PIXELS_PER_MM;
use std::sync::mpsc::{channel, Receiver, Sender};

/// Madeira Polyneon No. 40: 100% polyester filament, 2 × 135 dtex (Madeira
/// data sheet, 01.2024). Older Madeira pages give 2 × 84 dtex.
pub const POLYNEON_40_DTEX: f64 = 2.0 * 135.0;
/// Polyester, g/cm³.
const POLYESTER_DENSITY: f64 = 1.38;
/// The share of a twisted multifilament thread's cross-section that is fibre.
const PACKING: f64 = 0.65;
/// How much wider a thread lies in a stitch than it is round (it flattens
/// under tension).
const FLATTEN: f64 = 1.65;

/// The angle of the outer filaments to the thread, from its twist: one turn in about 2 mm round a 0.2 mm thread.
const TWIST: f32 = 0.31; // radians, 18°
/// One ply of the two comes round to the top every half turn.
const PLY_LENGTH_MM: f32 = 1.0;

/// A thread's size as it lies in a stitch.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Thread {
    /// Diameter of the thread when round, mm.
    pub round_mm: f64,
    /// Width and height of its flattened (elliptical) cross-section, mm.
    pub width_mm: f64,
    pub height_mm: f64,
}

impl Thread {
    /// From the linear density (dtex: grams per 10 km).
    pub fn from_dtex(dtex: f64) -> Thread {
        // fibre cross-section, mm²: (dtex / 10⁴ g/m) / (density g/cm³ · 10³ mm³/cm³ … per metre)
        let fibre = dtex / 1e4 / POLYESTER_DENSITY;
        let bulk = fibre / PACKING;
        let round_mm = (4.0 * bulk / std::f64::consts::PI).sqrt();
        let width_mm = round_mm * FLATTEN;
        // the same area as an ellipse of that width
        let height_mm = 4.0 * bulk / (std::f64::consts::PI * width_mm);
        Thread { round_mm, width_mm, height_mm }
    }

    pub fn polyneon_40() -> Thread {
        Thread::from_dtex(POLYNEON_40_DTEX)
    }
}

/// One sewn stitch: from `a` to `b` (design pixels) in `color`.
#[derive(Clone, Copy)]
pub struct Seg {
    pub a: Pos2,
    pub b: Pos2,
    pub color: Color32,
}

#[derive(Clone, Copy, PartialEq)]
pub struct Lighting {
    /// Where the light comes from, degrees clockwise from the top of the screen.
    pub azimuth: f32,
    /// How high the light is, degrees above the fabric.
    pub elevation: f32,
    pub fabric: Color32,
}

impl Default for Lighting {
    fn default() -> Self {
        Lighting { azimuth: 315.0, elevation: 35.0, fabric: Color32::from_rgb(214, 198, 172) }
    }
}

pub struct Job {
    pub key: u64,
    pub segs: Vec<Seg>,
    /// The whole design's bounds (design pixels), so the picture does not move
    /// while the stitches are played.
    pub bounds: Rect,
    pub lighting: Lighting,
    pub thread: Thread,
}

pub struct Rendered {
    pub key: u64,
    pub image: ColorImage,
    /// Where the image lies, in design pixels.
    pub rect: Rect,
}

/// Renders on its own thread, always the latest job asked for.
pub struct Renderer {
    tx: Sender<Job>,
    pub rx: Receiver<Rendered>,
}

impl Renderer {
    pub fn new(ctx: egui::Context) -> Renderer {
        let (tx, jobs) = channel::<Job>();
        let (done, rx) = channel::<Rendered>();
        std::thread::Builder::new()
            .name("realistic view".into())
            .spawn(move || {
                while let Ok(mut job) = jobs.recv() {
                    while let Ok(newer) = jobs.try_recv() {
                        job = newer;
                    }
                    let out = render(&job);
                    if done.send(out).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            })
            .expect("spawn the realistic view's thread");
        Renderer { tx, rx }
    }

    pub fn request(&self, job: Job) {
        let _ = self.tx.send(job);
    }
}

fn to_linear(c: u8) -> f32 {
    let c = c as f32 / 255.0;
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn to_srgb(c: f32) -> u8 {
    let c = c.clamp(0.0, 1.0);
    let s = if c <= 0.0031308 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 };
    (s * 255.0 + 0.5) as u8
}

fn linear(c: Color32) -> [f32; 3] {
    [to_linear(c.r()), to_linear(c.g()), to_linear(c.b())]
}

/// Three passes of a box blur of radius `r` (about a Gaussian), in place.
fn blur(v: &mut [f32], w: usize, h: usize, r: usize) {
    if r == 0 {
        return;
    }
    let mut tmp = vec![0.0f32; v.len()];
    for _ in 0..3 {
        // rows
        for y in 0..h {
            let row = &v[y * w..(y + 1) * w];
            let mut acc = 0.0;
            for x in 0..=r.min(w - 1) {
                acc += row[x];
            }
            for x in 0..w {
                let lo = x.saturating_sub(r);
                let hi = (x + r).min(w - 1);
                tmp[y * w + x] = acc / (hi - lo + 1) as f32;
                if x + r + 1 < w {
                    acc += row[x + r + 1];
                }
                if x >= r {
                    acc -= row[x - r];
                }
            }
        }
        // columns
        for x in 0..w {
            let mut acc = 0.0;
            for y in 0..=r.min(h - 1) {
                acc += tmp[y * w + x];
            }
            for y in 0..h {
                let lo = y.saturating_sub(r);
                let hi = (y + r).min(h - 1);
                v[y * w + x] = acc / (hi - lo + 1) as f32;
                if y + r + 1 < h {
                    acc += tmp[(y + r + 1) * w + x];
                }
                if y >= r {
                    acc -= tmp[(y - r) * w + x];
                }
            }
        }
    }
}

fn hash(x: i32, y: i32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x8da6b343) ^ (y as u32).wrapping_mul(0xd8163841);
    h ^= h >> 13;
    h = h.wrapping_mul(0x5bd1e995);
    h ^= h >> 15;
    (h & 0xffff) as f32 / 65535.0
}

/// Smooth value noise (0..1) at cells of size 1.
fn noise(x: f32, y: f32) -> f32 {
    let (xi, yi) = (x.floor() as i32, y.floor() as i32);
    let (fx, fy) = (x - xi as f32, y - yi as f32);
    let (sx, sy) = (fx * fx * (3.0 - 2.0 * fx), fy * fy * (3.0 - 2.0 * fy));
    let top = hash(xi, yi) + (hash(xi + 1, yi) - hash(xi, yi)) * sx;
    let bottom = hash(xi, yi + 1) + (hash(xi + 1, yi + 1) - hash(xi, yi + 1)) * sx;
    top + (bottom - top) * sy
}

/// 0..1, easing in and out.
fn smooth(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// How much the piled-up relief tilts the shading of the threads on it. The top threads bridge what is beneath
/// them, so an underlay shows through faintly; at 1 a fill looks like a skin stretched over it.
const RELIEF_SHADING: f32 = 0.4;

/// The filament on top at a pixel.
struct Fibre {
    dir: [f32; 3],
    /// How much light reaches it: less in the groove between the two plies and between filaments, and at the stitch's ends.
    groove: f32,
    /// Filaments do not all gleam alike.
    strand: f32,
}

pub fn render(job: &Job) -> Rendered {
    let mm = PIXELS_PER_MM as f32; // design pixels per mm
    let margin = 1.5 * mm;
    let area = job.bounds.expand(margin);
    // grid pixels per mm: fine enough to see each thread, at most ~2800 px across
    let s = (2800.0 / (area.width().max(area.height()) / mm)).clamp(6.0, 32.0);
    let (w, h) = (((area.width() / mm) * s).ceil().max(1.0) as usize, ((area.height() / mm) * s).ceil().max(1.0) as usize);
    let to_grid = |p: Pos2| ((p - area.min) / mm * s).to_pos2();
    let half = (job.thread.width_mm as f32 / 2.0) * s; // grid px
    let th = job.thread.height_mm as f32; // mm
    let n = w * h;

    let dirs: Vec<Vec2> = job.segs.iter().map(|s| (s.b - s.a).normalized()).collect();

    // ---- lay the threads down
    let mut vol = vec![0.0f32; n]; // thread height piled up, mm
    let mut top = vec![0u32; n]; // 1 + index of the thread on top
    let mut across = vec![0.0f32; n]; // where across that thread, −1..1
    for (k, seg) in job.segs.iter().enumerate() {
        let (a, b) = (to_grid(seg.a), to_grid(seg.b));
        let ab = b - a;
        let len2 = ab.length_sq();
        let x0 = (a.x.min(b.x) - half).floor().max(0.0) as usize;
        let x1 = ((a.x.max(b.x) + half).ceil() as usize).min(w.saturating_sub(1));
        let y0 = (a.y.min(b.y) - half).floor().max(0.0) as usize;
        let y1 = ((a.y.max(b.y) + half).ceil() as usize).min(h.saturating_sub(1));
        for y in y0..=y1 {
            for x in x0..=x1 {
                let p = Pos2::new(x as f32 + 0.5, y as f32 + 0.5);
                let ap = p - a;
                let t = if len2 > 1e-6 { (ap.dot(ab) / len2).clamp(0.0, 1.0) } else { 0.0 };
                let d = (p - (a + ab * t)).length();
                if d >= half {
                    continue;
                }
                let side = if len2 > 1e-6 { (ab.x * ap.y - ab.y * ap.x).signum() } else { 1.0 };
                let u = side * d / half;
                let i = y * w + x;
                vol[i] += th * (1.0 - u * u).sqrt();
                // neighbouring rows of one colour, closer than a thread is wide, squeeze up side by side and meet
                // halfway; anything else sewn later lies on top
                if top[i] > 0 && u.abs() > across[i].abs() {
                    let below = top[i] as usize - 1;
                    if job.segs[below].color == seg.color && dirs[below].dot(dirs[k]).abs() > 0.95 {
                        continue;
                    }
                }
                top[i] = k as u32 + 1;
                across[i] = u;
            }
        }
    }

    // ---- the relief: piled-up thread, spread (threads press into and over each other, so
    // the underlay telegraphs through softly rather than as ridges)
    let mut height = vol;
    blur(&mut height, w, h, ((0.15 * s).round() as usize).max(1));
    let mut around = height.clone();
    blur(&mut around, w, h, ((0.35 * s).round() as usize).max(1));

    // ---- light
    let (az, el) = (job.lighting.azimuth.to_radians(), job.lighting.elevation.clamp(5.0, 89.0).to_radians());
    let l = [az.sin() * el.cos(), -az.cos() * el.cos(), el.sin()];
    let hv = {
        let v = [l[0], l[1], l[2] + 1.0];
        let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        [v[0] / n, v[1] / n, v[2] / n]
    };
    let tan_el = el.tan();
    let fabric = linear(job.lighting.fabric);
    let colors: Vec<[f32; 3]> = job.segs.iter().map(|s| linear(s.color)).collect();
    let lens: Vec<f32> = job.segs.iter().map(|g| (to_grid(g.b) - to_grid(g.a)).length()).collect(); // grid px
    let step_mm = 1.0 / s;
    let shadow_reach = (1.2 * s) as usize; // grid px
    let shadow_step = ((s / 14.0) as usize).max(1); // about every 0.07 mm
    let (lx, ly) = (l[0] / (l[0] * l[0] + l[1] * l[1]).sqrt().max(1e-6), l[1] / (l[0] * l[0] + l[1] * l[1]).sqrt().max(1e-6));
    let at = |x: isize, y: isize| -> f32 {
        let x = x.clamp(0, w as isize - 1) as usize;
        let y = y.clamp(0, h as isize - 1) as usize;
        height[y * w + x]
    };
    let a_mm = job.thread.width_mm as f32 / 2.0;

    let mut pixels = Vec::with_capacity(n);
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let (xi, yi) = (x as isize, y as isize);
            // slope of the relief, mm per mm
            let gx = (at(xi + 1, yi) - at(xi - 1, yi)) / (2.0 * step_mm);
            let gy = (at(xi, yi + 1) - at(xi, yi - 1)) / (2.0 * step_mm);
            let on = top[i] as usize;
            // the fabric stays flat (it only takes shadows and cavity darkening)
            let (mut sx, mut sy) = if on > 0 { (gx, gy) } else { (0.0, 0.0) };
            let (albedo, fibre) = if on > 0 {
                let d = dirs[on - 1];
                let perp = Vec2::new(-d.y, d.x);
                // the thread's own round (flattened) profile
                let u = across[i].clamp(-0.94, 0.94);
                let up = (1.0 - u * u).sqrt();
                let dz = -(th / a_mm) * u / up;
                (sx, sy) = (sx * RELIEF_SHADING + perp.x * dz, sy * RELIEF_SHADING + perp.y * dz);
                // where along the thread, and round it: the plies wind round
                let q = Pos2::new(x as f32 + 0.5, y as f32 + 0.5) - to_grid(job.segs[on - 1].a);
                let round = u.asin(); // −π/2..π/2 from the top
                let turn = q.dot(d) * step_mm / PLY_LENGTH_MM + round / std::f32::consts::PI + hash(on as i32, 7);
                let in_ply = (turn - turn.floor()) * 2.0 - 1.0; // −1..1 across one ply
                // the outermost filament here: along the thread, turned by the twist, plus its own small waywardness
                let own = noise(turn * 7.0 + on as f32 * 3.7, q.dot(d) * step_mm * 0.8) - 0.5;
                let twist = TWIST + 0.35 * in_ply * TWIST + 0.35 * own;
                let (st, ct) = twist.sin_cos();
                let dir = [d.x * ct + perp.x * st * up, d.y * ct + perp.y * st * up, -st * u];
                // filaments as fine slanting lines, seen when close enough to resolve them
                let line = noise(turn * 22.0 + on as f32 * 1.3, q.dot(d) * step_mm * 0.6) - 0.5;
                // each end dives into the fabric, out of the light
                let from_end = (q.dot(d).min(lens[on - 1] - q.dot(d)) * step_mm + a_mm * up).max(0.0);
                let sunk = 0.55 + 0.45 * smooth(from_end / 0.3);
                let groove = (1.0 - 0.28 * in_ply.powi(6)) * (1.0 + 0.34 * line) * sunk;
                let fibre = Fibre { dir, groove, strand: 0.7 + 0.6 * (own + 0.5) };
                (colors[on - 1], Some(fibre))
            } else {
                // a soft, looped texture (terry loops are about a millimetre)
                let (mx, my) = (x as f32 / s, y as f32 / s);
                let v = 0.86 + 0.1 * noise(mx * 1.6, my * 1.6) + 0.06 * noise(mx * 5.0 + 17.0, my * 5.0 - 3.0);
                ([fabric[0] * v, fabric[1] * v, fabric[2] * v], None)
            };
            let nn = (sx * sx + sy * sy + 1.0).sqrt();
            let nrm = [-sx / nn, -sy / nn, 1.0 / nn];
            // a broad light reaches a little round the side
            let ndl = nrm[0] * l[0] + nrm[1] * l[1] + nrm[2] * l[2];
            let key = ((ndl + 0.25) / 1.25).max(0.0) / ((l[2] + 0.25) / 1.25);
            // shadow: does the relief rise above the ray towards the light?
            let here = height[i];
            let mut occl = 0.0f32;
            for k in (1..=shadow_reach).step_by(shadow_step) {
                let (qx, qy) = (x as f32 + lx * k as f32, y as f32 + ly * k as f32);
                let rise = at(qx as isize, qy as isize) - (here + k as f32 * step_mm * tan_el);
                occl = occl.max(rise);
            }
            let lit = 1.0 - 0.6 * smooth(occl / 0.12);
            // cavities between and beside threads get less light
            let ao = (1.0 - (around[i] - here).max(0.0) * 4.0).clamp(0.5, 1.0);
            let mut c = [0.0f32; 3];
            if let Some(f) = fibre {
                let light = (0.32 * ao + 0.42 * key.min(1.5) * lit) * f.groove;
                // Kajiya–Kay: bright where the filaments run across the half vector
                let along = f.dir[0] * hv[0] + f.dir[1] * hv[1] + f.dir[2] * hv[2];
                let across = (1.0 - along * along).max(0.0);
                let ndh = (nrm[0] * hv[0] + nrm[1] * hv[1] + nrm[2] * hv[2]).max(0.0);
                let surface = across.powi(14) * ndh.powi(3); // off the filaments' surface: the light's colour
                let through = across.powi(7) * ndh.powi(2); // through the dyed filaments: the thread's
                let gleam = lit * f.groove * f.strand;
                for ch in 0..3 {
                    c[ch] = albedo[ch] * light + gleam * (0.10 * surface * (0.35 + 0.65 * albedo[ch].sqrt()) + 0.62 * through * albedo[ch]);
                }
            } else {
                for ch in 0..3 {
                    c[ch] = albedo[ch] * (0.45 * ao + 0.50 * key.min(1.5) * lit);
                }
            }
            pixels.push(Color32::from_rgb(to_srgb(c[0]), to_srgb(c[1]), to_srgb(c[2])));
        }
    }
    let rect = Rect::from_min_size(area.min, Vec2::new(w as f32 / s * mm, h as f32 / s * mm));
    Rendered { key: job.key, image: ColorImage::new([w, h], pixels), rect }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn polyneon_40_is_about_as_thick_as_embroidery_practice_says() {
        let t = Thread::polyneon_40();
        // round about 0.2 mm, lying about a third of a millimetre wide
        assert!((0.18..0.22).contains(&t.round_mm), "{t:?}");
        assert!((0.3..0.36).contains(&t.width_mm), "{t:?}");
        assert!((0.1..0.14).contains(&t.height_mm), "{t:?}");
    }

    fn job(segs: Vec<Seg>, lighting: Lighting) -> Job {
        let pts: Vec<Pos2> = segs.iter().flat_map(|s| [s.a, s.b]).collect();
        Job { key: 1, bounds: Rect::from_points(&pts), segs, lighting, thread: Thread::polyneon_40() }
    }

    fn luma(c: Color32) -> f32 {
        0.2126 * to_linear(c.r()) + 0.7152 * to_linear(c.g()) + 0.0722 * to_linear(c.b())
    }

    /// Rows of thread, all one way, in a square `size` mm wide at `x0` mm.
    fn rows(x0: f32, size: f32, vertical: bool) -> Vec<Seg> {
        let mm = PIXELS_PER_MM as f32;
        (0..(size / 0.25) as usize)
            .map(|r| {
                let o = r as f32 * 0.25;
                let (a, b) = if vertical { (Pos2::new(x0 + o, 0.0), Pos2::new(x0 + o, size)) } else { (Pos2::new(x0, o), Pos2::new(x0 + size, o)) };
                Seg { a: (a.to_vec2() * mm).to_pos2(), b: (b.to_vec2() * mm).to_pos2(), color: Color32::from_rgb(0, 85, 149) }
            })
            .collect()
    }

    /// The same thread looks brighter where it runs across the light than
    /// where it runs along it.
    #[test]
    fn sheen_depends_on_direction() {
        let mut segs = rows(0.0, 4.0, false); // horizontal rows on the left
        segs.extend(rows(6.0, 4.0, true)); // vertical rows on the right
        // light from the top: horizontal threads run across it
        let out = render(&job(segs, Lighting { azimuth: 0.0, elevation: 35.0, ..Default::default() }));
        let [w, _] = out.image.size();
        let mm = PIXELS_PER_MM as f32;
        let mean = |x0_mm: f32| {
            let s = w as f32 / (out.rect.width() / mm);
            let (lo, hi) = (((x0_mm + 1.0 - out.rect.min.x / mm) * s) as usize, ((x0_mm + 3.0 - out.rect.min.x / mm) * s) as usize);
            let (ylo, yhi) = (((1.0 - out.rect.min.y / mm) * s) as usize, ((3.0 - out.rect.min.y / mm) * s) as usize);
            let mut sum = 0.0;
            for y in ylo..yhi {
                for x in lo..hi {
                    sum += luma(out.image.pixels()[y * w + x]);
                }
            }
            sum / ((hi - lo) * (yhi - ylo)) as f32
        };
        let (across, along) = (mean(0.0), mean(6.0));
        assert!(across > along * 1.15, "across {across:.4}, along {along:.4}");
    }

    /// How long a full design takes (run with --ignored --nocapture).
    #[test]
    #[ignore]
    fn timing() {
        let mut segs = Vec::new();
        for k in 0..12 {
            segs.extend(rows(k as f32 * 5.0, 5.0, k % 2 == 0));
        }
        let mut j = job(segs.clone(), Lighting::default());
        j.bounds = Rect::from_min_max(Pos2::ZERO, Pos2::new(60.0 * PIXELS_PER_MM as f32, 40.0 * PIXELS_PER_MM as f32));
        let t = std::time::Instant::now();
        let out = render(&j);
        eprintln!("{} threads, {:?} px: {:?}", segs.len(), out.image.size(), t.elapsed());
    }

    /// Two layers of thread stand higher than one: a second layer crossing the
    /// first casts a shadow on its far side.
    #[test]
    fn stacked_threads_stand_higher() {
        let mut segs = rows(0.0, 4.0, false);
        segs.extend(rows(0.0, 4.0, false).into_iter().map(|mut s| {
            // a second layer, over the left half only
            s.b.x = s.a.x + (s.b.x - s.a.x) * 0.5;
            s
        }));
        let out = render(&job(segs.clone(), Lighting { azimuth: 270.0, elevation: 20.0, ..Default::default() }));
        let one = render(&job(rows(0.0, 4.0, false), Lighting { azimuth: 270.0, elevation: 20.0, ..Default::default() }));
        // brightness from `x0` to `x1` mm across, over a few rows
        let mm = PIXELS_PER_MM as f32;
        let mean = |img: &Rendered, x0: f32, x1: f32| {
            let [w, _] = img.image.size();
            let s = w as f32 / (img.rect.width() / mm);
            let px = |v: f32, min: f32| ((v - min / mm) * s) as usize;
            let (xs, ys) = (px(x0, img.rect.min.x)..px(x1, img.rect.min.x), px(1.5, img.rect.min.y)..px(2.5, img.rect.min.y));
            let n = (xs.len() * ys.len()) as f32;
            ys.flat_map(|y| xs.clone().map(move |x| y * w + x)).map(|i| luma(img.image.pixels()[i])).sum::<f32>() / n
        };
        // just right of the step (light from the left, so in its soft shadow), and well away from it
        let beside = mean(&out, 2.05, 2.35) / mean(&one, 2.05, 2.35);
        let away = mean(&out, 3.2, 3.6) / mean(&one, 3.2, 3.6);
        assert!(beside < 0.93, "beside the step {beside:.3} of the brightness without it");
        assert!((0.98..1.02).contains(&away), "away from the step {away:.3}");
    }
}
