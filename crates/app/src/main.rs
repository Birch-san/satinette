//! Satinette: the window beside Affinity.
//!
//! Sits beside Affinity: follows the document and selection through
//! Affinity's scripting server, edits embroidery parameters (stored on the
//! objects in the Affinity document), simulates the stitch-out live, and
//! exports machine files.

// No console window behind the app on Windows.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod inspector;
mod palettes;
mod realistic;
mod simulator;
mod workers;

use egui::{Color32, Pos2, RichText};
use inkstitch_core::design::{Design, SourceObject};
use inkstitch_core::elements::explain::ObjectReport;
use inkstitch_core::elements::satin::{shape, RungSource, SatinInfo};
use inkstitch_core::elements::ElementKind;
use inkstitch_core::geom::PIXELS_PER_MM;
use inkstitch_core::{prepare, Point};
use simulator::{FlatPlan, Handle, HandleEvent, Outlines, Overlay, OverlayRung, View};
use std::path::PathBuf;
use std::sync::Arc;
use workers::{Bridge, BridgeCommand, BridgeEvent, ConnectionStatus, Engine, PlanResult};

const POSITION_COMMANDS: [(&str, &str); 3] =
    [("starting_point", "start point"), ("ending_point", "end point"), ("target_point", "target point")];

/// Where an auto-route starts and ends: on one object of the group.
const ROUTE_COMMANDS: [(&str, &str); 2] = [("autoroute_start", "route start"), ("autoroute_end", "route end")];

fn command_label(name: &str) -> Option<&'static str> {
    POSITION_COMMANDS.iter().chain(&ROUTE_COMMANDS).find(|(n, _)| *n == name).map(|(_, l)| *l)
}

/// Placing a rung by clicking on the canvas (alongside the position commands).
const PLACE_RUNG: &str = "rung";

/// A drag of a satin overlay handle, with the geometry as it was when it started.
struct DragState {
    handle: Handle,
    /// Move both ends of a point end together.
    pair: bool,
    ring: Option<shape::Ring>,
    rails: Vec<Vec<Point>>,
    ends: Option<[f64; 4]>,
    rungs: Vec<(f64, f64)>,
}

fn to_point(p: Pos2) -> Point {
    Point::new(p.x as f64, p.y as f64)
}

fn to_pos(p: Point) -> Pos2 {
    Pos2::new(p.x as f32, p.y as f32)
}

/// Fraction of the polyline's length of the point on it nearest to `p`.
fn fraction_along(line: &[Point], p: Point) -> f64 {
    let len = inkstitch_core::utils::geometry::line_length(line);
    if len > 0.0 {
        (inkstitch_core::geom::project(line, p) / len).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

#[derive(Clone, PartialEq)]
enum Source {
    None,
    Affinity,
    File(PathBuf),
}

struct App {
    engine: Engine,
    bridge: Bridge,
    connection: ConnectionStatus,
    live: bool,

    source: Source,
    design: Arc<Design>,
    revision: u64,
    outlines: Option<Outlines>,
    hidden_count: usize,

    result: Option<PlanResult>,
    flat: Option<FlatPlan>,
    generating: bool,

    selection: Vec<String>,
    inspector: inspector::InspectorState,
    view: View,
    /// Playback position in stitches.
    position: f32,
    /// Where playback stands when a design opens (the end; for pictures of the app, `--sewn`).
    opens_at: f32,
    playing: bool,
    /// Stitches per second.
    speed: f32,
    /// A position command waiting for a click on the canvas.
    placing: Option<&'static str>,
    message: Option<(String, bool)>,
    always_on_top: bool,
    export_format: emb_formats::Format,
    /// The machine's embroidery speed, for the time estimate (stitches a minute).
    machine_speed: f64,
    /// `--screenshot PATH`: save a picture of the window once the design has
    /// been generated, then quit (used to check the UI without a display grab).
    screenshot: Option<PathBuf>,
    frames_since_ready: u32,
    /// Design-wide settings per document (Affinity has nowhere to keep
    /// document-level embroidery settings, so they are remembered here).
    doc_settings: std::collections::HashMap<String, inkstitch_core::Metadata>,
    doc_key: String,
    drag: Option<DragState>,
    /// The realistic view: its renderer, the latest picture and where it
    /// lies (design pixels), and which request was sent / is shown.
    renderer: realistic::Renderer,
    realistic_tex: Option<(egui::TextureHandle, egui::Rect)>,
    realistic_sent: Option<u64>,
    realistic_shown: Option<u64>,
    /// Zoomed in: the part in view, drawn at the screen's resolution, with what it was asked for and since when.
    detail_tex: Option<(egui::TextureHandle, egui::Rect)>,
    detail_wanted: Option<(u64, std::time::Instant)>,
    detail_sent: Option<u64>,
    detail_shown: Option<u64>,
    realistic_segs: Option<(u64, Arc<Vec<realistic::Seg>>)>,
    /// Bumped whenever a new stitch plan arrives.
    plan_generation: u64,
}

impl App {
    fn new(
        cc: &eframe::CreationContext<'_>,
        open: Option<PathBuf>,
        screenshot: Option<PathBuf>,
        select: Option<usize>,
        flags: (bool, bool, Option<inkstitch_core::design::Basting>),
        line_width: Option<f32>,
        realistic: bool,
        connect: bool,
    ) -> App {
        let ctx = cc.egui_ctx.clone();
        let stored = |k: &str| cc.storage.and_then(|s| s.get_string(k));
        let mut lighting = realistic::Lighting::default();
        if let Some(v) = stored("light_azimuth").and_then(|t| t.parse::<f32>().ok()) {
            lighting.azimuth = v;
        }
        if let Some(v) = stored("light_elevation").and_then(|t| t.parse::<f32>().ok()) {
            lighting.elevation = v;
        }
        if let Some(c) = stored("fabric_colour").and_then(|t| inkstitch_core::design::Color::from_hex(&t)) {
            lighting.fabric = Color32::from_rgb(c.r, c.g, c.b);
        }
        // (screenshots for checking the UI show what their arguments ask for, not the remembered view)
        let realistic = realistic || (screenshot.is_none() && stored("realistic").as_deref() == Some("true"));
        let mut app = App {
            engine: Engine::spawn(ctx.clone()),
            renderer: realistic::Renderer::new(ctx.clone()),
            realistic_tex: None,
            realistic_sent: None,
            realistic_shown: None,
            detail_tex: None,
            detail_wanted: None,
            detail_sent: None,
            detail_shown: None,
            realistic_segs: None,
            plan_generation: 0,
            bridge: if connect { Bridge::spawn(ctx) } else { Bridge::disconnected() },
            connection: ConnectionStatus::Connecting,
            live: true,
            source: Source::None,
            design: Arc::new(Design::default()),
            revision: 0,
            outlines: None,
            hidden_count: 0,
            result: None,
            flat: None,
            generating: false,
            selection: Vec::new(),
            inspector: Default::default(),
            view: View {
                line_width_mm: line_width
                    .or(cc.storage.and_then(|s| s.get_string("line_width_mm")).and_then(|t| t.parse::<f32>().ok()))
                    .filter(|w| simulator::LINE_WIDTH_RANGE_MM.contains(w))
                    .unwrap_or(simulator::LINE_WIDTH_DEFAULT_MM),
                realistic,
                lighting,
                fibre: stored("fibre").and_then(|t| realistic::Fibre::from_name(&t)).unwrap_or_default(),
                hoops: stored("hoops").map_or_else(simulator::all_hoops, |t| simulator::parse_hoops(&t)),
                ..View::default()
            },
            position: f32::MAX,
            opens_at: f32::MAX,
            playing: false,
            speed: 400.0,
            placing: None,
            message: None,
            always_on_top: false,
            export_format: stored("export_format").and_then(|t| emb_formats::Format::from_extension(&t)).unwrap_or(emb_formats::Format::Pes),
            machine_speed: stored("machine_speed").and_then(|t| t.parse().ok()).filter(|v| MACHINE_SPEEDS.contains(v)).unwrap_or(MACHINE_SPEED_DEFAULT),
            screenshot,
            frames_since_ready: 0,
            doc_settings: cc.storage.and_then(|s| s.get_string("doc_settings")).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default(),
            doc_key: String::new(),
            drag: None,
        };
        if let Some(path) = open {
            app.open_file(path);
            if flags.0 || flags.1 || flags.2.is_some() {
                app.set_metadata(|m| {
                    m.knockout |= flags.0;
                    m.auto_order |= flags.1;
                    if let Some(b) = flags.2 {
                        m.basting = b;
                    }
                });
            }
        }
        if let Some(o) = select.and_then(|i| app.design.objects.get(i)) {
            app.selection = vec![o.id.clone()];
        }
        app
    }

    fn set_design(&mut self, mut design: Design, refit: bool) {
        // objects carrying lettering: lay out their text in its font
        svg_input::lettering::attach(&mut design);
        self.design = Arc::new(design);
        self.revision += 1;
        self.outlines = Some(Outlines::new(&self.design));
        self.generating = true;
        self.engine.request(self.revision, self.design.clone());
        if refit {
            self.view.needs_fit = true;
        }
        let known: Vec<&str> = self.design.objects.iter().map(|o| o.id.as_str()).collect();
        self.selection.retain(|id| known.contains(&id.as_str()));
    }

    fn open_file(&mut self, path: PathBuf) {
        match svg_input::load_svg_file(&path) {
            Ok(design) => {
                self.doc_key = format!("file:{}", path.display());
                let mut design = design;
                if let Some(m) = self.doc_settings.get(&self.doc_key) {
                    design.metadata = m.clone();
                }
                self.source = Source::File(path);
                self.live = false;
                let _ = self.bridge.tx.send(BridgeCommand::SetLive(false));
                self.selection.clear();
                self.position = self.opens_at;
                self.set_design(design, true);
            }
            Err(e) => self.message = Some((format!("Could not open {}: {e}", path.display()), true)),
        }
    }

    fn selected_indices(&self) -> Vec<u32> {
        self.design.objects.iter().enumerate().filter(|(_, o)| self.selection.contains(&o.id)).map(|(i, _)| i as u32).collect()
    }

    /// Apply parameter edits to the selection: update our copy at once (so
    /// the preview follows immediately) and write them to Affinity.
    fn apply_edits(&mut self, edits: Vec<inspector::Edit>) {
        self.apply_edits_with(edits, true);
    }

    /// Apply edits to these objects instead of the selection.
    fn apply_edits_on(&mut self, ids: Vec<String>, edits: Vec<inspector::Edit>) {
        if ids.is_empty() {
            return;
        }
        let saved = std::mem::replace(&mut self.selection, ids);
        self.apply_edits(edits);
        self.selection = saved;
    }

    /// `persist`: also write to Affinity (off while dragging, so only the final value is saved).
    fn apply_edits_with(&mut self, edits: Vec<inspector::Edit>, persist: bool) {
        if edits.is_empty() || self.selection.is_empty() {
            return;
        }
        let mut design = (*self.design).clone();
        for o in design.objects.iter_mut().filter(|o| self.selection.contains(&o.id)) {
            for (name, value) in &edits {
                if let Some(cmd) = name.strip_prefix("at_") {
                    o.commands.retain(|c| c.name != cmd);
                    if let (Some(v), Some(bbox)) = (value, object_bbox(o)) {
                        let mut it = v.split_whitespace().filter_map(|x| x.parse::<f64>().ok());
                        if let (Some(u), Some(w)) = (it.next(), it.next()) {
                            o.commands.push(inkstitch_core::design::Command {
                                name: cmd.to_string(),
                                target_point: inkstitch_core::Point::new(bbox.0.x + u * (bbox.1.x - bbox.0.x), bbox.0.y + w * (bbox.1.y - bbox.0.y)),
                            });
                        }
                    }
                    continue;
                }
                match value {
                    Some(v) => {
                        o.params.insert(name.clone(), v.clone());
                    }
                    None => {
                        o.params.remove(name);
                    }
                }
            }
        }
        self.set_design(design, false);
        if persist && self.source == Source::Affinity {
            let _ = self.bridge.tx.send(BridgeCommand::SetParams { ids: self.selection.clone(), params: edits });
        }
    }

    fn report_for(&self, id: &str) -> Option<&ObjectReport> {
        self.result.as_ref()?.reports.iter().find(|r| r.id == id)
    }

    /// The satin of the one selected object, as the last generated plan saw it.
    fn selected_satin(&self) -> Option<(&SourceObject, &SatinInfo)> {
        let [id] = self.selection.as_slice() else {
            return None;
        };
        let obj = self.design.objects.iter().find(|o| o.id == *id)?;
        let info = self.report_for(id)?.elements.iter().find_map(|e| e.satin.as_ref())?;
        Some((obj, info))
    }

    fn object_name(&self, index: u32) -> String {
        match self.design.objects.get(index as usize) {
            Some(o) => format!("\u{201c}{}\u{201d}", o.label.clone().unwrap_or_else(|| format!("Object {}", index + 1))),
            None => "an object".into(),
        }
    }

    /// Why there is a jump, trim, stop or colour change at stitch `i`.
    fn describe_stitch(&self, i: usize) -> Option<String> {
        let f = self.flat.as_ref()?;
        let src = *f.source.get(i)?;
        let obj = self.design.objects.get(src as usize);
        let name = self.object_name(src);
        Some(match f.kind[i] {
            simulator::Kind::Jump => {
                let from = if i > 0 { self.object_name(f.source[i - 1]) } else { "the start".into() };
                let d = if i > 0 { f.pos[i - 1].distance(f.pos[i]) / PIXELS_PER_MM as f32 } else { 0.0 };
                format!(
                    "Jump of {d:.1} mm from {from} to {name}: the needle moves without sewing. Ink/Stitch jumps when the next stitch is more than \
                     {:.1} mm away (Design settings, minimum jump length); shorter moves are sewn through.\n\n{}",
                    self.design.metadata.collapse_len_mm,
                    match self.design.metadata.trim_jumps_longer_than_mm {
                        Some(t) if d as f64 > t => format!("The thread is cut before this jump (it is longer than {t:.1} mm: Design settings, trim long jumps)."),
                        _ => "The file contains no cut here, unless the object before it ends with a trim. Machines with automatic jump-thread \
                              trimming may cut long jumps themselves, depending on the machine's own setting; otherwise the thread is carried \
                              across and you trim it by hand. Design settings \u{2192} Trim long jumps adds cuts."
                            .to_string(),
                    }
                )
            }
            simulator::Kind::Trim => {
                let mut why = Vec::new();
                if obj.map(|o| o.params.get("trim_after").map(|v| v.eq_ignore_ascii_case("true")).unwrap_or(false)).unwrap_or(false) {
                    why.push("its \u{201c}Trim after\u{201d} setting is on");
                }
                if obj.map(|o| o.commands.iter().any(|c| c.name == "trim")).unwrap_or(false) {
                    why.push("a trim command is attached to it");
                }
                let long_jumps = self.design.metadata.trim_jumps_longer_than_mm.map(|t| format!("the jump after it is longer than {t:.1} mm (Design settings, trim long jumps)"));
                if why.is_empty() {
                    if let Some(reason) = &long_jumps {
                        why.push(reason.as_str());
                    }
                }
                let why = if why.is_empty() { "of a trim instruction".to_string() } else { why.join(" and ") };
                format!("Trim after {name}, because {why}. The file tells the machine to cut the thread here.")
            }
            simulator::Kind::Stop => format!("Stop after {name}: the machine pauses (\u{201c}Stop after\u{201d} or a stop command)."),
            simulator::Kind::ColorChange => format!("Colour change after {name}: the machine stops for the next thread colour."),
            simulator::Kind::Stitch => return None,
        })
    }

    fn satin_overlay(&self) -> Option<Overlay> {
        let (_, info) = self.selected_satin()?;
        let rails = info.rails.iter().map(|r| r.iter().map(|p| to_pos(*p)).collect()).collect();
        let rungs = info
            .rungs
            .iter()
            .map(|r| OverlayRung {
                a: to_pos(r.a),
                b: to_pos(r.b),
                data: if let RungSource::Data(i) = r.source { Some(i) } else { None },
                implicit: matches!(r.source, RungSource::Synthesized | RungSource::Converted),
                ignored: r.ignored,
            })
            .collect();
        let ends = info.shape.as_ref().and_then(|s| {
            let ring = shape::Ring::new(s.outline.clone())?;
            Some(s.ends.map(|t| to_pos(ring.point_at(t))))
        });
        Some(Overlay { rails, rungs, ends })
    }

    fn handle_overlay_events(&mut self, events: Vec<HandleEvent>, alt: bool) {
        for event in events {
            match event {
                HandleEvent::Start(handle) => {
                    self.drag = self.selected_satin().map(|(obj, info)| {
                        let ends = info.shape.as_ref().map(|s| s.ends);
                        let pair = match (handle, ends) {
                            (Handle::End(i), Some(e)) if i % 2 == 0 => !alt && (e[i + 1] - e[i]).abs() < 1e-9,
                            _ => false,
                        };
                        DragState {
                            handle,
                            pair,
                            ring: info.shape.as_ref().and_then(|s| shape::Ring::new(s.outline.clone())),
                            rails: info.rails.clone(),
                            ends,
                            rungs: shape::data_rungs(obj),
                        }
                    });
                }
                HandleEvent::Drag(handle, p) | HandleEvent::Release(handle, p) => {
                    let release = matches!(event, HandleEvent::Release(..));
                    let edit = self.drag.as_ref().filter(|d| d.handle == handle).and_then(|d| {
                        let p = to_point(p);
                        match handle {
                            Handle::End(i) => {
                                let (ring, mut e) = (d.ring.as_ref()?, d.ends?);
                                let t = ring.project(p);
                                e[i] = t;
                                if d.pair {
                                    e[i + 1] = t;
                                }
                                shape::ends_valid(&e).then(|| (shape::ENDS_PARAM.to_string(), Some(shape::format_ends(&e))))
                            }
                            Handle::RungA(i) | Handle::RungB(i) => {
                                let mut rungs = d.rungs.clone();
                                let r = rungs.get_mut(i)?;
                                if matches!(handle, Handle::RungA(_)) {
                                    r.0 = fraction_along(d.rails.first()?, p);
                                } else {
                                    r.1 = fraction_along(d.rails.get(1)?, p);
                                }
                                Some((shape::RUNGS_PARAM.to_string(), Some(shape::format_rungs(&rungs))))
                            }
                        }
                    });
                    if let Some(edit) = edit {
                        self.apply_edits_with(vec![edit], release);
                    } else if release {
                        // persist whatever the last accepted drag position was
                        if let Some(obj) = self.design.objects.iter().find(|o| self.selection.first() == Some(&o.id)) {
                            let name = if matches!(handle, Handle::End(_)) { shape::ENDS_PARAM } else { shape::RUNGS_PARAM };
                            let value = obj.params.get(name).cloned();
                            self.apply_edits(vec![(name.to_string(), value)]);
                        }
                    }
                    if release {
                        self.drag = None;
                    }
                }
                HandleEvent::Remove(Handle::RungA(i) | Handle::RungB(i)) => {
                    if let Some((obj, _)) = self.selected_satin() {
                        let mut rungs = shape::data_rungs(obj);
                        if i < rungs.len() {
                            rungs.remove(i);
                            let value = (!rungs.is_empty()).then(|| shape::format_rungs(&rungs));
                            self.apply_edits(vec![(shape::RUNGS_PARAM.to_string(), value)]);
                        }
                    }
                }
                HandleEvent::Remove(Handle::End(_)) => {}
            }
        }
    }

    /// Add a data rung through the clicked point: from the nearest point on rail 1 to the nearest on rail 2.
    fn add_rung_at(&mut self, p: Pos2) {
        let Some((obj, info)) = self.selected_satin() else {
            return;
        };
        let (Some(r1), Some(r2)) = (info.rails.first(), info.rails.get(1)) else {
            return;
        };
        let p = to_point(p);
        let mut rungs = shape::data_rungs(obj);
        rungs.push((fraction_along(r1, p), fraction_along(r2, p)));
        rungs.sort_by(|a, b| a.0.total_cmp(&b.0));
        self.apply_edits(vec![(shape::RUNGS_PARAM.to_string(), Some(shape::format_rungs(&rungs)))]);
    }

    fn drain_workers(&mut self) {
        while let Ok(event) = self.bridge.rx.try_recv() {
            match event {
                BridgeEvent::Status(s) => self.connection = s,
                BridgeEvent::Snapshot(mut snapshot) => {
                    if !self.live && self.source != Source::Affinity && self.source != Source::None {
                        continue;
                    }
                    let first = self.source != Source::Affinity || self.design.name != snapshot.design.name;
                    self.source = Source::Affinity;
                    self.doc_key = format!("affinity:{}", if snapshot.document_path.is_empty() { &snapshot.design.name } else { &snapshot.document_path });
                    match self.doc_settings.get(&self.doc_key) {
                        Some(m) => snapshot.design.metadata = m.clone(),
                        // live documents: knock-out on by default (SVG files keep Ink/Stitch's behaviour)
                        None => snapshot.design.metadata.knockout = true,
                    }
                    self.hidden_count = snapshot.hidden.len();
                    self.selection = snapshot.selection.clone();
                    if first {
                        self.position = self.opens_at;
                    }
                    // Our optimistic local copy is usually already identical.
                    if *self.design != snapshot.design {
                        self.set_design(snapshot.design, first);
                    }
                    if let Some(w) = snapshot.warnings.first() {
                        self.message = Some((format!("Some objects could not be read: {w}"), true));
                    }
                }
                BridgeEvent::Selection(ids) => {
                    if self.source == Source::Affinity {
                        self.selection = ids;
                    }
                }
                BridgeEvent::Error(e) => self.message = Some((e, true)),
            }
        }
        while let Ok(result) = self.engine.rx.try_recv() {
            if result.revision == self.revision {
                self.generating = false;
            }
            let was_at_end = self.flat.as_ref().map(|f| self.position >= f.len() as f32 - 1.0).unwrap_or(true);
            let flat = FlatPlan::new(&result.plan);
            if was_at_end {
                self.position = self.opens_at;
            }
            self.flat = Some(flat);
            self.result = Some(result);
            self.plan_generation += 1;
        }
    }

    /// Write the appliqué fabric shapes as an SVG at actual size (millimetres).
    fn save_cut_shapes(&mut self) {
        let Some(svg) = prepare::applique_cut_svg(&self.design) else {
            return;
        };
        let name = if self.design.name.is_empty() { "design".to_string() } else { self.design.name.clone() };
        let Some(path) = rfd::FileDialog::new().set_title("Save appliqué cut shapes").add_filter("SVG", &["svg"]).set_file_name(format!("{name} appliqué.svg")).save_file() else {
            return;
        };
        self.message = Some(match std::fs::write(&path, svg) {
            Ok(()) => (format!("Saved cut shapes to {}", path.display()), false),
            Err(e) => (format!("Could not save: {e}"), true),
        });
    }

    fn export(&mut self) {
        let Some(result) = &self.result else {
            return;
        };
        if result.plan.num_stitches() == 0 {
            self.message = Some(("Nothing to export: the design has no stitches.".into(), true));
            return;
        }
        let name = if self.design.name.is_empty() { "design".to_string() } else { self.design.name.clone() };
        let ext = self.export_format.extension();
        let mut dialog = rfd::FileDialog::new()
            .set_title("Export embroidery file")
            .add_filter(format!("{} ({})", ext.to_uppercase(), self.export_format.label()), &[ext])
            .set_file_name(format!("{name}.{ext}"));
        if let Source::File(p) = &self.source {
            if let Some(dir) = p.parent() {
                dialog = dialog.set_directory(dir);
            }
        }
        let Some(mut path) = dialog.save_file() else {
            return;
        };
        // another extension typed in the dialog wins; none at all gets the chosen one
        let typed = path.extension().and_then(|e| e.to_str()).and_then(emb_formats::Format::from_extension);
        let format = typed.unwrap_or(self.export_format);
        if typed.is_none() {
            let mut file = path.file_name().unwrap_or_default().to_os_string();
            file.push(format!(".{ext}"));
            path.set_file_name(file);
        }
        let outcome = emb_formats::write_plan(&result.plan, &self.design, format, &Default::default())
            .map_err(|e| e.to_string())
            .and_then(|bytes| std::fs::write(&path, bytes).map_err(|e| e.to_string()));
        self.message = Some(match outcome {
            Ok(()) if !format.has_thread_colors() => {
                let order: Vec<String> = result.plan.color_blocks.iter().map(|b| b.color.hex()).collect();
                let order = order.join(", ");
                (format!("Exported {}. {} files hold no thread colours: the machine stops at each change, so thread them in this order: {order}", path.display(), format.extension().to_uppercase()), false)
            }
            Ok(()) => (format!("Exported {}", path.display()), false),
            Err(e) => (format!("Export failed: {e}"), true),
        });
    }

    // ------------------------------------------------------------ panels

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let (dot, text) = match &self.connection {
                ConnectionStatus::Connecting => (Color32::GRAY, "Connecting to Affinity…".to_string()),
                ConnectionStatus::Unavailable(_) => (Color32::from_rgb(220, 80, 60), "Affinity not connected".to_string()),
                ConnectionStatus::NoDocument => (Color32::from_rgb(230, 170, 40), "Affinity: no document open".to_string()),
                ConnectionStatus::Connected { title } => (Color32::from_rgb(70, 190, 90), format!("Affinity: {title}")),
            };
            let (dot_rect, r) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
            ui.painter().circle_filled(dot_rect.center(), 4.5, dot);
            let r2 = ui.label(text);
            if let ConnectionStatus::Unavailable(why) = &self.connection {
                let tip = format!("{why}\n\nIn Affinity, open Settings, choose Model Context Protocol and turn on Enable Affinity MCP. Keep Affinity running.");
                r.on_hover_text(&tip);
                r2.on_hover_text(&tip);
            }
            ui.separator();
            if ui.checkbox(&mut self.live, "Follow Affinity").on_hover_text("Keep the preview and selection in step with the Affinity document").changed() {
                let _ = self.bridge.tx.send(BridgeCommand::SetLive(self.live));
                if self.live {
                    self.source = Source::None;
                }
            }
            if ui.button("Refresh").clicked() {
                let _ = self.bridge.tx.send(BridgeCommand::Refresh);
            }
            if ui.button("Open SVG…").on_hover_text("Open an Ink/Stitch SVG file instead of the live Affinity document").clicked() {
                if let Some(path) = rfd::FileDialog::new().add_filter("SVG", &["svg"]).pick_file() {
                    self.open_file(path);
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let can_export = self.result.as_ref().map(|r| r.plan.num_stitches() > 0).unwrap_or(false);
                if ui.add_enabled(can_export, egui::Button::new(RichText::new("Export…").strong())).clicked() {
                    self.export();
                }
                egui::ComboBox::from_id_salt("export format")
                    .selected_text(self.export_format.extension().to_uppercase())
                    .width(60.0)
                    .show_ui(ui, |ui| {
                        for f in emb_formats::Format::ALL.iter().copied() {
                            ui.selectable_value(&mut self.export_format, f, format!("{}  ({})", f.extension().to_uppercase(), f.label()));
                        }
                    })
                    .response
                    .on_hover_text("The file type your embroidery machine reads");
                if ui.checkbox(&mut self.always_on_top, "Keep on top").changed() {
                    let level = if self.always_on_top { egui::WindowLevel::AlwaysOnTop } else { egui::WindowLevel::Normal };
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::WindowLevel(level));
                }
                ui.menu_button("About", about);
                if self.generating {
                    ui.spinner();
                }
            });
        });
    }

    fn playback_bar(&mut self, ui: &mut egui::Ui) {
        let total = self.flat.as_ref().map(|f| f.len()).unwrap_or(0);
        let last = total.saturating_sub(1) as f32;
        self.position = self.position.clamp(0.0, last);
        ui.horizontal(|ui| {
            if ui.button(if self.playing { "Pause" } else { "Play" }).on_hover_text("Play / pause (Space)").clicked() {
                self.toggle_play(last);
            }
            if ui.button("|<").on_hover_text("Start").clicked() {
                self.position = 0.0;
            }
            if ui.button(">|").on_hover_text("End").clicked() {
                self.position = last;
                self.playing = false;
            }
            ui.add(egui::DragValue::new(&mut self.speed).range(10.0..=20000.0).speed(10.0).suffix(" st/s")).on_hover_text("Playback speed");
            ui.spacing_mut().slider_width = (ui.available_width() - 250.0).max(80.0);
            let mut pos = self.position.round();
            if ui.add(egui::Slider::new(&mut pos, 0.0..=last.max(1.0)).show_value(false)).changed() {
                self.position = pos;
                self.playing = false;
            }
            let i = self.position.floor() as usize;
            let what = self.flat.as_ref().and_then(|f| f.kind.get(i)).map(|k| match k {
                simulator::Kind::Stitch => "",
                simulator::Kind::Jump => "jump",
                simulator::Kind::Trim => "trim",
                simulator::Kind::Stop => "stop",
                simulator::Kind::ColorChange => "colour change",
            });
            ui.monospace(format!("{} / {} {}", if total == 0 { 0 } else { i + 1 }, total, what.unwrap_or("")));
        });
        // wraps on narrow windows, so no control is cut off
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut self.view.show_jumps, "Jumps");
            ui.checkbox(&mut self.view.show_points, "Needle points");
            ui.checkbox(&mut self.view.show_outlines, "Outlines");
            ui.checkbox(&mut self.view.show_hoop, "Hoop");
            ui.checkbox(&mut self.view.show_commands, "Trims").on_hover_text("Mark trims, stops and colour changes; hover a mark (or a jump) to see why it is there");
            ui.checkbox(&mut self.view.show_guides, "Satin guides").on_hover_text("Show the selected satin's rails, rungs and ends");
            let hoop_text = self.view.hoop.map(|i| simulator::HOOPS[i].0).unwrap_or("Auto");
            egui::ComboBox::from_id_salt("hoop").selected_text(hoop_text).width(110.0).show_ui(ui, |ui| {
                ui.selectable_value(&mut self.view.hoop, None, "Auto (smallest that fits)");
                for (i, (name, _, _)) in simulator::HOOPS.iter().enumerate().filter(|(i, _)| self.view.hoops[*i]) {
                    ui.selectable_value(&mut self.view.hoop, Some(i), *name);
                }
            });
            egui::containers::menu::MenuButton::new("My machine…")
                .config(egui::containers::menu::MenuConfig::new().close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside))
                .ui(ui, |ui| {
                    ui.label("Hoops you have (sewing area)");
                    for (i, (name, _, _)) in simulator::HOOPS.iter().enumerate() {
                        if ui.checkbox(&mut self.view.hoops[i], *name).changed() && !self.view.hoops[i] && self.view.hoop == Some(i) {
                            self.view.hoop = None;
                        }
                    }
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.label("Speed");
                        ui.add(egui::DragValue::new(&mut self.machine_speed).range(MACHINE_SPEEDS).speed(10.0).fixed_decimals(0).suffix(" stitches/min"))
                            .on_hover_text("Embroidery speed, for the sewing time estimate");
                    });
                });
            ui.checkbox(&mut self.view.dim_unselected, "Dim unselected");
            ui.separator();
            ui.label("Thread width").on_hover_text("How thick thread is drawn. 0.1 mm (Ink/Stitch's default) shows the stitch paths; about 0.4 mm looks like real thread");
            ui.add_enabled(!self.view.realistic, egui::DragValue::new(&mut self.view.line_width_mm).range(simulator::LINE_WIDTH_RANGE_MM).speed(0.005).fixed_decimals(2).suffix(" mm"))
                .on_hover_text("Drag or type. 0.1 mm shows the stitch paths; about 0.4 mm looks like real thread")
                .on_disabled_hover_text("The realistic view uses a 40 weight thread's own size");
            let realistic = self.view.realistic;
            if ui.selectable_label(!realistic && (self.view.line_width_mm - 0.1).abs() < 1e-3, "Paths").on_hover_text("Thin lines, to see where the needle goes (0.1 mm)").clicked() {
                self.view.line_width_mm = 0.1;
                self.view.realistic = false;
            }
            if ui.selectable_label(!realistic && (self.view.line_width_mm - 0.4).abs() < 1e-3, "Real thread").on_hover_text("About as thick as 40 wt thread (0.4 mm), to judge how it will look sewn").clicked() {
                self.view.line_width_mm = 0.4;
                self.view.realistic = false;
            }
            let t = realistic::Thread::weight_40(self.view.fibre);
            if ui
                .selectable_label(realistic, "Realistic")
                .on_hover_text(format!(
                    "40 weight thread at its real size ({:.2} mm round, lying {:.2} × {:.2} mm in a stitch), twisted from two plies, each stitch pulled over what lies under it. Zoom in to see the filaments. Not a physical simulation: no pull, no fabric pile",
                    t.round_mm, t.width_mm, t.height_mm
                ))
                .clicked()
            {
                self.view.realistic = !realistic;
            }
            if self.view.realistic {
                for fibre in realistic::Fibre::ALL {
                    ui.selectable_value(&mut self.view.fibre, fibre, fibre.name()).on_hover_text(match fibre {
                        realistic::Fibre::Polyester => "Such as Madeira Polyneon 40: a bright, direct shine",
                        realistic::Fibre::Rayon => "Viscose, such as Madeira Classic 40: a softer, silkier sheen, and a slightly thinner thread",
                    });
                }
                ui.add(egui::DragValue::new(&mut self.view.lighting.azimuth).range(0.0..=360.0).speed(1.0).prefix("Light from ").suffix("°"))
                    .on_hover_text("Where the light comes from: 0° is the top of the screen, 90° the right");
                ui.add(egui::DragValue::new(&mut self.view.lighting.elevation).range(5.0..=85.0).speed(0.5).prefix("Height ").suffix("°"))
                    .on_hover_text("How high the light is above the fabric. Low light shows the relief more");
                ui.label("Fabric");
                ui.color_edit_button_srgba(&mut self.view.lighting.fabric);
            }
            ui.separator();
            if ui.button("Fit").clicked() {
                self.view.needs_fit = true;
            }
            ui.separator();
            if let Some(r) = self.result.as_ref().filter(|r| r.plan.num_stitches() > 0) {
                let (w, h) = r.plan.dimensions_mm();
                ui.label(format!(
                    "{:.1} × {:.1} mm · {} stitches (≈ {} at {:.0}/min) · {} colours · {} trims · {} jumps · {:.1} m thread · {:.0} ms",
                    w,
                    h,
                    r.plan.num_stitches(),
                    sewing_time(r.plan.num_stitches(), self.machine_speed),
                    self.machine_speed,
                    r.plan.color_blocks.len(),
                    r.plan.num_trims(),
                    r.plan.color_blocks.iter().map(|b| b.stitches.iter().filter(|s| s.jump).count()).sum::<usize>(),
                    r.plan.estimated_thread_m(),
                    r.elapsed.as_secs_f64() * 1e3
                ));
            }
        });
        if let Some((text, is_error)) = self.message.clone() {
            ui.horizontal(|ui| {
                ui.label(RichText::new(text).color(if is_error { Color32::from_rgb(230, 110, 90) } else { ui.visuals().text_color() }));
                if ui.small_button("Dismiss").clicked() {
                    self.message = None;
                }
            });
        }
    }

    fn toggle_play(&mut self, last: f32) {
        self.playing = !self.playing;
        if self.playing && self.position >= last {
            self.position = 0.0;
        }
    }

    fn object_list(&mut self, ui: &mut egui::Ui) {
        ui.heading("Stitch order");
        let auto = self.design.metadata.auto_order;
        ui.horizontal(|ui| {
            let mut set_auto = None;
            if ui.selectable_label(!auto, "Layers").on_hover_text("Sew in Affinity's layer order (bottom first), with your Earlier/Later changes").clicked() && auto {
                set_auto = Some(false);
            }
            if ui
                .selectable_label(auto, "Automatic")
                .on_hover_text("Choose the order for fewer colour changes and shorter jumps. Objects that overlap keep their stacking order, so what is on top is still sewn on top.")
                .clicked()
                && !auto
            {
                set_auto = Some(true);
            }
            if let Some(v) = set_auto {
                self.set_metadata(|m| m.auto_order = v);
            }
            ui.separator();
            let one = self.selection.len() == 1 && !auto;
            if ui.add_enabled(one, egui::Button::new("Earlier")).on_hover_text("Stitch the selected object earlier (does not change Affinity's layer order)").clicked() {
                self.move_selected(-1);
            }
            if ui.add_enabled(one, egui::Button::new("Later")).on_hover_text("Stitch the selected object later").clicked() {
                self.move_selected(1);
            }
        });
        if auto {
            if let Some(summary) = self.result.as_ref().and_then(|r| r.order_summary.clone()) {
                ui.label(RichText::new(summary).small().weak());
            }
        }
        for n in self.result.as_ref().map(|r| r.design_notes.clone()).unwrap_or_default() {
            ui.label(RichText::new(n).small().weak());
        }
        if self.hidden_count > 0 {
            ui.weak(format!("{} hidden object(s) are not stitched", self.hidden_count));
        }
        let threshold = self.design.metadata.satin_threshold_px();
        let issues: Vec<(String, String)> = self.result.as_ref().map(|r| r.issues.clone()).unwrap_or_default();
        let mut clicked: Option<(String, bool)> = None;
        // the order actually sewn (automatic order reorders objects)
        let mut listing: Vec<usize> = (0..self.design.objects.len()).collect();
        if auto {
            if let Some(order) = self.result.as_ref().map(|r| &r.order) {
                let pos = |id: &str| order.iter().position(|o| o == id).unwrap_or(usize::MAX);
                listing.sort_by_key(|&i| pos(&self.design.objects[i].id));
            }
        }
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for &i in &listing {
                let o = &self.design.objects[i];
                let kinds = inspector::kinds_of(o, threshold);
                let ignored = o.params.get("ignore_object").map(|v| v.eq_ignore_ascii_case("true")).unwrap_or(false);
                let name = o.label.clone().unwrap_or_else(|| format!("Object {}", i + 1));
                let kind_text = if ignored {
                    "ignored".to_string()
                } else if prepare::is_applique(o) {
                    "Appliqué".to_string()
                } else if o.params.get(prepare::LETTERING_PARAM).is_some_and(|v| v.eq_ignore_ascii_case("true")) {
                    "Lettering".to_string()
                } else {
                    kinds.iter().map(|k| inspector::kind_label(*k)).collect::<Vec<_>>().join(" + ")
                };
                let issue = issues.iter().find(|(id, _)| *id == o.id);
                ui.horizontal(|ui| {
                    let color = match kinds.first() {
                        Some(ElementKind::Fill | ElementKind::ShapeSatin) => o.fill.as_ref().map(|p| p.color()),
                        Some(_) => o.stroke.as_ref().map(|p| p.color()),
                        None => o.stroke.as_ref().or(o.fill.as_ref()).map(|p| p.color()),
                    };
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
                    if let Some(c) = color {
                        ui.painter().rect_filled(rect, 2.0, Color32::from_rgb(c.r, c.g, c.b));
                    }
                    let selected = self.selection.contains(&o.id);
                    let reordered = o.params.contains_key(affinity_bridge::affinity::STITCH_ORDER);
                    let mut text = RichText::new(format!("{name}  ·  {kind_text}{}", if reordered { "  (moved)" } else { "" }));
                    if ignored || kinds.is_empty() {
                        text = text.weak();
                    }
                    let r = ui.selectable_label(selected, text);
                    if r.clicked() {
                        clicked = Some((o.id.clone(), ui.input(|i| i.modifiers.command || i.modifiers.shift)));
                    }
                    if let Some((_, msg)) = issue {
                        ui.label(RichText::new("(!)").strong().color(Color32::from_rgb(230, 170, 40))).on_hover_text(msg);
                    }
                });
            }
        });
        if let Some((id, extend)) = clicked {
            self.select(id, extend);
        }
    }

    /// Move the selected object one place earlier (-1) or later (+1) in the
    /// stitching sequence by giving it an order key between its new neighbours.
    fn move_selected(&mut self, direction: i32) {
        use affinity_bridge::affinity::STITCH_ORDER;
        let objects = &self.design.objects;
        let Some(i) = objects.iter().position(|o| self.selection.first() == Some(&o.id)) else {
            return;
        };
        let j = i as i64 + direction as i64;
        if j < 0 || j >= objects.len() as i64 {
            return;
        }
        let j = j as usize;
        // keys in the current (already sorted) order; objects from a file have no layer index and use their position
        let key = |k: usize| -> f64 {
            let o = &objects[k];
            o.params.get(STITCH_ORDER).and_then(|v| v.trim().parse().ok()).or_else(|| o.params.get("_layer_index").and_then(|v| v.parse().ok())).unwrap_or(k as f64)
        };
        let new_key = if direction < 0 {
            if j == 0 { key(0) - 1.0 } else { (key(j - 1) + key(j)) / 2.0 }
        } else if j + 1 == objects.len() {
            key(j) + 1.0
        } else {
            (key(j) + key(j + 1)) / 2.0
        };
        let mut design = (*self.design).clone();
        design.objects[i].params.insert(STITCH_ORDER.to_string(), format!("{new_key}"));
        let moved = design.objects.remove(i);
        design.objects.insert(j, moved);
        self.set_design(design, false);
        if self.source == Source::Affinity {
            let _ = self.bridge.tx.send(BridgeCommand::SetParams { ids: self.selection.clone(), params: vec![(STITCH_ORDER.to_string(), Some(format!("{new_key}")))] });
        }
    }

    fn select(&mut self, id: String, extend: bool) {
        if extend {
            if let Some(i) = self.selection.iter().position(|s| *s == id) {
                self.selection.remove(i);
            } else {
                self.selection.push(id);
            }
        } else {
            self.selection = vec![id];
        }
        if self.source == Source::Affinity {
            let _ = self.bridge.tx.send(BridgeCommand::Select(self.selection.clone()));
        }
    }

    fn inspector_panel(&mut self, ui: &mut egui::Ui) {
        let design = self.design.clone();
        let objects: Vec<&SourceObject> = design.objects.iter().filter(|o| self.selection.contains(&o.id)).collect();
        ui.heading("Parameters");
        if objects.is_empty() {
            ui.add_space(8.0);
            ui.weak(match self.source {
                Source::Affinity => "Select an object in Affinity, in the list, or by clicking its stitches in the preview.",
                _ => "Select an object in the list or by clicking its stitches in the preview.",
            });
            if self.source != Source::None {
                self.design_settings(ui);
            }
            return;
        }
        let title = if objects.len() == 1 { objects[0].label.clone().unwrap_or_else(|| "1 object".into()) } else { format!("{} objects", objects.len()) };
        ui.label(RichText::new(title).strong());
        let mut edits: Vec<inspector::Edit> = Vec::new();
        let threshold = design.metadata.satin_threshold_px();

        // ---- what kind of stitching
        let has_fill = objects.iter().all(|o| o.fill.is_some());
        let applique = has_fill && objects.iter().all(|o| prepare::is_applique(o));
        if has_fill {
            ui.horizontal_wrapped(|ui| {
                ui.label("Fill:");
                let satin = objects.iter().all(|o| shape::is_shape_satin(o)) && !applique;
                let plain = !satin && !applique;
                if ui.selectable_label(plain, "Fill stitch").on_hover_text("Tatami, contour, circular … fill").clicked() && !plain {
                    edits.push((shape::SHAPE_PARAM.into(), None));
                    edits.push((prepare::APPLIQUE_PARAM.into(), None));
                }
                if ui.selectable_label(satin, "Satin").on_hover_text("Sew the filled shape as one satin column, from end A to end B. No helper lines needed.").clicked() && !satin {
                    edits.push((shape::SHAPE_PARAM.into(), Some("True".into())));
                    edits.push((prepare::APPLIQUE_PARAM.into(), None));
                }
                if ui
                    .selectable_label(applique, "Appliqué")
                    .on_hover_text("Fabric instead of thread: placement line, stop, tack-down, stop, satin cover. The fill colour is the fabric's.")
                    .clicked()
                    && !applique
                {
                    edits.push((prepare::APPLIQUE_PARAM.into(), Some("True".into())));
                    edits.push((shape::SHAPE_PARAM.into(), None));
                }
            });
            if applique {
                ui.horizontal_wrapped(|ui| {
                    let mut w: f64 = objects[0].params.get("applique_cover_width_mm").and_then(|v| v.parse().ok()).unwrap_or(3.0);
                    ui.label("Cover width");
                    if ui.add(egui::DragValue::new(&mut w).range(1.0..=8.0).speed(0.05).suffix(" mm")).changed() {
                        edits.push(("applique_cover_width_mm".into(), Some(format!("{w:.2}"))));
                    }
                    let running = objects[0].params.get("applique_tackdown").map(|v| v == "running").unwrap_or(false);
                    ui.label("Tack-down");
                    if ui.selectable_label(!running, "Zig-zag").clicked() && running {
                        edits.push(("applique_tackdown".into(), None));
                    }
                    if ui.selectable_label(running, "Running").clicked() && !running {
                        edits.push(("applique_tackdown".into(), Some("running".into())));
                    }
                });
                if ui.button("Save cut shapes…").on_hover_text("An SVG of the fabric shapes at actual size, to print or send to a cutting machine").clicked() {
                    self.save_cut_shapes();
                }
            }
        }
        let has_stroke = objects.iter().all(|o| o.stroke.is_some()) && !applique;
        let lettering = objects.iter().all(|o| o.params.get(prepare::LETTERING_PARAM).map(|v| v.eq_ignore_ascii_case("true")).unwrap_or(false));
        let ignored = objects.iter().all(|o| o.params.get("ignore_object").map(|v| v.eq_ignore_ascii_case("true")).unwrap_or(false));
        let edged = objects.iter().all(|o| inkstitch_core::prepare::has_satin_edge(o));
        ui.horizontal_wrapped(|ui| {
            if has_stroke && edged {
                ui.label("Stroke: used by the satin edge").on_hover_text("The fill's satin edge takes the stroke's colour and width; the stroke is not sewn on its own");
            } else if has_stroke {
                let satin = objects.iter().all(|o| o.params.get("satin_column").map(|v| v.eq_ignore_ascii_case("true")).unwrap_or(false)) && !lettering;
                let line = !satin && !lettering;
                if ui.selectable_label(line, "Line stitch").on_hover_text("Running stitch, bean stitch, zig-zag or ripple along the path").clicked() && !line {
                    edits.push(("satin_column".into(), Some("False".into())));
                    edits.push((prepare::LETTERING_PARAM.into(), None));
                }
                if ui.selectable_label(satin, "Satin column").on_hover_text("Satin stitches across the stroke's width (or between two rails)").clicked() && !satin {
                    edits.push(("satin_column".into(), Some("True".into())));
                    edits.push((prepare::LETTERING_PARAM.into(), None));
                }
                if ui
                    .selectable_label(lettering, "Lettering")
                    .on_hover_text("Text in one of Ink/Stitch's embroidery fonts, sitting on this line (from its start towards its end). The line itself is not sewn.")
                    .clicked()
                    && !lettering
                {
                    edits.push((prepare::LETTERING_PARAM.into(), Some("True".into())));
                }
                let too_thin = satin && objects.iter().any(|o| o.path.len() == 1 && o.stroke_width <= threshold);
                if too_thin {
                    ui.label(RichText::new("(!)").strong().color(Color32::from_rgb(230, 170, 40))).on_hover_text(format!(
                        "A stroke must be wider than {:.1} mm to be sewn as a satin column; thinner strokes fall back to a line stitch.",
                        design.metadata.min_satin_stroke_width_mm
                    ));
                }
            }
            let mut ig = ignored;
            if ui.checkbox(&mut ig, "Don't stitch").changed() {
                edits.push(("ignore_object".into(), ig.then(|| "True".to_string())));
            }
        });
        if lettering && !ignored {
            egui::CollapsingHeader::new(RichText::new("Lettering").strong()).default_open(true).show(ui, |ui| {
                inspector::lettering_panel(ui, &mut self.inspector, &objects, &mut edits);
            });
        }

        // ---- knock-out, per object
        if design.metadata.knockout {
            let is_bool = |o: &SourceObject, k: &str| o.params.get(k).map(|v| !v.eq_ignore_ascii_case("false")).unwrap_or(true);
            let fills = objects.iter().all(|o| o.fill.is_some() && !shape::is_shape_satin(o));
            let covers = objects.iter().all(|o| !inspector::kinds_of(o, threshold).iter().all(|k| *k == ElementKind::Stroke));
            if fills || covers {
                ui.horizontal_wrapped(|ui| {
                    if fills {
                        let mut v = objects.iter().all(|o| is_bool(o, "knockout"));
                        if ui.checkbox(&mut v, "Cut holes where covered").on_hover_text("Leave out the parts of this fill that objects above it cover").changed() {
                            edits.push(("knockout".into(), (!v).then(|| "False".to_string())));
                        }
                        if v {
                            ui.label("by");
                            let by_fills = objects.iter().all(|o| prepare::knockout_by_fills(o));
                            let mixed = !by_fills && objects.iter().any(|o| prepare::knockout_by_fills(o));
                            if ui
                                .selectable_label(!by_fills && !mixed, "anything")
                                .on_hover_text("Fills, satins and lines above all cut holes")
                                .clicked()
                            {
                                edits.push((prepare::KNOCKOUT_BY.into(), None));
                            }
                            if ui
                                .selectable_label(by_fills, "fills only")
                                .on_hover_text("Only fills above cut holes (a cheek on a face, say); satins and lines sit on top, as they stack well")
                                .clicked()
                            {
                                edits.push((prepare::KNOCKOUT_BY.into(), Some(prepare::KNOCKOUT_BY_FILLS.to_string())));
                            }
                        }
                    }
                    if covers {
                        let mut v = objects.iter().all(|o| is_bool(o, "knockout_cover"));
                        if ui.checkbox(&mut v, "Cut holes below").on_hover_text("Leave out the parts of fills below this object that it covers").changed() {
                            edits.push(("knockout_cover".into(), (!v).then(|| "False".to_string())));
                        }
                    }
                });
            }
        }

        // ---- basting, per object
        if design.metadata.basting != inkstitch_core::design::Basting::None && !ignored {
            let mut v = objects.iter().all(|o| prepare::basted(o));
            if ui
                .checkbox(&mut v, "Include in basting")
                .on_hover_text("Untick to leave this object out of the basting (text, say, which its own underlay holds when its turn comes); the basting is worked out from the other objects")
                .changed()
            {
                edits.push((prepare::BASTING_PARAM.into(), (!v).then(|| "False".to_string())));
            }
        }

        // ---- auto-route: satins (and lines) routed together
        if !ignored && objects.iter().all(|o| prepare::can_route(o, &design.metadata)) {
            self.auto_route_section(ui, &design, &objects, &mut edits);
        }

        // ---- how it is stitched, and why
        if objects.len() == 1 {
            if let Some(report) = self.report_for(&objects[0].id).cloned() {
                egui::CollapsingHeader::new(RichText::new("How this is stitched").strong()).default_open(true).show(ui, |ui| {
                    for e in &report.elements {
                        ui.label(RichText::new(&e.title).strong());
                        for n in &e.notes {
                            ui.label(RichText::new(n).weak());
                        }
                        for w in &e.warnings {
                            ui.label(RichText::new(w).color(Color32::from_rgb(230, 170, 40)));
                        }
                    }
                    for n in &report.notes {
                        ui.label(RichText::new(n).weak());
                    }
                });
            }
        }

        // ---- satin guides: ends and rungs, edited on the canvas
        let satin = self.selected_satin().map(|(obj, info)| (shape::data_rungs(obj), obj.params.contains_key(shape::ENDS_PARAM), info.shape.as_ref().map(|s| s.ends)));
        if let Some((data_rungs, stored_ends, shape_ends)) = satin {
            let is_shape = shape_ends.is_some();
            ui.horizontal_wrapped(|ui| {
                let placing = self.placing == Some(PLACE_RUNG);
                if ui.selectable_label(placing, "Add rung").on_hover_text("Click, then click in the preview where the stitches should run straight across").clicked() {
                    self.placing = if placing { None } else { Some(PLACE_RUNG) };
                }
                if !data_rungs.is_empty() && ui.button("Clear rungs").on_hover_text("Remove the rungs set here (drawn rungs stay)").clicked() {
                    edits.push((shape::RUNGS_PARAM.into(), None));
                }
                if is_shape {
                    if ui.button("Reverse").on_hover_text("Stitch from end B to end A instead").clicked() {
                        if let Some(e) = shape_ends {
                            edits.push((shape::ENDS_PARAM.into(), Some(shape::format_ends(&[e[2], e[3], e[0], e[1]]))));
                            if !data_rungs.is_empty() {
                                let flipped: Vec<(f64, f64)> = data_rungs.iter().map(|(t, u)| (1.0 - u, 1.0 - t)).collect();
                                edits.push((shape::RUNGS_PARAM.into(), Some(shape::format_rungs(&flipped))));
                            }
                        }
                    }
                    if stored_ends && ui.button("Reset ends").on_hover_text("Find the ends automatically again").clicked() {
                        edits.push((shape::ENDS_PARAM.into(), None));
                    }
                }
            });
            ui.label(
                RichText::new(if is_shape {
                    "Drag the A/B squares along the outline to move the ends; Alt-drag a square to widen a point end into a flat one. \
                     Drag rung dots along the rails; right-click a dot to delete its rung."
                } else {
                    "Drag rung dots along the rails; right-click a dot to delete its rung."
                })
                .small()
                .weak(),
            );
        }

        // ---- positions (Ink/Stitch "commands")
        ui.horizontal_wrapped(|ui| {
            for (cmd, label) in POSITION_COMMANDS {
                let has = objects.iter().any(|o| o.commands.iter().any(|c| c.name == cmd));
                let active = self.placing == Some(cmd);
                if ui.selectable_label(active, format!("{}{label}", if has { "* " } else { "Set " })).on_hover_text("Click, then click in the preview to place it").clicked() {
                    self.placing = if active { None } else { Some(cmd) };
                }
                if has && ui.small_button("x").on_hover_text(format!("Remove the {label}")).clicked() {
                    edits.push((format!("at_{cmd}"), None));
                }
            }
        });
        ui.separator();
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.inspector.filter).hint_text("Filter parameters").desired_width(f32::INFINITY));
        });

        // ---- per-kind parameters
        let mut kinds: Vec<ElementKind> = Vec::new();
        for o in &objects {
            for k in inspector::kinds_of(o, threshold) {
                if k == ElementKind::Fill && prepare::is_applique(o) {
                    continue; // the fabric replaces the fill
                }
                if !kinds.contains(&k) {
                    kinds.push(k);
                }
            }
        }
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for kind in kinds {
                let of_kind: Vec<&SourceObject> = objects.iter().copied().filter(|o| inspector::kinds_of(o, threshold).contains(&kind)).collect();
                ui.add_space(4.0);
                ui.label(RichText::new(inspector::kind_label(kind)).strong().size(15.0));
                ui.push_id(inspector::kind_label(kind), |ui| inspector::kind_params(ui, &mut self.inspector, kind, &of_kind, &mut edits));
            }
        });
        self.apply_edits(edits);
    }

    /// Auto-route for the selected objects: put them in a group routed
    /// together, and the group's options (which apply to all its objects).
    fn auto_route_section(&mut self, ui: &mut egui::Ui, design: &inkstitch_core::Design, objects: &[&SourceObject], edits: &mut Vec<inspector::Edit>) {
        let groups: Vec<Option<&str>> = objects.iter().map(|o| prepare::route_group(o)).collect();
        let shared = groups.first().copied().flatten().filter(|g| groups.iter().all(|x| *x == Some(*g)));
        let members = |g: &str| -> Vec<&SourceObject> { design.objects.iter().filter(|o| prepare::route_group(o) == Some(g)).collect() };
        egui::CollapsingHeader::new(RichText::new("Auto-route").strong()).default_open(shared.is_some()).show(ui, |ui| {
            match shared {
                None => {
                    ui.label(
                        RichText::new(
                            "Route satins together as Ink/Stitch's \u{201c}Auto-Route Satin Columns\u{201d} does: cut where a jump would be long, \
                             joined by running stitch hidden under the satins. Your drawing is not changed.",
                        )
                        .weak(),
                    );
                    let into = groups.iter().flatten().next().map(|g| g.to_string());
                    let label = match &into {
                        Some(g) if groups.iter().any(Option::is_none) => format!("Add to route \u{201c}{g}\u{201d}"),
                        Some(_) => "Route together".to_string(),
                        None if objects.len() == 1 => "Start a route".to_string(),
                        None => "Route together".to_string(),
                    };
                    if ui.button(label).on_hover_text("Select the satins (and lines it may travel along) to route as one; add more later").clicked() {
                        let name = into.unwrap_or_else(|| {
                            (1..).map(|n: u32| n.to_string()).find(|n| design.objects.iter().all(|o| prepare::route_group(o) != Some(n.as_str()))).unwrap()
                        });
                        edits.push((prepare::AUTO_ROUTE.into(), Some(name)));
                    }
                }
                Some(g) => {
                    let all = members(g);
                    let satins = all.iter().filter(|o| matches!(inkstitch_core::stitches::auto_satin::routable(o, &design.metadata), Some(ElementKind::Satin | ElementKind::ShapeSatin))).count();
                    ui.horizontal_wrapped(|ui| {
                        ui.label(format!("Route \u{201c}{g}\u{201d}: {} object{}", all.len(), if all.len() == 1 { "" } else { "s" }));
                        if all.len() > objects.len() && ui.small_button("Select all").clicked() {
                            self.selection = all.iter().map(|o| o.id.clone()).collect();
                            if self.source == Source::Affinity {
                                let _ = self.bridge.tx.send(BridgeCommand::Select(self.selection.clone()));
                            }
                        }
                        if ui.small_button("Leave route").on_hover_text("Sew the selected objects as drawn again").clicked() {
                            edits.push((prepare::AUTO_ROUTE.into(), None));
                            edits.push((prepare::AUTO_ROUTE_ORDER.into(), None));
                            edits.push((prepare::AUTO_ROUTE_TRIM.into(), None));
                            for (cmd, _) in ROUTE_COMMANDS {
                                edits.push((format!("at_{cmd}"), None));
                            }
                        }
                    });
                    if satins == 0 {
                        ui.label(RichText::new("A route needs at least one satin column.").color(Color32::from_rgb(230, 170, 40)));
                    }
                    let ids: Vec<String> = all.iter().map(|o| o.id.clone()).collect();
                    let flag = |k: &str| all.iter().any(|o| inkstitch_core::params::ParamAccess::get_boolean_param(*o, k, false));
                    let mut order = flag(prepare::AUTO_ROUTE_ORDER);
                    let mut trim = flag(prepare::AUTO_ROUTE_TRIM);
                    let mut group_edits: Vec<inspector::Edit> = Vec::new();
                    ui.horizontal_wrapped(|ui| {
                        if ui.checkbox(&mut order, "Keep layer order").on_hover_text("Sew the objects in their layer order instead of the order with the shortest jumps").changed() {
                            group_edits.push((prepare::AUTO_ROUTE_ORDER.into(), order.then(|| "True".to_string())));
                        }
                        if ui.checkbox(&mut trim, "Trim jumps").on_hover_text("Trim where a jump would show, instead of leaving the jump thread").changed() {
                            group_edits.push((prepare::AUTO_ROUTE_TRIM.into(), trim.then(|| "True".to_string())));
                        }
                    });
                    ui.horizontal_wrapped(|ui| {
                        for (cmd, label) in ROUTE_COMMANDS {
                            let has = all.iter().any(|o| o.commands.iter().any(|c| c.name == cmd));
                            let active = self.placing == Some(cmd);
                            if ui
                                .selectable_label(active, format!("{}{label}", if has { "* " } else { "Set " }))
                                .on_hover_text("Click, then click in the preview: the route starts (ends) at the point of the route nearest to it")
                                .clicked()
                            {
                                self.placing = if active { None } else { Some(cmd) };
                            }
                            if has && ui.small_button("x").on_hover_text(format!("Remove the {label}")).clicked() {
                                group_edits.push((format!("at_{cmd}"), None));
                            }
                        }
                    });
                    // the group's options are kept on all of its objects
                    self.apply_edits_on(ids, group_edits);
                }
            }
        });
    }

    /// Change the design-wide settings (remembered per document).
    fn set_metadata(&mut self, f: impl FnOnce(&mut inkstitch_core::Metadata)) {
        let mut m = self.design.metadata.clone();
        f(&mut m);
        if m != self.design.metadata {
            self.doc_settings.insert(self.doc_key.clone(), m.clone());
            let mut design = (*self.design).clone();
            design.metadata = m;
            self.set_design(design, false);
        }
    }

    fn design_settings(&mut self, ui: &mut egui::Ui) {
        ui.add_space(12.0);
        ui.separator();
        ui.label(RichText::new("Design settings").strong().size(15.0));
        let mut m = self.design.metadata.clone();
        egui::Grid::new("design-settings").num_columns(2).show(ui, |ui| {
            ui.label("Minimum stitch length").on_hover_text("Stitches shorter than this are dropped");
            ui.add(egui::DragValue::new(&mut m.min_stitch_len_mm).range(0.0..=5.0).speed(0.01).suffix(" mm"));
            ui.end_row();
            ui.label("Minimum jump length").on_hover_text("Moves shorter than this between objects are sewn through without tying off");
            ui.add(egui::DragValue::new(&mut m.collapse_len_mm).range(0.0..=50.0).speed(0.05).suffix(" mm"));
            ui.end_row();
            ui.label("Trim long jumps").on_hover_text(
                "Cut the thread before every jump longer than this, as if \u{201c}Trim after\u{201d} were set there, so you do not have to snip it. \
                 Off: cuts only where an object asks for one (as Ink/Stitch does)",
            );
            ui.horizontal(|ui| {
                let mut on = m.trim_jumps_longer_than_mm.is_some();
                if ui.checkbox(&mut on, "").changed() {
                    m.trim_jumps_longer_than_mm = on.then_some(5.0);
                }
                if let Some(v) = m.trim_jumps_longer_than_mm.as_mut() {
                    ui.label("longer than");
                    ui.add(egui::DragValue::new(v).range(0.5..=100.0).speed(0.05).suffix(" mm"));
                }
            });
            ui.end_row();
            ui.label("Minimum satin width").on_hover_text("Strokes at least this wide can be sewn as satin columns");
            ui.add(egui::DragValue::new(&mut m.min_satin_stroke_width_mm).range(0.0..=10.0).speed(0.01).suffix(" mm"));
            ui.end_row();
            ui.label("Rotate on export");
            ui.add(egui::DragValue::new(&mut m.rotate_on_export).range(-360.0..=360.0).speed(1.0).suffix("°"));
            ui.end_row();
            ui.label("Knock out covered areas").on_hover_text(
                "Leave out the parts of fills that objects above them cover (a pupil on the white of an eye), so threads do not pile up under threads that hide them",
            );
            ui.checkbox(&mut m.knockout, "");
            ui.end_row();
            if m.knockout {
                ui.label("Knock-out overlap").on_hover_text("How far a fill still reaches under the object covering it, so no gap opens at the edge");
                ui.add(egui::DragValue::new(&mut m.knockout_overlap_mm).range(0.0..=5.0).speed(0.01).suffix(" mm"));
                ui.end_row();
            }
            ui.label("Automatic stitch order").on_hover_text("Fewer colour changes and shorter jumps; overlapping objects keep their stacking order");
            ui.checkbox(&mut m.auto_order, "");
            ui.end_row();
            use inkstitch_core::design::Basting;
            ui.label("Basting").on_hover_text("A long running stitch sewn first to hold fabric and stabiliser together; no lock stitches, so it pulls out easily");
            ui.horizontal(|ui| {
                ui.selectable_value(&mut m.basting, Basting::None, "None");
                ui.selectable_value(&mut m.basting, Basting::Box, "Box").on_hover_text("A rectangle around the design");
                ui.selectable_value(&mut m.basting, Basting::Outline, "Outline").on_hover_text("Follows the design's shape");
                ui.selectable_value(&mut m.basting, Basting::Islands, "Under each part")
                    .on_hover_text("A line just inside each separate part of the design, so the stitching covers it and it never needs cutting out; parts too thin for that (letters) get a line along their middle, under the satin");
            });
            ui.end_row();
            if m.basting != Basting::None {
                ui.label("Basting distance").on_hover_text(
                    "How far outside the design's edge the basting runs. For an outline, a negative distance runs it inside the edge: \
                     −(half a border satin's width + 0.25 mm) puts it under the satin's middle, where it is covered and stays in.",
                );
                let lowest = if matches!(m.basting, Basting::Outline | Basting::Islands) { -5.0 } else { 0.0 };
                // under each part, the line is always inside
                let highest = if m.basting == Basting::Islands { -inkstitch_core::prepare::ISLAND_BASTING_MIN_INSET_MM } else { 30.0 };
                if m.basting_margin_mm < lowest {
                    m.basting_margin_mm = lowest;
                }
                if m.basting_margin_mm > highest {
                    m.basting_margin_mm = -1.0;
                }
                ui.add(egui::DragValue::new(&mut m.basting_margin_mm).range(lowest..=highest).speed(0.05).suffix(" mm"));
                ui.end_row();
                if m.basting == Basting::Outline {
                    ui.label("Bridge notches narrower than").on_hover_text(
                        "Run the basting straight across notches in the design narrower than this (where an arm meets a leg), \
                         instead of into them, where high-pile fabric would not follow it. Inside corners elsewhere are rounded \
                         off to half this. Where it crosses bare fabric it is pulled out afterwards. 0: follow every notch",
                    );
                    ui.add(egui::DragValue::new(&mut m.basting_bridge_mm).range(0.0..=40.0).speed(0.1).suffix(" mm"));
                    ui.end_row();
                }
                ui.label("Basting stitch length");
                ui.add(egui::DragValue::new(&mut m.basting_stitch_mm).range(1.0..=12.0).speed(0.05).suffix(" mm"));
                ui.end_row();
            }
        });
        if m != self.design.metadata {
            self.doc_settings.insert(self.doc_key.clone(), m.clone());
            let mut design = (*self.design).clone();
            design.metadata = m;
            self.set_design(design, false);
        }
    }

    /// What to do next, shown while there is nothing to preview.
    fn welcome(&self, ui: &mut egui::Ui, canvas: egui::Rect) {
        let (title, steps): (&str, &[&str]) = match &self.connection {
            _ if !self.live => ("Nothing open", &["Tick Follow Affinity to work on the document open in Affinity, or choose Open SVG…"]),
            ConnectionStatus::Connecting => ("Connecting to Affinity…", &[]),
            ConnectionStatus::Unavailable(_) => (
                "Connect to Affinity",
                &[
                    "1.  Open Affinity (version 3.3 or later).",
                    "2.  Open Affinity's Settings and choose Model Context Protocol.",
                    "3.  Turn on Enable Affinity MCP. The other permissions there can stay off.",
                    "4.  Open your design. It appears here by itself.",
                    "No Affinity? Choose Open SVG… or drag an SVG file here.",
                ],
            ),
            ConnectionStatus::NoDocument => ("Open a document in Affinity", &["Its shapes and lines appear here, stitched, as you draw."]),
            ConnectionStatus::Connected { .. } => (
                "Draw something in Affinity",
                &["Filled shapes become fills and lines become stitching. Select an object to choose how it is sewn."],
            ),
        };
        let area = egui::Rect::from_center_size(canvas.center(), egui::vec2((canvas.width() - 32.0).clamp(120.0, 420.0), 220.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(area).layout(egui::Layout::top_down(egui::Align::Min)), |ui| {
            ui.heading(title);
            for step in steps {
                ui.add_space(4.0);
                ui.label(*step);
            }
        });
    }

    fn canvas(&mut self, ui: &mut egui::Ui) {
        let selected = self.selected_indices();
        let mut markers: Vec<(Pos2, &str)> = Vec::new();
        for o in self.design.objects.iter().filter(|o| self.selection.contains(&o.id)) {
            for c in &o.commands {
                if let Some(label) = command_label(&c.name) {
                    markers.push((Pos2::new(c.target_point.x as f32, c.target_point.y as f32), label));
                }
            }
        }
        let placing_label = if self.placing == Some(PLACE_RUNG) {
            Some("rung (where stitches should run straight across)")
        } else {
            self.placing.and_then(command_label)
        };
        let overlay = self.satin_overlay();
        self.update_realistic(ui.ctx(), ui.available_rect_before_wrap());
        let realistic: Vec<_> = self.realistic_tex.iter().chain(&self.detail_tex).map(|(t, r)| (t.id(), *r)).collect();
        let out = simulator::canvas(ui, &mut self.view, self.flat.as_ref(), self.outlines.as_ref(), self.position, &selected, &markers, placing_label, overlay.as_ref(), &realistic);
        if self.design.objects.is_empty() {
            self.welcome(ui, out.response.rect);
        }
        let alt = ui.input(|i| i.modifiers.alt);
        self.handle_overlay_events(out.handle_events.clone(), alt);
        if let Some(text) = out.hovered_stitch.and_then(|i| self.describe_stitch(i)) {
            out.response.clone().on_hover_text_at_pointer(text);
        }
        if let Some(p) = out.clicked {
            if self.placing == Some(PLACE_RUNG) {
                self.placing = None;
                self.add_rung_at(p);
            } else if let Some(cmd) = self.placing.take() {
                let point = inkstitch_core::Point::new(p.x as f64, p.y as f64);
                let design = self.design.clone();
                // one tag value per object: each stores the point relative to its own bounds
                let mut ids = self.selection.clone();
                if cmd.starts_with("autoroute_") {
                    // a route has one start (end): on the first selected object, off the rest of its group
                    ids.truncate(1);
                    let group = design.objects.iter().find(|o| Some(&o.id) == ids.first()).and_then(|o| prepare::route_group(o).map(str::to_string));
                    let others: Vec<String> = design
                        .objects
                        .iter()
                        .filter(|o| !ids.contains(&o.id) && group.is_some() && prepare::route_group(o) == group.as_deref() && o.commands.iter().any(|c| c.name == cmd))
                        .map(|o| o.id.clone())
                        .collect();
                    self.apply_edits_on(others, vec![(format!("at_{cmd}"), None)]);
                }
                for id in ids {
                    if let Some(bbox) = design.objects.iter().find(|o| o.id == id).and_then(object_bbox) {
                        let saved = std::mem::replace(&mut self.selection, vec![id]);
                        self.apply_edits(vec![(format!("at_{cmd}"), Some(affinity_bridge::affinity::encode_position(point, bbox)))]);
                        self.selection = saved;
                    }
                }
            } else if let Some(flat) = &self.flat {
                let upto = self.position.floor() as usize;
                let hit = simulator::pick(flat, p, upto, 8.0 / self.view.zoom + 0.6 * PIXELS_PER_MM as f32);
                let extend = ui.input(|i| i.modifiers.command || i.modifiers.shift);
                match hit.and_then(|i| self.design.objects.get(flat.source[i] as usize)).map(|o| o.id.clone()) {
                    Some(id) => self.select(id, extend),
                    None if !extend => {
                        self.selection.clear();
                        if self.source == Source::Affinity {
                            let _ = self.bridge.tx.send(BridgeCommand::Select(Vec::new()));
                        }
                    }
                    None => {}
                }
            }
        }
    }
}

impl App {
    /// Asks for a new realistic picture when the plan, the playback position, the thread
    /// or the light changed, and takes in finished ones. Zoomed in beyond that picture's
    /// resolution, also asks for a close-up of the part in view, once the view keeps still.
    fn update_realistic(&mut self, ctx: &egui::Context, canvas: egui::Rect) {
        while let Ok(r) = self.renderer.rx.try_recv() {
            let tex = ctx.load_texture("realistic view", r.image, egui::TextureOptions::LINEAR);
            if r.detail {
                self.detail_tex = Some((tex, r.rect));
                self.detail_shown = Some(r.key);
            } else {
                self.realistic_tex = Some((tex, r.rect));
                self.realistic_shown = Some(r.key);
            }
        }
        if !self.view.realistic {
            return;
        }
        let Some(f) = self.flat.as_ref() else { return };
        let Some(bounds) = f.bounds else { return };
        let upto = (self.position.max(0.0) as usize).min(f.len().saturating_sub(1));
        let l = self.view.lighting;
        let thread = realistic::Thread::weight_40(self.view.fibre);
        fn hash(v: impl std::hash::Hash) -> u64 {
            use std::hash::Hasher;
            let mut h = std::collections::hash_map::DefaultHasher::new();
            v.hash(&mut h);
            h.finish()
        }
        let stitches_key = hash((self.plan_generation, upto, self.view.fibre));
        let key = hash((stitches_key, l.azimuth.to_bits(), l.elevation.to_bits(), l.fabric.to_array()));
        if self.realistic_segs.as_ref().map(|s| s.0) != Some(stitches_key) {
            self.realistic_segs = Some((stitches_key, Arc::new(f.thread_segments(upto))));
        }
        let Some((_, segs)) = &self.realistic_segs else { return };
        let job = realistic::Job { key, stitches_key, segs: segs.clone(), bounds, detail: None, lighting: l, thread };
        if self.realistic_sent != Some(key) {
            self.realistic_sent = Some(key);
            // (a close-up of what was there before would hide the change)
            self.detail_tex = None;
            self.renderer.request(job.clone());
        }

        // ---- the close-up
        let ppp = ctx.pixels_per_point();
        let scale = self.view.zoom * ppp * inkstitch_core::geom::PIXELS_PER_MM as f32;
        let part = egui::Rect::from_center_size(self.view.center, canvas.size() / self.view.zoom).intersect(realistic::picture_area(bounds));
        // (not while the first picture waits to be fitted to the window)
        if self.view.needs_fit || self.playing || scale < 1.15 * realistic::whole_scale(bounds) || !part.is_positive() {
            self.detail_tex = None;
            self.detail_wanted = None;
            self.detail_sent = None;
            return;
        }
        let wanted = hash((key, scale.to_bits(), [part.min.x, part.min.y, part.max.x, part.max.y].map(f32::to_bits)));
        if self.detail_wanted.map(|w| w.0) != Some(wanted) {
            self.detail_wanted = Some((wanted, std::time::Instant::now()));
        }
        let Some((_, since)) = self.detail_wanted else { return };
        const STILL: std::time::Duration = std::time::Duration::from_millis(100);
        if self.detail_sent != Some(wanted) {
            if since.elapsed() >= STILL {
                self.detail_sent = Some(wanted);
                self.renderer.request(realistic::Job { key: wanted, detail: Some(realistic::Detail { area: part, scale }), ..job });
            } else {
                ctx.request_repaint_after(STILL);
            }
        }
    }

    fn handle_screenshot(&mut self, ui: &mut egui::Ui) {
        if self.screenshot.is_none() {
            return;
        }
        // in the realistic view, wait for the picture of the current plan
        let picture_ready = !self.view.realistic
            || (self.realistic_sent.is_some() && self.realistic_shown == self.realistic_sent && self.detail_wanted.is_none_or(|w| self.detail_shown == Some(w.0)));
        if !self.generating && self.result.is_some() && picture_ready {
            self.frames_since_ready += 1;
            if self.frames_since_ready == 8 {
                let path = self.screenshot.take().unwrap_or_default();
                let callback = egui::ScreenshotCallback::new(move |image: Arc<egui::ColorImage>| {
                    let [w, h] = image.size();
                    let bytes: Vec<u8> = image.pixels().iter().flat_map(|c| c.to_array()).collect();
                    let result = std::fs::File::create(&path).map_err(|e| e.to_string()).and_then(|f| {
                        let mut enc = png::Encoder::new(std::io::BufWriter::new(f), w as u32, h as u32);
                        enc.set_color(png::ColorType::Rgba);
                        enc.set_depth(png::BitDepth::Eight);
                        enc.write_header().and_then(|mut wr| wr.write_image_data(&bytes)).map_err(|e| e.to_string())
                    });
                    if let Err(e) = result {
                        eprintln!("screenshot failed: {e}");
                        std::process::exit(1);
                    }
                    std::process::exit(0);
                });
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Screenshot(callback));
            }
        }
        ui.ctx().request_repaint();
    }
}

/// What this is and whose work it stands on.
fn about(ui: &mut egui::Ui) {
    ui.set_max_width(340.0);
    ui.strong(concat!("Satinette ", env!("CARGO_PKG_VERSION")));
    ui.label("Plans machine embroidery from Affinity drawings. Not made or endorsed by Ink/Stitch, Inkscape, Canva or Affinity.");
    ui.add_space(6.0);
    ui.strong("Built on Ink/Stitch");
    ui.label(
        "The stitch engine is a translation of Ink/Stitch, the free embroidery extension for Inkscape, and owes its fills, satins and \
         lettering to the people who made it. They have no part in this app: please don't take its problems to them.",
    );
    ui.hyperlink_to("inkstitch.org", "https://inkstitch.org");
    ui.add_space(6.0);
    ui.label("Free software under the GNU GPL, version 3 or later, with no warranty.");
    ui.hyperlink_to("Source, guides and credits", env!("CARGO_PKG_REPOSITORY"));
}

/// Stitches a minute: a usual top embroidery speed of home machines, and the range offered.
const MACHINE_SPEED_DEFAULT: f64 = 660.0;
const MACHINE_SPEEDS: std::ops::RangeInclusive<f64> = 100.0..=1500.0;

/// Machine time at `speed` stitches a minute, not counting thread changes.
fn sewing_time(stitches: usize, speed: f64) -> String {
    let minutes = stitches as f64 / speed;
    if minutes < 1.0 {
        format!("{:.0} s", minutes * 60.0)
    } else if minutes < 60.0 {
        format!("{minutes:.0} min")
    } else {
        format!("{:.0} h {:02.0} min", (minutes / 60.0).floor(), minutes % 60.0)
    }
}

fn object_bbox(o: &SourceObject) -> Option<(inkstitch_core::Point, inkstitch_core::Point)> {
    inkstitch_core::geom::bounding_box(o.path.iter().flat_map(|sp| sp.nodes.iter().map(|n| n[1])))
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.drain_workers();
        if self.playing {
            let last = self.flat.as_ref().map(|f| f.len().saturating_sub(1)).unwrap_or(0) as f32;
            let dt = ctx.input(|i| i.stable_dt).min(0.1);
            self.position = (self.position.min(last) + self.speed * dt).min(last);
            if self.position >= last {
                self.playing = false;
            }
            ctx.request_repaint();
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        if let Ok(text) = serde_json::to_string(&self.doc_settings) {
            storage.set_string("doc_settings", text);
        }
        storage.set_string("line_width_mm", self.view.line_width_mm.to_string());
        storage.set_string("realistic", self.view.realistic.to_string());
        storage.set_string("fibre", self.view.fibre.name().to_string());
        storage.set_string("light_azimuth", self.view.lighting.azimuth.to_string());
        storage.set_string("light_elevation", self.view.lighting.elevation.to_string());
        storage.set_string("export_format", self.export_format.extension().to_string());
        storage.set_string("machine_speed", self.machine_speed.to_string());
        storage.set_string("hoops", simulator::hoops_to_string(&self.view.hoops));
        let f = self.view.lighting.fabric;
        storage.set_string("fabric_colour", format!("#{:02x}{:02x}{:02x}", f.r(), f.g(), f.b()));
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let typing = ui.ctx().memory(|m| m.focused().is_some());
        if !typing {
            let last = self.flat.as_ref().map(|f| f.len().saturating_sub(1)).unwrap_or(0) as f32;
            let (space, left, right, esc, shift) = ui.input(|i| {
                (i.key_pressed(egui::Key::Space), i.key_pressed(egui::Key::ArrowLeft), i.key_pressed(egui::Key::ArrowRight), i.key_pressed(egui::Key::Escape), i.modifiers.shift)
            });
            if space {
                self.toggle_play(last);
            }
            let step = if shift { 10.0 } else { 1.0 };
            if left {
                self.playing = false;
                self.position = (self.position.min(last) - step).max(0.0).floor();
            }
            if right {
                self.playing = false;
                self.position = (self.position.min(last) + step).min(last).floor();
            }
            if esc {
                self.placing = None;
            }
        }
        self.handle_screenshot(ui);
        let dropped: Option<PathBuf> = ui.input(|i| i.raw.dropped_files.first().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()));
        if let Some(path) = dropped {
            self.open_file(path);
        }

        egui::Panel::top("top").show(ui, |ui| {
            ui.add_space(4.0);
            self.top_bar(ui);
            ui.add_space(4.0);
        });
        egui::Panel::bottom("bottom").show(ui, |ui| {
            ui.add_space(4.0);
            self.playback_bar(ui);
            ui.add_space(4.0);
        });
        egui::Panel::left("objects").default_size(220.0).resizable(true).show(ui, |ui| self.object_list(ui));
        egui::Panel::right("inspector").default_size(330.0).resizable(true).show(ui, |ui| self.inspector_panel(ui));
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| self.canvas(ui));
    }
}

fn main() -> eframe::Result {
    let mut open = None;
    let mut screenshot = None;
    let mut size: Option<[f32; 2]> = None;
    let mut select = None;
    let mut flags = (false, false, None);
    let mut line_width: Option<f32> = None;
    let mut realistic = false;
    let mut light: Option<(f32, f32)> = None;
    let mut rayon = false;
    let mut sewn: Option<f32> = None;
    let mut close_up: Option<[f32; 3]> = None;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--screenshot" => screenshot = args.next().map(PathBuf::from),
            "--select" => select = args.next().and_then(|v| v.parse().ok()),
            // drawn thread width in mm (e.g. 0.4 to judge how a fill will look sewn)
            "--line-width" => line_width = args.next().and_then(|v| v.parse::<f32>().ok()),
            // show the realistic view
            "--realistic" => realistic = true,
            // for pictures of the app: a window of exactly this size (points), default settings, no connection to Affinity
            "--size" => size = args.next().and_then(|v| v.split_once('x').and_then(|(w, h)| Some([w.parse::<f32>().ok()?, h.parse::<f32>().ok()?]))),
            // as it is after this many stitches
            "--sewn" => sewn = args.next().and_then(|v| v.parse().ok()),
            // the realistic view in rayon
            "--rayon" => rayon = true,
            // look at this part of the design: X,Y,WIDTH in mm, X and Y from its top left corner
            "--close-up" => close_up = args.next().and_then(|v| v.split(',').map(|n| n.parse().ok()).collect::<Option<Vec<f32>>>()?.try_into().ok()),
            // the realistic view's light: azimuth,elevation in degrees
            "--light" => light = args.next().and_then(|v| v.split_once(',').and_then(|(a, e)| Some((a.parse::<f32>().ok()?, e.parse::<f32>().ok()?)))),
            // for checking the UI: turn these design settings on for the opened file
            "--knockout" => flags.0 = true,
            "--auto-order" => flags.1 = true,
            "--basting" => {
                use inkstitch_core::design::Basting;
                flags.2 = match args.next().as_deref() {
                    Some("box") => Some(Basting::Box),
                    Some("outline") => Some(Basting::Outline),
                    Some("islands") => Some(Basting::Islands),
                    _ => None,
                }
            }
            _ => open = Some(PathBuf::from(a)),
        }
    }
    let mut viewport = egui::ViewportBuilder::default().with_title("Satinette").with_inner_size([1280.0, 800.0]).with_min_inner_size([760.0, 480.0]);
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../../../assets/icon-256.png")) {
        viewport = viewport.with_icon(icon);
    }
    if let Some(size) = size {
        // (fixed, so that window managers that arrange windows leave it alone)
        viewport = viewport.with_inner_size(size).with_min_inner_size(size).with_max_inner_size(size).with_resizable(false);
    }
    let options = eframe::NativeOptions {
        viewport,
        // Remember the window's size and position (and therefore which
        // display it lives on) between launches.
        persist_window: screenshot.is_none() && size.is_none(),
        // (a file that does not exist: no remembered window or settings)
        persistence_path: size.map(|_| std::env::temp_dir().join(format!("satinette-{}.ron", std::process::id()))),
        ..Default::default()
    };
    eframe::run_native("Satinette", options, Box::new(move |cc| {
        let mut app = App::new(cc, open, screenshot, select, flags, line_width, realistic, size.is_none());
        if let Some((azimuth, elevation)) = light {
            app.view.lighting.azimuth = azimuth;
            app.view.lighting.elevation = elevation;
        }
        if rayon {
            app.view.fibre = realistic::Fibre::Rayon;
        }
        app.view.close_up = close_up;
        if let Some(n) = sewn {
            (app.position, app.opens_at) = (n, n);
        }
        if size.is_some() && realistic {
            app.view.show_jumps = false;
            app.view.show_commands = false;
            app.view.show_needle = false;
        }
        Ok(Box::new(app))
    }))
}
