//! The stitch simulator canvas: draws the stitch plan up to the playback
//! position, with pan/zoom, object picking and point placement.

use egui::{Color32, Pos2, Rect, Sense, Shape, Stroke, Vec2};
use inkstitch_core::design::Design;
use inkstitch_core::geom::{flatten_with, PIXELS_PER_MM};
use inkstitch_core::plan::StitchPlan;

#[derive(Copy, Clone, PartialEq, Eq)]
pub enum Kind {
    Stitch,
    Jump,
    Trim,
    Stop,
    ColorChange,
}

/// A contiguous stretch of stitches drawn with one pen.
struct Run {
    /// Stitch index range `[start, end]`; the run draws segments
    /// `start-1 → start … end-1 → end` (so `start >= 1`).
    start: usize,
    end: usize,
    color: Color32,
    jump: bool,
    source: u32,
}

/// The stitch plan flattened for drawing.
pub struct FlatPlan {
    pub pos: Vec<Pos2>,
    pub kind: Vec<Kind>,
    pub source: Vec<u32>,
    pub block: Vec<u16>,
    pub colors: Vec<Color32>,
    runs: Vec<Run>,
    pub bounds: Option<Rect>,
}

impl FlatPlan {
    pub fn new(plan: &StitchPlan) -> FlatPlan {
        let n = plan.num_stitches();
        let mut pos = Vec::with_capacity(n);
        let mut kind = Vec::with_capacity(n);
        let mut source = Vec::with_capacity(n);
        let mut block = Vec::with_capacity(n);
        let mut colors = Vec::with_capacity(plan.color_blocks.len());
        for (bi, b) in plan.color_blocks.iter().enumerate() {
            colors.push(Color32::from_rgb(b.color.r, b.color.g, b.color.b));
            for s in &b.stitches {
                pos.push(Pos2::new(s.x as f32, s.y as f32));
                kind.push(if s.jump {
                    Kind::Jump
                } else if s.trim {
                    Kind::Trim
                } else if s.stop {
                    Kind::Stop
                } else if s.color_change {
                    Kind::ColorChange
                } else {
                    Kind::Stitch
                });
                source.push(s.source);
                block.push(bi as u16);
            }
        }
        let mut runs: Vec<Run> = Vec::new();
        let mut after_trim = true; // the move following a trim (or the start) carries no thread
        for i in 0..pos.len() {
            let k = kind[i];
            if i > 0 && matches!(k, Kind::Stitch | Kind::Jump) {
                let jump = k == Kind::Jump || block[i] != block[i - 1];
                let color = colors[block[i] as usize];
                let hidden_move = jump && after_trim;
                match runs.last_mut() {
                    Some(r) if r.end == i - 1 && r.jump == jump && r.color == color && r.source == source[i] && !hidden_move => r.end = i,
                    _ => {
                        if !hidden_move || jump {
                            runs.push(Run { start: i, end: i, color, jump, source: source[i] });
                        }
                    }
                }
            }
            match k {
                Kind::Trim | Kind::ColorChange => after_trim = true,
                Kind::Stitch => after_trim = false,
                _ => {}
            }
        }
        let bounds = (!pos.is_empty()).then(|| Rect::from_points(&pos));
        FlatPlan { pos, kind, source, block, colors, runs, bounds }
    }

    pub fn len(&self) -> usize {
        self.pos.len()
    }

    /// The thread laid down by stitches `[0, upto]`, stitch by stitch, for the
    /// realistic view (jumps and the moves after trims carry no thread).
    pub fn thread_segments(&self, upto: usize) -> Vec<crate::realistic::Seg> {
        let mut out = Vec::new();
        for run in self.runs.iter().filter(|r| !r.jump) {
            if run.start > upto {
                break;
            }
            for i in run.start..=run.end.min(upto) {
                out.push(crate::realistic::Seg { a: self.pos[i - 1], b: self.pos[i], color: run.color });
            }
        }
        out
    }
}

/// Object outlines flattened for the backdrop.
pub struct Outlines {
    pub lines: Vec<(u32, Vec<Pos2>)>,
    pub bounds: Option<Rect>,
}

impl Outlines {
    pub fn new(design: &Design) -> Outlines {
        let mut lines = Vec::new();
        let mut all = Vec::new();
        for (i, o) in design.objects.iter().enumerate() {
            for line in flatten_with(&o.path, 0.25) {
                let pts: Vec<Pos2> = line.iter().map(|p| Pos2::new(p.x as f32, p.y as f32)).collect();
                all.extend_from_slice(&pts);
                lines.push((i as u32, pts));
            }
        }
        let bounds = (!all.is_empty()).then(|| Rect::from_points(&all));
        Outlines { lines, bounds }
    }
}

/// A draggable point of the satin overlay.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Handle {
    /// Shape satin end position `a0, a1, b0, b1`.
    End(usize),
    /// A data rung's end on rail 1 / rail 2.
    RungA(usize),
    RungB(usize),
}

#[derive(Copy, Clone, Debug)]
pub enum HandleEvent {
    Start(Handle),
    Drag(Handle, Pos2),
    Release(Handle, Pos2),
    /// Right-click on a handle.
    Remove(Handle),
}

pub struct OverlayRung {
    pub a: Pos2,
    pub b: Pos2,
    /// Index into the object's data rungs (editable), if it is one.
    pub data: Option<usize>,
    /// Made by Ink/Stitch rather than drawn or set by the user.
    pub implicit: bool,
    pub ignored: bool,
}

/// How the selected satin is put together, in design space.
pub struct Overlay {
    pub rails: Vec<Vec<Pos2>>,
    pub rungs: Vec<OverlayRung>,
    /// Shape satin end positions on the outline: a0, a1, b0, b1.
    pub ends: Option<[Pos2; 4]>,
}

const RAIL1: Color32 = Color32::from_rgb(0, 175, 210);
const RAIL2: Color32 = Color32::from_rgb(245, 145, 40);
const RUNG: Color32 = Color32::from_rgb(60, 200, 90);
const ENDS: Color32 = Color32::from_rgb(190, 90, 255);

pub struct View {
    /// Screen pixels per design pixel.
    pub zoom: f32,
    /// Design-space point shown at the canvas centre.
    pub center: Pos2,
    pub needs_fit: bool,
    /// The canvas size the view was fitted to, until it is moved by hand: while set, a canvas that changes size
    /// (panels taking their width, a resized window) is fitted again.
    pub fitted_to: Option<egui::Vec2>,
    pub show_jumps: bool,
    pub show_points: bool,
    pub show_outlines: bool,
    pub show_hoop: bool,
    /// Index into [`HOOPS`], or `None` to pick the smallest of `hoops` that fits.
    pub hoop: Option<usize>,
    pub hoops: OwnedHoops,
    pub dim_unselected: bool,
    pub show_guides: bool,
    pub show_commands: bool,
    /// Mark where the needle is (off for pictures of the app).
    pub show_needle: bool,
    /// Drawn thread width in mm. Ink/Stitch's simulator draws 0.1 mm lines by
    /// default (setting `simulator_line_width`, 0.03–2 mm), so stitch paths stay
    /// visible; real thread is ~0.4 mm, which makes a fill look solid.
    pub line_width_mm: f32,
    /// The overlay handle being dragged.
    pub active_handle: Option<Handle>,
    /// Show the realistic view (threads of their real size, relief and sheen)
    /// instead of drawn lines.
    pub realistic: bool,
    pub lighting: crate::realistic::Lighting,
    pub fibre: crate::realistic::Fibre,
    /// Look here next time the design is fitted to the window: x, y (from its top left corner) and width, mm.
    pub close_up: Option<[f32; 3]>,
}

/// Ink/Stitch's default and range for the simulator's line width, in mm.
pub const LINE_WIDTH_DEFAULT_MM: f32 = 0.1;
pub const LINE_WIDTH_RANGE_MM: std::ops::RangeInclusive<f32> = 0.03..=2.0;

impl Default for View {
    fn default() -> Self {
        View {
            zoom: 2.0,
            center: Pos2::ZERO,
            needs_fit: true,
            fitted_to: None,
            show_jumps: true,
            show_points: false,
            show_outlines: true,
            show_hoop: true,
            hoop: None,
            hoops: all_hoops(),
            dim_unselected: true,
            show_guides: true,
            show_commands: true,
            show_needle: true,
            line_width_mm: LINE_WIDTH_DEFAULT_MM,
            active_handle: None,
            realistic: false,
            lighting: Default::default(),
            fibre: Default::default(),
            close_up: None,
        }
    }
}

pub struct CanvasOutput {
    /// Design-space position of a primary click on the canvas (not a drag).
    pub clicked: Option<Pos2>,
    pub hover: Option<Pos2>,
    pub handle_events: Vec<HandleEvent>,
    /// Index of a trim / stop / colour change stitch, or of a jump stitch, under the pointer.
    pub hovered_stitch: Option<usize>,
    pub response: egui::Response,
}

fn segment_distance(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    let ab = b - a;
    let len2 = ab.length_sq();
    let t = if len2 > 0.0 { ((p - a).dot(ab) / len2).clamp(0.0, 1.0) } else { 0.0 };
    p.distance(a + ab * t)
}

/// A point and direction at fraction `f` along a polyline.
fn along(pts: &[Pos2], f: f32) -> Option<(Pos2, Vec2)> {
    let total: f32 = pts.windows(2).map(|w| w[0].distance(w[1])).sum();
    if total <= 0.0 {
        return None;
    }
    let mut d = f * total;
    for w in pts.windows(2) {
        let l = w[0].distance(w[1]);
        if d <= l && l > 0.0 {
            return Some((w[0] + (w[1] - w[0]) * (d / l), (w[1] - w[0]) / l));
        }
        d -= l;
    }
    None
}

fn handles(o: &Overlay) -> Vec<(Handle, Pos2)> {
    let mut out = Vec::new();
    if let Some(e) = o.ends {
        for (i, p) in e.iter().enumerate() {
            // a point end shows one handle
            if (i == 1 && p.distance(e[0]) < 1e-3) || (i == 3 && p.distance(e[2]) < 1e-3) {
                continue;
            }
            out.push((Handle::End(i), *p));
        }
    }
    for r in &o.rungs {
        if let Some(i) = r.data {
            out.push((Handle::RungA(i), r.a));
            out.push((Handle::RungB(i), r.b));
        }
    }
    out
}

/// Common embroidery hoops: (name, sewing field width, height) in mm.
pub const HOOPS: [(&str, f32, f32); 12] = [
    ("50 × 50 mm", 50.0, 50.0),
    ("100 × 40 mm", 100.0, 40.0),
    ("100 × 100 mm (4 × 4 in)", 100.0, 100.0),
    ("126 × 110 mm", 126.0, 110.0),
    ("130 × 180 mm (5 × 7 in)", 130.0, 180.0),
    ("140 × 140 mm", 140.0, 140.0),
    ("140 × 200 mm", 140.0, 200.0),
    ("160 × 260 mm (6 × 10 in)", 160.0, 260.0),
    ("200 × 200 mm (8 × 8 in)", 200.0, 200.0),
    ("200 × 280 mm (8 × 11 in)", 200.0, 280.0),
    ("200 × 360 mm (8 × 14 in)", 200.0, 360.0),
    ("270 × 410 mm (10⅝ × 16 in)", 270.0, 410.0),
];

/// Which of [`HOOPS`] the user has.
pub type OwnedHoops = [bool; HOOPS.len()];

pub fn all_hoops() -> OwnedHoops {
    [true; HOOPS.len()]
}

/// Kept as "50x50 100x40 …", so the list above can change.
pub fn hoops_to_string(owned: &OwnedHoops) -> String {
    let sizes: Vec<String> = HOOPS.iter().zip(owned).filter(|(_, o)| **o).map(|((_, w, h), _)| format!("{w}x{h}")).collect();
    sizes.join(" ")
}

pub fn parse_hoops(text: &str) -> OwnedHoops {
    let sizes: Vec<&str> = text.split_whitespace().collect();
    HOOPS.map(|(_, w, h)| sizes.contains(&format!("{w}x{h}").as_str()))
}

/// The smallest hoop (by area) whose field holds a design of the given size
/// in mm, of those the user has, trying both orientations of non-square hoops.
pub fn smallest_fitting_hoop(w: f32, h: f32, owned: &OwnedHoops) -> Option<usize> {
    let mut best: Option<usize> = None;
    for (i, (_, hw, hh)) in HOOPS.iter().enumerate().filter(|(i, _)| owned[*i]) {
        let fits = (w <= *hw && h <= *hh) || (w <= *hh && h <= *hw);
        if fits && best.map(|b| hw * hh < HOOPS[b].1 * HOOPS[b].2).unwrap_or(true) {
            best = Some(i);
        }
    }
    best
}

#[allow(clippy::too_many_arguments)]
pub fn canvas(
    ui: &mut egui::Ui,
    view: &mut View,
    flat: Option<&FlatPlan>,
    outlines: Option<&Outlines>,
    position: f32,
    selected: &[u32],
    markers: &[(Pos2, &str)],
    placing: Option<&str>,
    overlay: Option<&Overlay>,
    realistic: &[(egui::TextureId, Rect)],
) -> CanvasOutput {
    let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
    let mut handle_events = Vec::new();
    let painter = ui.painter_at(rect);
    let dark = ui.visuals().dark_mode;
    let bg = if dark { Color32::from_gray(38) } else { Color32::from_gray(236) };
    painter.rect_filled(rect, 0.0, bg);

    let content = match (flat.and_then(|f| f.bounds), outlines.and_then(|o| o.bounds)) {
        (Some(a), Some(b)) => Some(a.union(b)),
        (a, b) => a.or(b),
    };
    if view.needs_fit || view.fitted_to.is_some_and(|size| (size - rect.size()).length() > 1.0) {
        if let Some(b) = content {
            let margin = 0.88;
            let zx = rect.width() * margin / b.width().max(1.0);
            let zy = rect.height() * margin / b.height().max(1.0);
            view.zoom = zx.min(zy).clamp(0.05, 200.0);
            view.center = b.center();
            view.needs_fit = false;
            view.fitted_to = Some(rect.size());
            if let Some([x, y, width]) = view.close_up {
                let mm = PIXELS_PER_MM as f32;
                view.zoom = rect.width() / (width.max(0.1) * mm);
                view.center = b.min + Vec2::new(x, y) * mm;
            }
        }
    }

    // ---- overlay handles (before navigation, so grabbing a handle does not pan)
    {
        let zoom = view.zoom;
        let center = view.center;
        let to_screen = move |p: Pos2| rect.center() + (p - center) * zoom;
        let to_design = move |p: Pos2| center + (p - rect.center()) / zoom;
        let hit = |p: Pos2| -> Option<Handle> {
            let o = overlay.filter(|_| view.show_guides)?;
            handles(o).into_iter().map(|(h, q)| (h, to_screen(q).distance(p))).filter(|(_, d)| *d <= 9.0).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(h, _)| h)
        };
        if response.drag_started_by(egui::PointerButton::Primary) {
            if let Some(h) = response.interact_pointer_pos().and_then(hit) {
                view.active_handle = Some(h);
                handle_events.push(HandleEvent::Start(h));
            }
        }
        if let Some(h) = view.active_handle {
            if let Some(p) = response.interact_pointer_pos() {
                if response.drag_stopped() {
                    handle_events.push(HandleEvent::Release(h, to_design(p)));
                    view.active_handle = None;
                } else if response.dragged() {
                    handle_events.push(HandleEvent::Drag(h, to_design(p)));
                }
            } else if !response.dragged() {
                view.active_handle = None;
            }
        }
        if response.secondary_clicked() {
            if let Some(h) = response.interact_pointer_pos().and_then(hit) {
                handle_events.push(HandleEvent::Remove(h));
            }
        }
        if view.active_handle.is_some() || response.hover_pos().and_then(hit).is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        }
    }

    // ---- navigation
    let grabbing = view.active_handle.is_some();
    if response.dragged_by(egui::PointerButton::Secondary) || response.dragged_by(egui::PointerButton::Middle) || (response.dragged() && placing.is_none() && !grabbing) {
        view.center -= response.drag_delta() / view.zoom;
        view.fitted_to = None;
    }
    if response.hovered() {
        let (scroll, pinch, pointer) = ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta(), i.pointer.hover_pos()));
        let mut factor = pinch;
        let cmd = ui.input(|i| i.modifiers.command);
        if cmd {
            factor *= (scroll.y * 0.01).exp();
        } else if scroll != Vec2::ZERO && pinch == 1.0 {
            view.center -= scroll / view.zoom;
            view.fitted_to = None;
        }
        if factor != 1.0 {
            if let Some(p) = pointer {
                // keep the design point under the cursor fixed
                let before = view.center + (p - rect.center()) / view.zoom;
                view.zoom = (view.zoom * factor).clamp(0.05, 400.0);
                view.center = before - (p - rect.center()) / view.zoom;
                view.fitted_to = None;
            }
        }
    }
    let zoom = view.zoom;
    let center = view.center;
    let to_screen = move |p: Pos2| rect.center() + (p - center) * zoom;
    let to_design = move |p: Pos2| center + (p - rect.center()) / zoom;

    // ---- hoop
    if view.show_hoop {
        if let Some(b) = flat.and_then(|f| f.bounds).or(content) {
            let k = PIXELS_PER_MM as f32;
            let (w_mm, h_mm) = (b.width() / k, b.height() / k);
            let chosen = view.hoop.or_else(|| smallest_fitting_hoop(w_mm, h_mm, &view.hoops)).or_else(|| view.hoops.iter().rposition(|o| *o)).unwrap_or(HOOPS.len() - 1);
            let (name, mut hw, mut hh) = HOOPS[chosen];
            // turn a non-square hoop to suit the design
            if (w_mm > hw || h_mm > hh) && w_mm <= hh && h_mm <= hw || (hw != hh && (w_mm > h_mm) != (hw > hh) && w_mm <= hh && h_mm <= hw) {
                std::mem::swap(&mut hw, &mut hh);
            }
            let fits = w_mm <= hw && h_mm <= hh;
            let half = Vec2::new(hw * k / 2.0, hh * k / 2.0);
            let hoop = Rect::from_min_max(to_screen(b.center() - half), to_screen(b.center() + half));
            let color = if fits { Color32::from_gray(if dark { 90 } else { 170 }) } else { Color32::from_rgb(220, 80, 60) };
            painter.rect_stroke(hoop, 6.0, Stroke::new(1.0, color), egui::StrokeKind::Middle);
            let label = if fits { format!("hoop {name}") } else { format!("design ({w_mm:.0} × {h_mm:.0} mm) does not fit the {name} hoop") };
            let anchor = Pos2::new(hoop.left().max(rect.left()) + 6.0, hoop.top().max(rect.top()) + 4.0);
            painter.text(anchor, egui::Align2::LEFT_TOP, label, egui::FontId::proportional(11.0), color);
        }
    }

    // ---- outlines
    if view.show_outlines {
        if let Some(o) = outlines {
            let base = if dark { Color32::from_gray(80) } else { Color32::from_gray(190) };
            let hi = Color32::from_rgb(64, 140, 255);
            for (idx, pts) in &o.lines {
                let is_sel = selected.contains(idx);
                let stroke = if is_sel { Stroke::new(1.5, hi) } else { Stroke::new(1.0, base) };
                painter.add(Shape::line(pts.iter().map(|p| to_screen(*p)).collect(), stroke));
            }
        }
    }

    // ---- the realistic view, rendered elsewhere: drawn in place of the threads
    if view.realistic && flat.is_some() {
        if realistic.is_empty() {
            painter.text(rect.center(), egui::Align2::CENTER_CENTER, "Rendering…", egui::FontId::proportional(14.0), Color32::GRAY);
        }
        for (tex, r) in realistic {
            painter.image(*tex, Rect::from_min_max(to_screen(r.min), to_screen(r.max)), Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
        }
    }

    // ---- stitches
    if let Some(f) = flat {
        let upto = position.floor() as usize; // stitches [0, upto] are sewn
        let frac = position - position.floor();
        // never thinner than a screen pixel, so zoomed-out designs stay visible
        let thread_w = (view.line_width_mm * PIXELS_PER_MM as f32 * zoom).max(1.0);
        let any_selected = !selected.is_empty() && view.dim_unselected;
        let visible = rect.expand(40.0);
        for run in &f.runs {
            if run.start > upto + 1 {
                break;
            }
            if run.jump && !view.show_jumps || !run.jump && view.realistic {
                continue;
            }
            let end = run.end.min(upto);
            let mut pts: Vec<Pos2> = Vec::with_capacity(end + 2 - run.start.min(end + 1));
            if end >= run.start {
                pts.extend(f.pos[run.start - 1..=end].iter().map(|p| to_screen(*p)));
            } else {
                pts.push(to_screen(f.pos[run.start - 1]));
            }
            // partially sewn next stitch
            if end < run.end && end + 1 == upto + 1 && frac > 0.0 {
                let a = f.pos[end.max(run.start - 1)];
                let b = f.pos[end.max(run.start - 1) + 1];
                pts.push(to_screen(a + (b - a) * frac));
            }
            if pts.len() < 2 || !pts.iter().any(|p| visible.contains(*p)) && !Rect::from_points(&pts).intersects(visible) {
                continue;
            }
            let dim = any_selected && !selected.contains(&run.source);
            let stroke = if run.jump {
                Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 70, 160, if dim { 50 } else { 150 }))
            } else {
                let c = if dim { run.color.gamma_multiply(0.25) } else { run.color };
                Stroke::new(thread_w, c)
            };
            if view.show_points && !run.jump && zoom > 3.0 {
                let dot = if dark { Color32::from_white_alpha(200) } else { Color32::from_black_alpha(200) };
                for p in &pts {
                    if visible.contains(*p) {
                        painter.circle_filled(*p, (thread_w * 0.35).max(1.2), dot);
                    }
                }
            }
            painter.add(Shape::line(pts, stroke));
        }
        // needle
        if view.show_needle && upto < f.len() && f.len() > 0 {
            let here = if upto + 1 < f.len() { f.pos[upto] + (f.pos[upto + 1] - f.pos[upto]) * frac } else { f.pos[upto] };
            let p = to_screen(here);
            let c = if dark { Color32::WHITE } else { Color32::BLACK };
            painter.line_segment([p - Vec2::new(9.0, 0.0), p + Vec2::new(9.0, 0.0)], Stroke::new(1.0, c));
            painter.line_segment([p - Vec2::new(0.0, 9.0), p + Vec2::new(0.0, 9.0)], Stroke::new(1.0, c));
            painter.circle_stroke(p, 4.0, Stroke::new(1.0, c));
        }
    }

    // ---- trims, stops and colour changes; hover over those and over jumps
    let mut hovered_stitch = None;
    if let Some(f) = flat {
        let upto = (position.floor() as usize).min(f.len().saturating_sub(1));
        let pointer = response.hover_pos();
        let mut best = 7.0f32;
        // `upto` is 0 for an empty plan, so bound by the length, not `..=upto`.
        for i in 0..f.len().min(upto + 1) {
            let k = f.kind[i];
            if k == Kind::Stitch {
                continue;
            }
            let p = to_screen(f.pos[i]);
            if k == Kind::Jump {
                if view.show_jumps && i > 0 {
                    if let Some(q) = pointer {
                        let d = segment_distance(q, to_screen(f.pos[i - 1]), p);
                        if d < best {
                            best = d;
                            hovered_stitch = Some(i);
                        }
                    }
                }
                continue;
            }
            if !view.show_commands || !rect.contains(p) {
                continue;
            }
            let color = match k {
                Kind::Trim => Color32::from_rgb(235, 60, 60),
                Kind::Stop => Color32::from_rgb(240, 200, 40),
                _ => Color32::from_rgb(150, 150, 150),
            };
            painter.circle_filled(p, 5.5, color);
            painter.circle_stroke(p, 5.5, Stroke::new(1.0, Color32::BLACK));
            if k == Kind::Trim {
                // a small cross: "cut"
                let d = 3.0;
                painter.line_segment([p + Vec2::new(-d, -d), p + Vec2::new(d, d)], Stroke::new(1.5, Color32::WHITE));
                painter.line_segment([p + Vec2::new(-d, d), p + Vec2::new(d, -d)], Stroke::new(1.5, Color32::WHITE));
            }
            if let Some(q) = pointer {
                let d = q.distance(p);
                if d < best + 2.0 {
                    best = d;
                    hovered_stitch = Some(i);
                }
            }
        }
    }

    // ---- satin overlay
    if let Some(o) = overlay.filter(|_| view.show_guides) {
        let shadow = Color32::from_black_alpha(140);
        for (ri, rail) in o.rails.iter().enumerate() {
            let color = if ri == 0 { RAIL1 } else { RAIL2 };
            let pts: Vec<Pos2> = rail.iter().map(|p| to_screen(*p)).collect();
            painter.add(Shape::line(pts.clone(), Stroke::new(4.0, shadow)));
            painter.add(Shape::line(pts.clone(), Stroke::new(2.0, color)));
            // direction chevrons
            for f in [0.25f32, 0.5, 0.75] {
                if let Some((p, dir)) = along(&pts, f) {
                    let n = Vec2::new(-dir.y, dir.x);
                    let tip = p + dir * 5.0;
                    painter.add(Shape::line(vec![tip - dir * 9.0 + n * 5.0, tip, tip - dir * 9.0 - n * 5.0], Stroke::new(2.0, color)));
                }
            }
        }
        for r in &o.rungs {
            let (a, b) = (to_screen(r.a), to_screen(r.b));
            let color = if r.ignored { Color32::from_rgb(235, 60, 60) } else { RUNG };
            if r.implicit {
                // dashed: made by Ink/Stitch, not by you
                let len = a.distance(b);
                let steps = (len / 6.0).ceil().max(1.0) as usize;
                for s in (0..steps).step_by(2) {
                    let t0 = s as f32 / steps as f32;
                    let t1 = ((s + 1) as f32 / steps as f32).min(1.0);
                    painter.line_segment([a + (b - a) * t0, a + (b - a) * t1], Stroke::new(1.5, color));
                }
            } else {
                painter.line_segment([a, b], Stroke::new(3.5, shadow));
                painter.line_segment([a, b], Stroke::new(2.0, color));
            }
            if r.data.is_some() {
                for p in [a, b] {
                    painter.circle_filled(p, 4.5, Color32::WHITE);
                    painter.circle_stroke(p, 4.5, Stroke::new(2.0, color));
                }
            }
        }
        // ends A and B
        if let (Some(r1), Some(r2)) = (o.rails.first(), o.rails.get(1)) {
            let label_at = |p: Pos2, other: Pos2, text: &str| {
                let away = (p - other).normalized() * 14.0;
                painter.text(to_screen(p) + away, egui::Align2::CENTER_CENTER, text, egui::FontId::proportional(13.0), ENDS);
            };
            if let (Some(s1), Some(s2), Some(e1), Some(e2)) = (r1.first(), r2.first(), r1.last(), r2.last()) {
                let start = Pos2::new((s1.x + s2.x) / 2.0, (s1.y + s2.y) / 2.0);
                let end = Pos2::new((e1.x + e2.x) / 2.0, (e1.y + e2.y) / 2.0);
                label_at(start, end, "A");
                label_at(end, start, "B");
            }
        }
        for (h, p) in handles(o) {
            if let Handle::End(_) = h {
                let r = Rect::from_center_size(to_screen(p), Vec2::splat(9.0));
                painter.rect_filled(r, 1.5, Color32::WHITE);
                painter.rect_stroke(r, 1.5, Stroke::new(2.0, ENDS), egui::StrokeKind::Middle);
            }
        }
    }

    // ---- command markers
    for (p, label) in markers {
        let s = to_screen(*p);
        painter.circle_filled(s, 5.0, Color32::from_rgb(255, 170, 0));
        painter.circle_stroke(s, 5.0, Stroke::new(1.0, Color32::BLACK));
        painter.text(s + Vec2::new(8.0, -8.0), egui::Align2::LEFT_BOTTOM, *label, egui::FontId::proportional(11.0), Color32::from_rgb(255, 170, 0));
    }

    if let Some(what) = placing {
        painter.text(
            rect.center_top() + Vec2::new(0.0, 10.0),
            egui::Align2::CENTER_TOP,
            format!("Click to place the {what} · Esc to cancel"),
            egui::FontId::proportional(13.0),
            Color32::from_rgb(255, 170, 0),
        );
        ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
    }

    CanvasOutput {
        clicked: response.clicked().then(|| response.interact_pointer_pos()).flatten().map(to_design),
        hover: response.hover_pos().map(to_design),
        handle_events,
        hovered_stitch,
        response,
    }
}

/// Index of the stitch nearest to `p` (design space) among those already
/// sewn, within `max_dist` design pixels.
pub fn pick(flat: &FlatPlan, p: Pos2, upto: usize, max_dist: f32) -> Option<usize> {
    let mut best = None;
    let mut best_d = max_dist * max_dist;
    for (i, q) in flat.pos.iter().enumerate().take(upto + 1) {
        if flat.kind[i] != Kind::Stitch {
            continue;
        }
        let d = q.distance_sq(p);
        if d < best_d {
            best_d = d;
            best = Some(i);
        }
    }
    best
}
