//! The realistic view: the stitches as threads of a real size, lying on the
//! fabric and on each other, lit from the side.
//!
//! Neither a path tracer nor a physical simulation, but the shapes follow
//! what the threads do:
//!
//! - **A stitch is a taut string** ([`lay`]). It comes up out of its needle
//!   hole, turns over a small radius, runs along the surface and dives into
//!   the next hole. Between the holes it rests on the highest things under it
//!   (the fabric, threads sewn before) and bridges the dips between them, as
//!   a string pulled tight would, pressing in a little ([`TAUT`], [`PRESS`]).
//!   Rows of one direction closer than a thread is wide squeeze up side by
//!   side. At a hole the thread is round and narrow; it flattens along the way.
//! - **A thread is two plies twisted round each other** ([`Shape`]), each a
//!   bundle of some dozens of continuous filaments. The plies give the
//!   surface its slanting grooves and the outline its slight waves. The
//!   filaments are twisted the other way within the ply, so on the surface
//!   they run nearly along the thread.
//! - **Polyester and rayon** ([`Fibre`]) are built alike and, in 40 weight,
//!   weigh the same. Polyester's filaments are smooth with a high refractive
//!   index, often three-sided to catch the light: brighter, whiter glints.
//!   Viscose rayon's are finely grooved and less twisted: a broader, deeper
//!   sheen in the thread's own colour. Neither is hairy: only thread spun from
//!   short fibres (cotton, spun polyester) is, or thread that has been worn.
//!
//! The picture is a height map ([`draw`]): at each pixel the highest thread,
//! its slope, and the direction of the filaments there. The sheen comes from
//! that direction (Kajiya–Kay); the light is a soft one, as from a window.
//! Zoomed in, the part in view is drawn again at the screen's own resolution,
//! where the filaments themselves can be seen. All on its own thread, sharing
//! the picture out over several more.

use egui::{Color32, ColorImage, Pos2, Rect, Vec2};
use inkstitch_core::geom::PIXELS_PER_MM;
use std::f32::consts::TAU;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;

/// Madeira Polyneon No. 40 (100% polyester; data sheet, 01.2024) and Madeira
/// Classic No. 40 (100% viscose; data sheet): both 2 × 135 dtex.
const DTEX_40: f64 = 2.0 * 135.0;
/// The share of a twisted multifilament thread's cross-section that is fibre.
const PACKING: f64 = 0.65;
/// How much wider a thread lies in a stitch than it is round (it flattens
/// under tension).
const FLATTEN: f64 = 1.65;

/// What the thread is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Fibre {
    #[default]
    Polyester,
    Rayon,
}

/// How a fibre's thread looks. The lobes and shares are set by eye, to what the materials are known for.
struct Look {
    /// g/cm³
    density: f64,
    /// Length of one full turn of the two plies, mm.
    pitch_mm: f32,
    /// Light off the filaments' surface, in the light's colour: how much, and how tight (Kajiya–Kay exponent).
    surface: (f32, i32),
    /// Light that has been through the dyed filaments, in the thread's colour.
    through: (f32, i32),
    /// How unevenly the filaments gleam.
    sparkle: f32,
    /// How deep the lines between filaments are.
    lines: f32,
}

impl Fibre {
    pub const ALL: [Fibre; 2] = [Fibre::Polyester, Fibre::Rayon];

    pub fn name(self) -> &'static str {
        match self {
            Fibre::Polyester => "Polyester",
            Fibre::Rayon => "Rayon",
        }
    }

    pub fn from_name(name: &str) -> Option<Fibre> {
        Fibre::ALL.into_iter().find(|f| f.name() == name)
    }

    fn look(self) -> Look {
        match self {
            Fibre::Polyester => Look { density: 1.38, pitch_mm: 1.9, surface: (0.20, 40), through: (0.50, 10), sparkle: 1.0, lines: 1.0 },
            Fibre::Rayon => Look { density: 1.52, pitch_mm: 2.5, surface: (0.06, 16), through: (0.70, 6), sparkle: 0.55, lines: 0.7 },
        }
    }
}

/// A thread's size as it lies in a stitch.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Thread {
    pub fibre: Fibre,
    /// Diameter of the thread when round, mm.
    pub round_mm: f64,
    /// Width and height of its flattened cross-section, mm.
    pub width_mm: f64,
    pub height_mm: f64,
}

impl Thread {
    /// From the linear density (dtex: grams per 10 km).
    pub fn from_dtex(fibre: Fibre, dtex: f64) -> Thread {
        // fibre cross-section, mm²: (dtex / 10⁴ g/m) / (density g/cm³ · 10³ mm³/cm³ … per metre)
        let solid = dtex / 1e4 / fibre.look().density;
        let bulk = solid / PACKING;
        let round_mm = (4.0 * bulk / std::f64::consts::PI).sqrt();
        let width_mm = round_mm * FLATTEN;
        // the same area as an ellipse of that width
        let height_mm = 4.0 * bulk / (std::f64::consts::PI * width_mm);
        Thread { fibre, round_mm, width_mm, height_mm }
    }

    /// The usual embroidery thread.
    pub fn weight_40(fibre: Fibre) -> Thread {
        Thread::from_dtex(fibre, DTEX_40)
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

/// A close-up: the part of the design in view (design pixels), at this many pixels per mm.
#[derive(Clone, Copy, PartialEq)]
pub struct Detail {
    pub area: Rect,
    pub scale: f32,
}

#[derive(Clone)]
pub struct Job {
    pub key: u64,
    /// The same for jobs with the same stitches, so that they are laid down once.
    pub stitches_key: u64,
    pub segs: Arc<Vec<Seg>>,
    /// The whole design's bounds (design pixels), so the picture does not move
    /// while the stitches are played.
    pub bounds: Rect,
    /// Only this part, closer; else the whole design.
    pub detail: Option<Detail>,
    pub lighting: Lighting,
    pub thread: Thread,
}

pub struct Rendered {
    pub key: u64,
    pub detail: bool,
    pub image: ColorImage,
    /// Where the image lies, in design pixels.
    pub rect: Rect,
}

/// Renders on its own thread, always the latest job asked for (of the whole design first, then of the part in view).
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
                let (mut whole, mut part): (Option<Job>, Option<Job>) = (None, None);
                let mut laid: Option<(u64, Laid)> = None;
                loop {
                    let mut next = if whole.is_none() && part.is_none() {
                        match jobs.recv() {
                            Ok(j) => Some(j),
                            Err(_) => break,
                        }
                    } else {
                        None
                    };
                    while let Some(j) = next.take().or_else(|| jobs.try_recv().ok()) {
                        let slot = if j.detail.is_some() { &mut part } else { &mut whole };
                        *slot = Some(j);
                    }
                    let Some(job) = whole.take().or_else(|| part.take()) else { continue };
                    if laid.as_ref().map(|l| l.0) != Some(job.stitches_key) {
                        laid = Some((job.stitches_key, lay(&job.segs, job.bounds, &job.thread)));
                    }
                    let Some((_, l)) = &laid else { continue };
                    if done.send(draw(&job, l)).is_err() {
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

/// Pixels per mm of the whole design's picture: at most about 2800 across.
pub fn whole_scale(bounds: Rect) -> f32 {
    let area = picture_area(bounds);
    (2800.0 / (area.width().max(area.height()) / PIXELS_PER_MM as f32)).clamp(6.0, 32.0)
}

/// The design with some fabric round it.
pub fn picture_area(bounds: Rect) -> Rect {
    bounds.expand(1.5 * PIXELS_PER_MM as f32)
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

/// How far a stitch keeps to the straight line of a tight string over what is under it (1), rather than sinking onto it (0).
const TAUT: f32 = 0.8;
/// How much of the height of a thread it crosses is left under the one on top: they press into each other.
const PRESS: f32 = 0.8;
/// Piles stop growing here (mm): thread upon thread packs down.
const PILE_MM: f32 = 0.9;
/// The turn from the needle hole onto the surface, mm (of the thread's middle).
const BEND_MM: f32 = 0.13;
/// Along a stitch, the height is kept every so often, mm.
const STEP_MM: f32 = 0.08;

/// Where each stitch lies: the height of its underside along its length, mm above the fabric.
pub struct Laid {
    /// For each stitch, where its heights start (one more at the end).
    starts: Vec<u32>,
    heights: Vec<f32>,
}

/// One stitch, in mm.
#[derive(Clone, Copy)]
struct Line {
    a: [f32; 2],
    d: [f32; 2],
    len: f32,
}

impl Line {
    fn new(seg: &Seg, origin: Pos2) -> Line {
        let mm = PIXELS_PER_MM as f32;
        let (a, v) = ((seg.a - origin) / mm, (seg.b - seg.a) / mm);
        let len = v.length();
        let d = if len > 1e-5 { [v.x / len, v.y / len] } else { [1.0, 0.0] };
        Line { a: [a.x, a.y], d, len }
    }

    /// Along and across the stitch, mm.
    fn local(&self, x: f32, y: f32) -> (f32, f32) {
        let (px, py) = (x - self.a[0], y - self.a[1]);
        (px * self.d[0] + py * self.d[1], py * self.d[0] - px * self.d[1])
    }

    /// Visits the pixels of row `y` (at `s` pixels per mm, `w` across) within `half` mm of the line and `over` mm of its ends.
    fn span(&self, y: usize, s: f32, w: usize, half: f32, over: f32) -> std::ops::Range<usize> {
        let py = (y as f32 + 0.5) / s - self.a[1];
        let (mut lo, mut hi) = (f32::NEG_INFINITY, f32::INFINITY);
        let mut clip = |k: f32, m: f32, min: f32, max: f32| {
            // min ≤ k·x + m ≤ max
            if k.abs() < 1e-6 {
                if m < min || m > max {
                    hi = f32::NEG_INFINITY;
                }
            } else {
                let (p, q) = ((min - m) / k, (max - m) / k);
                lo = lo.max(p.min(q));
                hi = hi.min(p.max(q));
            }
        };
        clip(self.d[0], py * self.d[1], -over, self.len + over);
        clip(-self.d[1], py * self.d[0], -half, half);
        if lo > hi {
            return 0..0;
        }
        let x0 = ((lo + self.a[0]) * s - 0.5).ceil().max(0.0) as usize;
        let x1 = (((hi + self.a[0]) * s - 0.5).floor() + 1.0).clamp(0.0, w as f32) as usize;
        x0..x1.max(x0)
    }

    /// The rows it touches.
    fn rows(&self, s: f32, h: usize, reach: f32) -> std::ops::Range<usize> {
        let (y0, y1) = (self.a[1], self.a[1] + self.d[1] * self.len);
        let lo = ((y0.min(y1) - reach) * s).floor().clamp(0.0, h as f32) as usize;
        let hi = ((y0.max(y1) + reach) * s).ceil().clamp(0.0, h as f32) as usize;
        lo..hi.max(lo)
    }
}

/// Lays the stitches down in the order they are sewn.
pub fn lay(segs: &[Seg], bounds: Rect, thread: &Thread) -> Laid {
    let area = picture_area(bounds);
    let mm = PIXELS_PER_MM as f32;
    let s = (3000.0 / (area.width().max(area.height()) / mm)).clamp(6.0, 14.0);
    let (w, h) = (((area.width() / mm) * s).ceil().max(1.0) as usize, ((area.height() / mm) * s).ceil().max(1.0) as usize);
    let (th, half) = (thread.height_mm as f32, thread.width_mm as f32 / 2.0);
    let mut top = vec![0.0f32; w * h]; // height of what is there, mm
    let mut under = vec![0.0f32; w * h]; // and of its underside
    let mut who = vec![0u32; w * h]; // 1 + the stitch
    let lines: Vec<Line> = segs.iter().map(|g| Line::new(g, area.min)).collect();
    let mut starts = Vec::with_capacity(segs.len() + 1);
    let mut heights: Vec<f32> = Vec::new();
    let mut hull: Vec<usize> = Vec::new();
    let mut rest: Vec<f32> = Vec::new();
    for (k, line) in lines.iter().enumerate() {
        starts.push(heights.len() as u32);
        let count = (line.len / STEP_MM).ceil() as usize + 1;
        let step = line.len / (count - 1).max(1) as f32;
        // what it would rest on
        rest.clear();
        for j in 0..count {
            let t = j as f32 * step;
            let (x, y) = (line.a[0] + line.d[0] * t, line.a[1] + line.d[1] * t);
            let i = ((y * s) as usize).min(h - 1) * w + ((x * s) as usize).min(w - 1);
            let below = who[i] as usize;
            rest.push(if below == 0 {
                0.0
            } else {
                let other = &lines[below - 1];
                let alike = (other.d[0] * line.d[0] + other.d[1] * line.d[1]).abs() > 0.93;
                let z = if alike {
                    // beside it, or squarely on top of it?
                    let on = ((top[i] - under[i]) / th).clamp(0.0, 1.0);
                    under[i] + (top[i] - under[i]) * PRESS * smooth((on - 0.55) / 0.4)
                } else {
                    under[i] + (top[i] - under[i]) * PRESS
                };
                PILE_MM * (1.0 - (-z / PILE_MM).exp())
            });
        }
        // a tight string over that: its upper hull
        hull.clear();
        for j in 0..count {
            while hull.len() >= 2 {
                let (p, q) = (hull[hull.len() - 2], hull[hull.len() - 1]);
                if (rest[q] - rest[p]) * (j - p) as f32 <= (rest[j] - rest[p]) * (q - p) as f32 {
                    hull.pop();
                } else {
                    break;
                }
            }
            hull.push(j);
        }
        let from = heights.len();
        let mut e = 0;
        for j in 0..count {
            while e + 2 < hull.len() && j > hull[e + 1] {
                e += 1;
            }
            let string = if hull.len() < 2 {
                rest[j]
            } else {
                let (p, q) = (hull[e], hull[e + 1]);
                rest[p] + (rest[q] - rest[p]) * (j - p) as f32 / (q - p) as f32
            };
            heights.push(rest[j] + (string - rest[j]) * TAUT);
        }
        // it does not bend sharply
        for _ in 0..6 {
            let mut before = heights[from];
            for j in from + 1..(from + count).saturating_sub(1) {
                let here = heights[j];
                heights[j] = 0.25 * before + 0.5 * here + 0.25 * heights[j + 1];
                before = here;
            }
        }
        for y in line.rows(s, h, half) {
            for x in line.span(y, s, w, half, 0.0) {
                let (t, c) = line.local((x as f32 + 0.5) / s, (y as f32 + 0.5) / s);
                let u = c / half;
                let base = heights[from + ((t / step.max(1e-6)) as usize).min(count - 1)];
                let z = base + th * (0.5 + 0.5 * (1.0 - u * u).max(0.0).sqrt());
                let i = y * w + x;
                if who[i] == 0 || z > top[i] {
                    (top[i], under[i], who[i]) = (z, base, k as u32 + 1);
                }
            }
        }
    }
    starts.push(heights.len() as u32);
    Laid { starts, heights }
}

/// The two plies in a unit cross-section: each a circle of radius `PLY`, `OFF` from the middle. (They are squeezed together: two
/// loose round ones would be 0.5 and 0.5.)
const PLY: f32 = 0.75;
const OFF: f32 = 0.27;
/// The outline is then between `PLY` and `PLY + OFF` wide, as the plies turn; this makes it 1 on average, so that rows cover the
/// fabric as well as threads of the full width do.
const WIDEN: f32 = 1.0 / (PLY + OFF * std::f32::consts::FRAC_2_PI);

/// The surface of a stitch at one point.
struct Shape {
    /// Height above the stitch's underside, mm.
    z: f32,
    /// Its slope along and across the stitch.
    along: f32,
    across: f32,
    /// The ply on top: −1 or 1, and where across it, −1..1.
    ply: f32,
    v: f32,
    /// How deep in the groove between the plies, 0..1.
    groove: f32,
    /// How the ply runs: mm across per mm along.
    drift: f32,
}

struct Section {
    round: f32,
    width: f32,
    th: f32,
    pitch: f32,
}

impl Section {
    /// The surface `t` mm along a stitch `len` mm long and `c` mm across it; `None` beside it. `phase`: where the twist starts.
    fn at(&self, t: f32, c: f32, len: f32, phase: f32) -> Option<Shape> {
        let hh = self.th / 2.0;
        let from_end = t.min(len - t);
        // over the end: up out of the hole and round the bend (the outside of it)
        let r = BEND_MM.min(len * 0.45) + hh;
        let x = ((r - hh - from_end) / r).max(0.0);
        if x >= 1.0 {
            return None;
        }
        let up = (1.0 - x * x).sqrt();
        let drop = r * (1.0 - up);
        let bend = (x / up).min(4.0) * if t < len - t { 1.0 } else { -1.0 };
        // round and narrow in the hole, flat along the way
        let half = 0.5 * WIDEN * (self.round + (self.width - self.round) * smooth((from_end + hh) / 0.3));
        let u = c / half;
        let angle = TAU * t / self.pitch + phase;
        let (sin, cos) = angle.sin_cos();
        let ply = |sign: f32| -> Option<(f32, f32)> {
            let v = (u - sign * OFF * cos) / PLY;
            (v.abs() < 1.0).then(|| (sign * OFF * sin + PLY * (1.0 - v * v).sqrt(), v))
        };
        let (sign, (z, v), other) = match (ply(1.0), ply(-1.0)) {
            (Some(p), Some(q)) => {
                if p.0 >= q.0 {
                    (1.0, p, q.0)
                } else {
                    (-1.0, q, p.0)
                }
            }
            (Some(p), None) => (1.0, p, -1.0),
            (None, Some(q)) => (-1.0, q, -1.0),
            (None, None) => return None,
        };
        let v = v.clamp(-0.96, 0.96);
        let turn = TAU / self.pitch;
        // the ply's middle moves across by −sign·OFF·sin per radian, and up by sign·OFF·cos
        let drift = -sign * OFF * sin * turn * half;
        let side = -v / (1.0 - v * v).sqrt(); // dz/du
        Some(Shape {
            z: hh + hh * z - drop,
            along: hh * (sign * OFF * cos * turn) - side * hh * drift / half + bend,
            across: side * hh / half,
            ply: sign,
            v,
            groove: (1.0 - (z - other) / 0.13).clamp(0.0, 1.0),
            drift,
        })
    }
}

/// Runs `f` on pieces of `rows`, `w` items to a row, on several threads. `f` gets the number of its first row.
fn in_bands<T: Send>(rows: &mut [T], w: usize, f: impl Fn(usize, &mut [T]) + Sync) {
    let workers = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(2, 9) - 1; // (one left for the window)
    let h = rows.len() / w.max(1);
    // more bands than workers, as some hold more thread than others
    let band = h.div_ceil(workers * 6).max(1);
    let queue = std::sync::Mutex::new(rows.chunks_mut(band * w).enumerate());
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| loop {
                let next = queue.lock().ok().and_then(|mut q| q.next());
                let Some((k, rows)) = next else { break };
                f(k * band, rows);
            });
        }
    });
}

/// Lines finer than about two pixels cannot be drawn, only shimmer: how much of detail with `per_mm` lines per mm to show at `s`
/// pixels per mm.
fn resolved(per_mm: f32, s: f32) -> f32 {
    smooth((s / per_mm - 1.4) / 1.6)
}

#[derive(Clone, Copy, Default)]
struct Pixel {
    z: f32,
    /// 1 + the stitch on top.
    who: u32,
}

/// Draws the laid stitches.
pub fn draw(job: &Job, laid: &Laid) -> Rendered {
    let mm = PIXELS_PER_MM as f32; // design pixels per mm
    let whole = picture_area(job.bounds);
    let (area, s) = match job.detail {
        // (a little beyond the view, for shadows from outside it)
        Some(d) => (d.area.expand(0.5 * mm).intersect(whole), d.scale),
        None => (whole, whole_scale(job.bounds)),
    };
    let (w, h) = (((area.width() / mm) * s).ceil().max(1.0) as usize, ((area.height() / mm) * s).ceil().max(1.0) as usize);
    let look = job.thread.fibre.look();
    let section = Section { round: job.thread.round_mm as f32, width: job.thread.width_mm as f32, th: job.thread.height_mm as f32, pitch: look.pitch_mm };
    let (hh, reach) = (section.th / 2.0, section.width / 2.0 * WIDEN * (PLY + OFF));
    let lines: Vec<Line> = job.segs.iter().map(|g| Line::new(g, area.min)).collect();
    let phase = |k: usize| hash(k as i32, 7) * TAU;
    // height of a stitch's underside at `t`, and its slope
    let under = |k: usize, t: f32| -> (f32, f32) {
        let hs = &laid.heights[laid.starts[k] as usize..laid.starts[k + 1] as usize];
        let len = lines[k].len;
        if hs.len() < 2 || len <= 0.0 {
            return (hs.first().copied().unwrap_or(0.0), 0.0);
        }
        let f = (t / len).clamp(0.0, 1.0) * (hs.len() - 1) as f32;
        let i = (f as usize).min(hs.len() - 2);
        let f = f - i as f32;
        // (the slope changes evenly too: steps in it show as patches)
        let rise = |j: usize| (hs[(j + 1).min(hs.len() - 1)] - hs[j.saturating_sub(1)]) / ((j + 1).min(hs.len() - 1) - j.saturating_sub(1)) as f32;
        (hs[i] + (hs[i + 1] - hs[i]) * f, (rise(i) + (rise(i + 1) - rise(i)) * f) * (hs.len() - 1) as f32 / len)
    };

    // ---- the highest thread at each pixel
    let mut map = vec![Pixel::default(); w * h];
    in_bands(&mut map, w, |first, band| {
        let rows = band.len() / w;
        for (k, line) in lines.iter().enumerate() {
            let r = line.rows(s, h, reach);
            for y in r.start.max(first)..r.end.min(first + rows) {
                for x in line.span(y, s, w, reach, hh) {
                    let (t, c) = line.local((x as f32 + 0.5) / s, (y as f32 + 0.5) / s);
                    let Some(shape) = section.at(t, c, line.len, phase(k)) else { continue };
                    let z = under(k, t).0 + shape.z;
                    let p = &mut band[(y - first) * w + x];
                    // (below the fabric it is out of sight)
                    if z > p.z {
                        *p = Pixel { z, who: k as u32 + 1 };
                    }
                }
            }
        }
    });
    let mut around: Vec<f32> = map.iter().map(|p| p.z).collect();
    blur(&mut around, w, h, ((0.12 * s).round() as usize).max(1));

    // ---- light
    let (az, el) = (job.lighting.azimuth.to_radians(), job.lighting.elevation.clamp(5.0, 89.0).to_radians());
    let l = [az.sin() * el.cos(), -az.cos() * el.cos(), el.sin()];
    let hv = unit([l[0], l[1], l[2] + 1.0]);
    let tan_el = el.tan();
    let fabric = linear(job.lighting.fabric);
    let colors: Vec<[f32; 3]> = job.segs.iter().map(|g| linear(g.color)).collect();
    let flat = (l[0] * l[0] + l[1] * l[1]).sqrt().max(1e-6);
    let (lx, ly) = (l[0] / flat, l[1] / flat);
    let shadow_reach = (1.0 * s) as usize; // pixels
    let shadow_step = ((s * 0.045) as usize).max(1);
    // the finest lines that show: single filaments, bundles of a few, and the slow unevenness of a ply
    let (fine, middling) = (resolved(60.0, s), resolved(26.0, s));

    let mut pixels = vec![Color32::BLACK; w * h];
    in_bands(&mut pixels, w, |first, band| {
        for (n, out) in band.iter_mut().enumerate() {
            let (x, y) = (n % w, first + n / w);
            let i = y * w + x;
            let here = map[i];
            // where on the design, mm (so that a close-up shows the same thread as the whole)
            let (gx, gy) = ((x as f32 + 0.5) / s, (y as f32 + 0.5) / s);

            // shadow: does anything rise above the ray towards the light? Softer the further off it is
            let mut dark = 0.0f32;
            for k in (1..=shadow_reach).step_by(shadow_step) {
                let (qx, qy) = (x as f32 + 0.5 + lx * k as f32, y as f32 + 0.5 + ly * k as f32);
                if qx < 0.0 || qy < 0.0 || qx >= w as f32 || qy >= h as f32 {
                    break;
                }
                let away = k as f32 / s;
                let rise = map[qy as usize * w + qx as usize].z - (here.z + away * tan_el);
                dark = dark.max(rise / (0.035 + 0.3 * away));
            }
            let lit = 1.0 - 0.72 * smooth(dark);
            // hollows get less light from all round
            let open = (1.0 - (around[i] - here.z).max(0.0) * 5.5).clamp(0.35, 1.0);

            let c = if here.who > 0 {
                let k = here.who as usize - 1;
                let line = &lines[k];
                let (t, c) = line.local(gx, gy);
                let shape = section.at(t, c, line.len, phase(k)).unwrap_or(Shape { z: 0.0, along: 0.0, across: 0.0, ply: 1.0, v: 0.0, groove: 0.0, drift: 0.0 });
                let slope = under(k, t).1 + shape.along;
                // the filaments: lines round the ply, winding back against the ply's own turn as they go
                let round = shape.v.asin(); // −π/2..π/2
                let own = k as f32 * 7.31 + shape.ply * 3.0;
                let wind = round + t * 0.9;
                let line_at = |per_ply: f32, stretch: f32| {
                    let q = wind * per_ply + own;
                    let r = t * stretch + own * 1.7;
                    (noise(q, r) - 0.5, noise(q + 0.5, r) - noise(q - 0.5, r))
                };
                let (slow, slow_tilt) = line_at(2.6, 0.7);
                let (mid, mid_tilt) = if middling > 0.0 { line_at(7.0, 0.9) } else { (0.0, 0.0) };
                let (thin, thin_tilt) = if fine > 0.0 { line_at(17.0, 1.1) } else { (0.0, 0.0) };
                let tilt = look.lines * (0.30 * slow_tilt + 0.55 * middling * mid_tilt + 0.75 * fine * thin_tilt);
                let hollow = 1.0 + look.lines * (0.22 * slow + 0.42 * middling * mid + 0.55 * fine * thin);
                let across = shape.across + tilt;
                let nrm = unit3(line.d, slope, across);
                // which way they run: with the ply, less their own twist, plus a little waywardness
                let lean = shape.drift - 0.12 + 0.25 * slow + 0.2 * middling * mid;
                let dir = unit([line.d[0] - line.d[1] * lean, line.d[1] + line.d[0] * lean, slope + shape.across * lean]);
                let albedo = colors[k];
                // each end dives into its hole, among the others, out of the light
                let sunk = 0.42 + 0.58 * smooth((t.min(line.len - t) + hh) / 0.3);
                let shut = (1.0 - 0.38 * shape.groove * shape.groove) * hollow.max(0.2) * sunk;
                let ndl = dot(nrm, l);
                let key = ((ndl + 0.3) / 1.3).max(0.0) / ((l[2] + 0.3) / 1.3);
                let light = (0.30 * open + 0.42 * key.min(1.5) * lit) * shut;
                // Kajiya–Kay: bright where the filaments run across the half vector
                let along = dot(dir, hv);
                let ring = (1.0 - along * along).max(0.0);
                let ndh = dot(nrm, hv).max(0.0);
                let surface = look.surface.0 * ring.powi(look.surface.1) * ndh.powi(4);
                let through = look.through.0 * ring.powi(look.through.1) * ndh.powi(2);
                let gleam = lit * open * shut * (1.0 + look.sparkle * (0.9 * slow + 1.1 * middling * mid + 1.3 * fine * thin)).max(0.1);
                [0, 1, 2].map(|ch| albedo[ch] * light + gleam * (surface * (0.35 + 0.65 * albedo[ch].sqrt()) + through * albedo[ch]))
            } else {
                // a soft, looped texture (terry loops are about a millimetre), with its yarn's fibres when close
                let (mx, my) = (gx + (area.min.x - whole.min.x) / mm, gy + (area.min.y - whole.min.y) / mm);
                let bend = 1.5 * noise(mx * 1.1 + 5.0, my * 1.1);
                let v = 0.84 + 0.10 * noise(mx * 1.6, my * 1.6) + 0.07 * noise(mx * 5.0 + 17.0, my * 5.0 - 3.0)
                    + 0.09 * (noise(mx * 9.0 + bend, my * 9.0 - bend) - 0.5)
                    + 0.10 * middling * (noise(mx * 21.0 + 9.0 * bend, my * 13.0 + 31.0) - 0.5)
                    + 0.10 * fine * (noise(mx * 34.0 + 60.0, my * 47.0 - 14.0 * bend) - 0.5);
                [0, 1, 2].map(|ch| fabric[ch] * v * (0.45 * open + 0.50 * lit))
            };
            *out = Color32::from_rgb(to_srgb(c[0]), to_srgb(c[1]), to_srgb(c[2]));
        }
    });
    let rect = Rect::from_min_size(area.min, Vec2::new(w as f32 / s * mm, h as f32 / s * mm));
    Rendered { key: job.key, detail: job.detail.is_some(), image: ColorImage::new([w, h], pixels), rect }
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn unit(v: [f32; 3]) -> [f32; 3] {
    let n = dot(v, v).sqrt().max(1e-9);
    [v[0] / n, v[1] / n, v[2] / n]
}

/// The normal of a surface that rises by `along` along `d` and by `across` across it.
fn unit3(d: [f32; 2], along: f32, across: f32) -> [f32; 3] {
    unit([-(d[0] * along - d[1] * across), -(d[1] * along + d[0] * across), 1.0])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn polyneon_40_is_about_as_thick_as_embroidery_practice_says() {
        let t = Thread::weight_40(Fibre::Polyester);
        // round about 0.2 mm, lying about a third of a millimetre wide
        assert!((0.18..0.22).contains(&t.round_mm), "{t:?}");
        assert!((0.3..0.36).contains(&t.width_mm), "{t:?}");
        assert!((0.1..0.14).contains(&t.height_mm), "{t:?}");
    }

    fn job(segs: Vec<Seg>, lighting: Lighting) -> Job {
        let pts: Vec<Pos2> = segs.iter().flat_map(|s| [s.a, s.b]).collect();
        Job { key: 1, stitches_key: 1, detail: None, bounds: Rect::from_points(&pts), segs: Arc::new(segs), lighting, thread: Thread::weight_40(Fibre::Polyester) }
    }

    fn render(job: &Job) -> Rendered {
        draw(job, &lay(&job.segs, job.bounds, &job.thread))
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

    fn seg(ax: f32, ay: f32, bx: f32, by: f32) -> Seg {
        let mm = PIXELS_PER_MM as f32;
        Seg { a: Pos2::new(ax * mm, ay * mm), b: Pos2::new(bx * mm, by * mm), color: Color32::from_rgb(0, 85, 149) }
    }

    /// A stitch over one crossing thread is held up by it, and runs straight down from there to its ends, as a tight string does.
    #[test]
    fn stitches_bridge_what_they_cross() {
        let segs = vec![seg(3.0, -1.0, 3.0, 1.0), seg(0.0, 0.0, 6.0, 0.0)];
        let thread = Thread::weight_40(Fibre::Polyester);
        let laid = lay(&segs, Rect::from_points(&segs.iter().flat_map(|s| [s.a, s.b]).collect::<Vec<_>>()), &thread);
        let over = &laid.heights[laid.starts[1] as usize..laid.starts[2] as usize];
        let at = |mm: f32| over[(mm / 6.0 * (over.len() - 1) as f32).round() as usize] / thread.height_mm as f32;
        assert!((0.6..=1.0).contains(&at(3.0)), "at the crossing {}", at(3.0));
        assert!((0.3..0.5).contains(&at(1.5)), "halfway to its end {}", at(1.5));
        assert!(at(0.0).abs() < 0.05 && at(6.0).abs() < 0.05);
        // the one beneath lies on the fabric
        assert!(laid.heights[..laid.starts[1] as usize].iter().all(|h| *h == 0.0));
    }

    /// Rows side by side do not climb onto each other.
    #[test]
    fn rows_lie_side_by_side() {
        let segs = rows(0.0, 4.0, false);
        let laid = lay(&segs, Rect::from_min_max(Pos2::ZERO, Pos2::new(4.0 * PIXELS_PER_MM as f32, 4.0 * PIXELS_PER_MM as f32)), &Thread::weight_40(Fibre::Polyester));
        let highest = laid.heights.iter().copied().fold(0.0, f32::max);
        assert!(highest < 0.02, "{highest} mm");
    }

    /// Twisted threads cover the fabric about as well as plain ones of their width would: rows as far apart as a thread is wide just
    /// about meet (this view is used to judge coverage).
    #[test]
    fn coverage_is_that_of_the_threads_width() {
        let thread = Thread::weight_40(Fibre::Polyester);
        let section = Section { round: thread.round_mm as f32, width: thread.width_mm as f32, th: thread.height_mm as f32, pitch: 1.9 };
        // the width at many places along a long stitch
        let widths: Vec<f32> = (0..200)
            .map(|i| (-300..300).filter(|c| section.at(5.0 + i as f32 * 0.019, *c as f32 * 0.001, 20.0, 0.3).is_some()).count() as f32 * 0.001)
            .collect();
        let mean = widths.iter().sum::<f32>() / widths.len() as f32 / thread.width_mm as f32;
        assert!((0.97..1.03).contains(&mean), "{mean} of the width");
    }

    /// A close-up shows the same thing as the whole picture.
    #[test]
    fn close_up_agrees_with_the_whole() {
        let mm = PIXELS_PER_MM as f32;
        let j = job(rows(0.0, 6.0, false), Lighting::default());
        let area = Rect::from_min_max(Pos2::new(2.0 * mm, 2.0 * mm), Pos2::new(4.0 * mm, 4.0 * mm));
        let close = render(&Job { detail: Some(Detail { area, scale: 90.0 }), ..j.clone() });
        let whole = render(&j);
        let mean = |r: &Rendered| {
            let [w, h] = r.image.size();
            let (mut sum, mut n) = (0.0, 0);
            for y in 0..h {
                for x in 0..w {
                    let p = r.rect.min + Vec2::new((x as f32 + 0.5) / w as f32 * r.rect.width(), (y as f32 + 0.5) / h as f32 * r.rect.height());
                    if area.contains(p) {
                        sum += luma(r.image.pixels()[y * w + x]);
                        n += 1;
                    }
                }
            }
            sum / n as f32
        };
        let ratio = mean(&close) / mean(&whole);
        assert!((0.9..1.1).contains(&ratio), "{ratio}");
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
        // just right of the step (light from the left, so in its soft shadow, which is short: the ends bend down), and well away from it
        let beside = mean(&out, 2.05, 2.2) / mean(&one, 2.05, 2.2);
        let away = mean(&out, 3.2, 3.6) / mean(&one, 3.2, 3.6);
        assert!(beside < 0.93, "beside the step {beside:.3} of the brightness without it");
        assert!((0.98..1.02).contains(&away), "away from the step {away:.3}");
    }
}
