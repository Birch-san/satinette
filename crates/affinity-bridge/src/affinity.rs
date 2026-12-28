//! High-level operations on a running Affinity: read the document as a
//! [`Design`], watch for changes, write embroidery parameters back.
//!
//! Everything goes through Affinity's `execute_script` MCP tool; the scripts
//! live in `../js`. Embroidery parameters are stored on the objects
//! themselves as Affinity tags named `inkstitch:<param>`, so they travel with
//! the document (and with copy/paste) and edits are undoable in Affinity.

use crate::mcp::{McpClient, McpError};
use inkstitch_core::design::{Color, Command, Design, GradientStop, Paint, SourceObject};
use inkstitch_core::geom::{Affine, Point, SubPath};
use inkstitch_core::schema::schema;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::time::Duration;
use thiserror::Error;

const JS_COMMON: &str = include_str!("../js/common.js");
const JS_SNAPSHOT: &str = include_str!("../js/snapshot.js");
const JS_POLL: &str = include_str!("../js/poll.js");
const JS_SET_TAGS: &str = include_str!("../js/set_tags.js");
const JS_SELECT: &str = include_str!("../js/select.js");
const JS_IMAGE_PIXELS: &str = include_str!("../js/image_pixels.js");

const MARK_BEGIN: &str = "@@STITCH-BEGIN@@";
const MARK_END: &str = "@@STITCH-END@@";

/// Where Affinity's MCP server listens by default.
pub const DEFAULT_URLS: [&str; 3] = ["http://localhost:6767/sse", "http://127.0.0.1:6767/sse", "http://[::1]:6767/sse"];

/// Commands that carry a position. Stored as a tag `at_<name>` holding the
/// position as fractions of the object's bounding box ("u v"), so the point
/// follows the object when it is moved or scaled in Affinity.
pub const POSITION_COMMANDS: [&str; 5] = ["starting_point", "ending_point", "target_point", "autoroute_start", "autoroute_end"];

/// Tag holding an object's position in the stitching sequence when it should
/// differ from its place in the layer stack. Objects without it use their
/// index in the layer stack (bottom-most = 0) as the key, so a value of 2.5
/// means "between the third and fourth objects".
pub const STITCH_ORDER: &str = "stitch_order";

/// The sort key of each object, given the objects in layer order.
pub fn stitch_order_keys(objects: &[SourceObject], layer_index: impl Fn(&SourceObject) -> f64) -> Vec<f64> {
    objects.iter().map(|o| o.params.get(STITCH_ORDER).and_then(|v| v.trim().parse::<f64>().ok()).unwrap_or_else(|| layer_index(o))).collect()
}

#[derive(Debug, Error)]
pub enum BridgeError {
    #[error(transparent)]
    Mcp(#[from] McpError),
    #[error("Affinity's MCP server is not reachable. Open Affinity and enable its MCP server in Settings. ({0})")]
    NotRunning(String),
    #[error("no document is open in Affinity")]
    NoDocument,
    #[error("Affinity reported a script error: {0}")]
    Script(String),
    #[error("unexpected reply from Affinity: {0}")]
    BadReply(String),
}

pub struct Affinity {
    client: McpClient,
    script_tool: String,
    script_arg: String,
    /// Image pixels by image id: (size read at, pixels), so a snapshot only
    /// reads an image once.
    image_cache: std::sync::Mutex<std::collections::HashMap<String, ([i64; 4], CachedPixels)>>,
}

#[derive(Clone)]
struct CachedPixels {
    x0: i64,
    y0: i64,
    width: usize,
    height: usize,
    stride: usize,
    rgb: std::sync::Arc<Vec<u8>>,
}

#[derive(Deserialize)]
struct RawImage {
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    hidden: bool,
    width: usize,
    height: usize,
    /// Affinity's [a, b, tx, c, d, ty], pixel to spread.
    transform: [f64; 6],
}

#[derive(Deserialize)]
struct RawPixels {
    x0: i64,
    y0: i64,
    width: usize,
    height: usize,
    stride: usize,
    data: String,
}

/// Result of [`Affinity::poll`].
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct PollState {
    pub title: String,
    #[serde(default)]
    pub path: String,
    pub digest: u32,
    pub count: u32,
    pub selection: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct Snapshot {
    pub design: Design,
    pub selection: Vec<String>,
    /// Objects present in the document but hidden (not stitched).
    pub hidden: Vec<String>,
    pub document_path: String,
    pub warnings: Vec<String>,
}

#[derive(Deserialize)]
struct RawPaint {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    rgba: Option<Vec<f64>>,
    /// linear gradients: end points in spread coordinates and `[position, r, g, b, a]` stops
    #[serde(default)]
    start: Option<[f64; 2]>,
    #[serde(default)]
    end: Option<[f64; 2]>,
    #[serde(default)]
    stops: Option<Vec<Vec<f64>>>,
    /// the object's own x axis in spread coordinates (origin and unit point)
    #[serde(default, rename = "axisStart")]
    axis_start: Option<[f64; 2]>,
    #[serde(default, rename = "axisEnd")]
    axis_end: Option<[f64; 2]>,
}

#[derive(Deserialize)]
struct RawCurve {
    closed: bool,
    start: [f64; 2],
    segs: Vec<[f64; 6]>,
    /// closed with a relative `z` in Affinity's SVG export (plain rectangles, exported as `<rect>`)
    #[serde(default, rename = "relativeClose")]
    relative_close: bool,
}

#[derive(Deserialize)]
struct RawObject {
    id: String,
    #[serde(default)]
    label: String,
    #[serde(default)]
    hidden: bool,
    curves: Vec<RawCurve>,
    fill: RawPaint,
    stroke: RawPaint,
    #[serde(rename = "strokeWidth", default)]
    stroke_width: f64,
    /// Affinity's `strokeAlignment`: "Center", "Inside" or "Outside".
    #[serde(rename = "strokeAlignment", default)]
    stroke_alignment: String,
    /// Affinity's pressure curve: Bézier control points in (position, pressure).
    #[serde(rename = "strokePressure", default)]
    stroke_pressure: Option<Vec<[f64; 2]>>,
    /// The stroke's cap, join and mitre limit.
    #[serde(rename = "lineStyle", default)]
    line_style: Option<RawLineStyle>,
    #[serde(default)]
    tags: BTreeMap<String, String>,
    /// The group that warps this object in Affinity (its warp cannot be read): its name.
    #[serde(rename = "warpedBy", default)]
    warped_by: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawLineStyle {
    #[serde(default)]
    cap: Option<String>,
    #[serde(default)]
    join: Option<String>,
    #[serde(rename = "miterLimit", default)]
    miter_limit: Option<f64>,
}

#[derive(Deserialize)]
struct RawSnapshot {
    #[serde(default)]
    title: String,
    #[serde(default)]
    path: String,
    dpi: f64,
    objects: Vec<RawObject>,
    #[serde(default)]
    selection: Vec<String>,
    #[serde(default)]
    errors: Vec<Value>,
    #[serde(default)]
    images: Vec<RawImage>,
}

/// Every tag name the bridge reads from objects.
pub fn param_keys() -> Vec<String> {
    let s = schema();
    let mut keys: Vec<String> =
        s.common.iter().chain(&s.fill).chain(&s.stroke).chain(&s.satin).map(|p| p.name.clone()).collect();
    use inkstitch_core::elements::satin::shape;
    // our own parameters (not Ink/Stitch's): satins described as data
    for extra in ["satin_column", "ignore_object", "stroke_first", "fill", STITCH_ORDER, shape::SHAPE_PARAM, shape::ENDS_PARAM, shape::RUNGS_PARAM, "knockout", "knockout_cover", inkstitch_core::prepare::KNOCKOUT_BY, inkstitch_core::prepare::BASTING_PARAM, "applique", "applique_cover_width_mm", "applique_tackdown"] {
        keys.push(extra.to_string());
    }
    keys.extend(inkstitch_core::prepare::LETTERING_KEYS.iter().map(|k| k.to_string()));
    keys.extend(inkstitch_core::prepare::AUTO_ROUTE_KEYS.iter().map(|k| k.to_string()));
    for cmd in POSITION_COMMANDS {
        keys.push(format!("at_{cmd}"));
    }
    keys.sort();
    keys.dedup();
    keys
}

fn first_string_property(tool: &Value) -> Option<String> {
    let schema = tool.get("inputSchema")?;
    if let Some(req) = schema.get("required").and_then(Value::as_array) {
        if let Some(name) = req.first().and_then(Value::as_str) {
            return Some(name.to_string());
        }
    }
    schema.get("properties")?.as_object()?.keys().next().cloned()
}

impl Affinity {
    /// Connect to the first reachable default address.
    pub fn connect() -> Result<Affinity, BridgeError> {
        let mut last = String::new();
        for url in DEFAULT_URLS {
            match Affinity::connect_to(url) {
                Ok(a) => return Ok(a),
                Err(BridgeError::Mcp(McpError::Connect { reason, .. })) => last = reason,
                Err(other) => return Err(other),
            }
        }
        Err(BridgeError::NotRunning(last))
    }

    pub fn connect_to(sse_url: &str) -> Result<Affinity, BridgeError> {
        let client = McpClient::connect(sse_url, "satinette")?;
        let tools = client.list_tools()?;
        let find = |needle: &str| {
            tools.iter().find(|t| t.get("name").and_then(Value::as_str).map(|n| n.contains(needle)).unwrap_or(false))
        };
        let script = find("execute_script").ok_or_else(|| BridgeError::BadReply("server has no execute_script tool".into()))?;
        let script_tool = script.get("name").and_then(Value::as_str).unwrap_or("execute_script").to_string();
        let script_arg = first_string_property(script).unwrap_or_else(|| "script".to_string());

        // The server refuses to run scripts until the SDK "preamble" topic has
        // been read in this session.
        if let Some(read) = find("read_sdk_documentation") {
            let read_name = read.get("name").and_then(Value::as_str).unwrap_or("read_sdk_documentation").to_string();
            let read_arg = first_string_property(read).unwrap_or_else(|| "filename".to_string());
            let mut topic = "preamble".to_string();
            if let Some(list) = find("list_sdk_documentation").and_then(|t| t.get("name")).and_then(Value::as_str) {
                if let Ok(out) = client.call_tool(list, json!({}), Duration::from_secs(10)) {
                    if let Some(name) = out
                        .text
                        .split(|c: char| c.is_whitespace() || matches!(c, '"' | ',' | '[' | ']' | '`' | '\''))
                        .find(|w| w.to_ascii_lowercase().contains("preamble"))
                    {
                        topic = name.trim_matches(|c: char| matches!(c, '-' | '*' | ':')).to_string();
                    }
                }
            }
            let _ = client.call_tool(&read_name, json!({ read_arg: topic }), Duration::from_secs(10));
        }
        Ok(Affinity { client, script_tool, script_arg, image_cache: Default::default() })
    }

    pub fn is_alive(&self) -> bool {
        self.client.is_alive()
    }

    /// Run `body` (which must define `main()`), with the shared helpers and
    /// the given constants in scope, and return what `main()` returned.
    pub fn run(&self, body: &str, constants: &[(&str, Value)], timeout: Duration) -> Result<Value, BridgeError> {
        let mut script = String::with_capacity(JS_COMMON.len() + body.len() + 512);
        script.push_str("(function(){\n");
        script.push_str(JS_COMMON);
        for (name, value) in constants {
            script.push_str(&format!("\nconst {name} = {value};"));
        }
        script.push('\n');
        script.push_str(body);
        script.push_str(&format!(
            "\nlet __out;\ntry {{ __out = JSON.stringify(main()); }} catch (e) {{ __out = JSON.stringify({{ ok: false, reason: 'exception', error: String(e), stack: String(e && e.stack) }}); }}\nconsole.log('{MARK_BEGIN}' + __out + '{MARK_END}');\nreturn __out;\n}})();\n"
        ));
        let out = self.client.call_tool(&self.script_tool, json!({ self.script_arg.clone(): script }), timeout)?;
        let text = out.text;
        let payload = match (text.find(MARK_BEGIN), text.rfind(MARK_END)) {
            (Some(a), Some(b)) if b > a => &text[a + MARK_BEGIN.len()..b],
            _ => text.trim(),
        };
        let value: Value = serde_json::from_str(payload)
            .or_else(|_| {
                // the reply may be a JSON string containing JSON
                serde_json::from_str::<String>(payload).and_then(|s| serde_json::from_str(&s))
            })
            .map_err(|_| {
                if out.is_error {
                    BridgeError::Script(text.chars().take(600).collect())
                } else {
                    BridgeError::BadReply(text.chars().take(600).collect())
                }
            })?;
        if value.get("ok").and_then(Value::as_bool) == Some(false) {
            return match value.get("reason").and_then(Value::as_str) {
                Some("no-document") => Err(BridgeError::NoDocument),
                Some("exception") => Err(BridgeError::Script(value.get("error").and_then(Value::as_str).unwrap_or("unknown").to_string())),
                Some(other) => Err(BridgeError::Script(other.to_string())),
                None => Err(BridgeError::Script("unknown".into())),
            };
        }
        Ok(value)
    }

    /// Run arbitrary JavaScript and return the raw tool output (diagnostics).
    pub fn run_raw(&self, script: &str, timeout: Duration) -> Result<(String, bool), BridgeError> {
        let out = self.client.call_tool(&self.script_tool, json!({ self.script_arg.clone(): script }), timeout)?;
        Ok((out.text, out.is_error))
    }

    pub fn list_tools(&self) -> Result<Vec<Value>, BridgeError> {
        Ok(self.client.list_tools()?)
    }

    pub fn call_tool(&self, name: &str, args: Value) -> Result<(String, bool), BridgeError> {
        let out = self.client.call_tool(name, args, Duration::from_secs(30))?;
        Ok((out.text, out.is_error))
    }

    pub fn poll(&self) -> Result<PollState, BridgeError> {
        let v = self.run(JS_POLL, &[("PARAM_KEYS", json!(param_keys()))], Duration::from_secs(15))?;
        serde_json::from_value(v).map_err(|e| BridgeError::BadReply(e.to_string()))
    }

    pub fn snapshot(&self) -> Result<Snapshot, BridgeError> {
        let v = self.run(JS_SNAPSHOT, &[("PARAM_KEYS", json!(param_keys()))], Duration::from_secs(60))?;
        let mut raw: RawSnapshot = serde_json::from_value(v).map_err(|e| BridgeError::BadReply(e.to_string()))?;
        let k = if raw.dpi > 0.0 { 96.0 / raw.dpi } else { 1.0 };
        let raw_images = std::mem::take(&mut raw.images);
        let mut snap = snapshot_from_raw(raw);
        // image layers, as guides; pixels only for images a fill asks for
        let mut images: Vec<inkstitch_core::design::RasterImage> = raw_images
            .iter()
            .map(|r| {
                let [a, b, tx, c, d, ty] = r.transform;
                inkstitch_core::design::RasterImage {
                    id: r.id.clone(),
                    name: r.name.clone(),
                    hidden: r.hidden,
                    width: r.width,
                    height: r.height,
                    rgb: Default::default(),
                    transform: inkstitch_core::geom::Affine::new(a * k, c * k, b * k, d * k, tx * k, ty * k),
                }
            })
            .collect();
        // per image: the area of the fills that use it
        let mut wanted: Vec<(String, [f64; 4])> = Vec::new();
        for o in snap.design.objects.iter().filter(|o| inkstitch_core::prepare::wants_image(o)) {
            let Some(id) = inkstitch_core::prepare::image_for(o, &images).map(|i| i.id.clone()) else { continue };
            let pts = o.path.iter().flat_map(|sp| sp.nodes.iter().flat_map(|n| n.iter().copied()));
            let b = pts.fold([f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY], |b, p| [b[0].min(p.x), b[1].min(p.y), b[2].max(p.x), b[3].max(p.y)]);
            match wanted.iter_mut().find(|(i, _)| *i == id) {
                Some((_, a)) => *a = [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])],
                None => wanted.push((id, b)),
            }
        }
        let wanted_ids: Vec<String> = wanted.iter().map(|(i, _)| i.clone()).collect();
        for img in images.iter_mut().filter(|i| wanted_ids.contains(&i.id)) {
            let area = wanted.iter().find(|(i, _)| *i == img.id).map(|(_, a)| *a);
            if let Err(e) = self.load_image_pixels(img, area) {
                snap.warnings.push(format!("could not read the pixels of image {}: {e}", img.name));
            }
        }
        images.retain(|i| !i.rgb.is_empty() || !wanted_ids.contains(&i.id));
        snap.design.images = images;
        Ok(snap)
    }

    /// Read an image layer's pixels into `img` (as listed by a snapshot):
    /// only those around `area` (document pixels: x0, y0, x1, y1; all when
    /// `None`), adjusting its size and placement to the pixels read.
    pub fn load_image_pixels(&self, img: &mut inkstitch_core::design::RasterImage, area: Option<[f64; 4]>) -> Result<(), BridgeError> {
        let (w, h) = (img.width as i64, img.height as i64);
        let region = match (area, img.transform.inverse()) {
            (Some([ax0, ay0, ax1, ay1]), Some(inv)) => {
                let m = 10.0 * inkstitch_core::PIXELS_PER_MM;
                let corners = [(ax0 - m, ay0 - m), (ax1 + m, ay0 - m), (ax0 - m, ay1 + m), (ax1 + m, ay1 + m)].map(|(x, y)| inv.apply(Point::new(x, y)));
                let lo = |f: fn(&Point) -> f64| corners.iter().map(f).fold(f64::INFINITY, f64::min).floor() as i64;
                let hi = |f: fn(&Point) -> f64| corners.iter().map(f).fold(f64::NEG_INFINITY, f64::max).ceil() as i64;
                // rounded out to a 64-pixel grid, so small edits to the shape still hit the cache
                let down = |v: i64| v.div_euclid(64) * 64;
                let up = |v: i64| (v + 63).div_euclid(64) * 64;
                [down(lo(|p| p.x)).clamp(0, w), down(lo(|p| p.y)).clamp(0, h), up(hi(|p| p.x)).clamp(0, w), up(hi(|p| p.y)).clamp(0, h)]
            }
            _ => [0, 0, w, h],
        };
        let px = self.image_pixels(&img.id, region)?;
        let t = img.transform;
        let s = px.stride as f64;
        // pixel (i, j) read is pixel (x0 + i·stride, y0 + j·stride) of the image
        let origin = t.apply(Point::new(px.x0 as f64, px.y0 as f64));
        img.transform = inkstitch_core::geom::Affine::new(t.a * s, t.b * s, t.c * s, t.d * s, origin.x, origin.y);
        img.width = px.width;
        img.height = px.height;
        img.rgb = px.rgb;
        Ok(())
    }

    /// Pixels of a region of an image layer (at most about 768 a side),
    /// cached per image and region.
    fn image_pixels(&self, id: &str, region: [i64; 4]) -> Result<CachedPixels, BridgeError> {
        let [x0, y0, x1, y1] = region;
        if x1 <= x0 || y1 <= y0 {
            return Err(BridgeError::BadReply("the image does not reach the shape".into()));
        }
        let stride = ((x1 - x0).max(y1 - y0) as usize).div_ceil(768).max(1);
        let key = region;
        if let Some((k, px)) = self.image_cache.lock().unwrap().get(id) {
            if *k == key {
                return Ok(px.clone());
            }
        }
        let v = self.run(JS_IMAGE_PIXELS, &[("ARGS", json!({ "id": id, "stride": stride, "x0": x0, "y0": y0, "x1": x1, "y1": y1 }))], Duration::from_secs(120))?;
        if v.get("ok").and_then(Value::as_bool) != Some(true) {
            return Err(BridgeError::BadReply(format!("image pixels: {v}")));
        }
        let raw: RawPixels = serde_json::from_value(v).map_err(|e| BridgeError::BadReply(e.to_string()))?;
        use base64::Engine;
        let rgb = base64::engine::general_purpose::STANDARD.decode(raw.data.as_bytes()).map_err(|e| BridgeError::BadReply(e.to_string()))?;
        if rgb.len() < raw.width * raw.height * 3 {
            return Err(BridgeError::BadReply("image pixels: short data".into()));
        }
        let px = CachedPixels { x0: raw.x0, y0: raw.y0, width: raw.width, height: raw.height, stride: raw.stride, rgb: std::sync::Arc::new(rgb) };
        self.image_cache.lock().unwrap().insert(id.to_string(), (key, px.clone()));
        Ok(px)
    }

    /// Set (`Some`) or clear (`None`) parameters on the given objects.
    pub fn set_params(&self, ids: &[String], params: &[(String, Option<String>)]) -> Result<(), BridgeError> {
        let tags: serde_json::Map<String, Value> =
            params.iter().map(|(k, v)| (k.clone(), v.clone().map(Value::String).unwrap_or(Value::Null))).collect();
        self.run(JS_SET_TAGS, &[("ARGS", json!({ "ids": ids, "tags": tags }))], Duration::from_secs(15))?;
        Ok(())
    }

    pub fn select(&self, ids: &[String]) -> Result<(), BridgeError> {
        self.run(JS_SELECT, &[("ARGS", json!({ "ids": ids }))], Duration::from_secs(15))?;
        Ok(())
    }
}

/// `k` scales document units to engine pixels.
fn paint(raw: &RawPaint, k: f64) -> Option<Paint> {
    let b = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    match raw.kind.as_str() {
        "solid" => {
            let c = raw.rgba.as_ref()?;
            if c.len() < 3 || c.get(3).copied().unwrap_or(1.0) <= 0.0 {
                return None;
            }
            Some(Paint::Solid(Color::new(b(c[0]), b(c[1]), b(c[2]))))
        }
        "linear" => {
            let (s, e) = (raw.start?, raw.end?);
            let stops: Vec<GradientStop> = raw
                .stops
                .as_ref()?
                .iter()
                .filter(|v| v.len() >= 4)
                .map(|v| GradientStop { offset: v[0], color: Color::new(b(v[1]), b(v[2]), b(v[3])), opacity: v.get(4).copied().unwrap_or(1.0) })
                .collect();
            if stops.is_empty() {
                return None;
            }
            // Affinity exports gradients as the unit line (0,0)-(1,0) placed by a gradientTransform, so
            // Ink/Stitch's default underlay angle follows the object's own x axis (see `angle_line`)
            let angle_line = match (raw.axis_start, raw.axis_end) {
                (Some(a), Some(b)) => Some([Point::new(a[0] * k, a[1] * k), Point::new(b[0] * k, b[1] * k)]),
                _ => None,
            };
            Some(Paint::LinearGradient { start: Point::new(s[0] * k, s[1] * k), end: Point::new(e[0] * k, e[1] * k), stops, angle_line })
        }
        // radial and other gradients: their first colour (Ink/Stitch's gradient fill is linear only)
        "other" => Some(match raw.rgba.as_ref().filter(|c| c.len() >= 3) {
            Some(c) => Paint::Solid(Color::new(b(c[0]), b(c[1]), b(c[2]))),
            None => Paint::Solid(Color::BLACK),
        }),
        _ => None,
    }
}

fn snapshot_from_raw(raw: RawSnapshot) -> Snapshot {
    // Affinity document units are pixels at the document's DPI; the engine
    // works in 96-dpi pixels.
    let k = if raw.dpi > 0.0 { 96.0 / raw.dpi } else { 1.0 };
    let p = |x: f64, y: f64| Point::new(x * k, y * k);
    let mut objects = Vec::with_capacity(raw.objects.len());
    let mut hidden = Vec::new();
    for o in raw.objects {
        if o.hidden {
            hidden.push(o.id);
            continue;
        }
        let mut path = Vec::with_capacity(o.curves.len());
        for c in &o.curves {
            let start = p(c.start[0], c.start[1]);
            let mut nodes = vec![[start, start, start]];
            for s in &c.segs {
                let end = p(s[4], s[5]);
                if let Some(last) = nodes.last_mut() {
                    last[2] = p(s[0], s[1]);
                }
                nodes.push([p(s[2], s[3]), end, end]);
            }
            // Affinity's closed curves already end with a segment back to
            // the start. inkex represents `Z` with one more (zero-length)
            // node at the start point; mirror that so both routes into the
            // engine flatten to identical point lists. (Checked against
            // Affinity's own SVG export of the same document.)
            if c.closed {
                if let Some(last) = nodes.last_mut() {
                    last[2] = last[1];
                }
                nodes.push([start, start, start]);
            }
            // Affinity's SVG export closes paths with an absolute `Z`, which Ink/Stitch treats as closed;
            // rectangles become <rect>, whose inkex path ends in a relative `z`.
            path.push(SubPath { nodes, closed: c.closed, closed_absolute: c.closed && !c.relative_close });
        }
        let mut params = o.tags;
        if let Some(group) = o.warped_by.filter(|g| !g.is_empty()) {
            params.insert(inkstitch_core::prepare::WARPED_BY.to_string(), group);
        }
        // As SVG style values, where the satin code reads them (and Affinity's own SVG export writes them).
        if let Some(ls) = &o.line_style {
            for (key, value) in [("svg:stroke-linecap", &ls.cap), ("svg:stroke-linejoin", &ls.join)] {
                if let Some(v) = value.as_deref().filter(|v| matches!(*v, "butt" | "round" | "square" | "miter" | "bevel")) {
                    params.insert(key.to_string(), v.to_string());
                }
            }
            if let Some(m) = ls.miter_limit.filter(|m| *m > 0.0) {
                params.insert("svg:stroke-miterlimit".to_string(), m.to_string());
            }
        }
        let bbox = inkstitch_core::geom::bounding_box(path.iter().flat_map(|sp| sp.nodes.iter().map(|n| n[1])));
        let mut commands = Vec::new();
        for name in POSITION_COMMANDS {
            if let (Some(value), Some((lo, hi))) = (params.remove(&format!("at_{name}")), bbox) {
                let mut it = value.split_whitespace().filter_map(|v| v.parse::<f64>().ok());
                if let (Some(u), Some(v)) = (it.next(), it.next()) {
                    commands.push(Command {
                        name: name.to_string(),
                        target_point: Point::new(lo.x + u * (hi.x - lo.x), lo.y + v * (hi.y - lo.y)),
                    });
                }
            }
        }
        // a varying width: the profile is relative to the widest point, which becomes the width
        let (pressure, peak) = match o.stroke_pressure.as_deref().and_then(inkstitch_core::design::PressureProfile::from_bezier) {
            Some((profile, peak)) => (Some(profile), peak),
            None => (None, 1.0),
        };
        objects.push(SourceObject {
            id: o.id,
            label: (!o.label.is_empty()).then_some(o.label),
            path,
            fill: paint(&o.fill, k),
            stroke: paint(&o.stroke, k),
            stroke_width: o.stroke_width * k * peak,
            stroke_pressure: pressure,
            stroke_dashed: false,
            stroke_alignment: match o.stroke_alignment.as_str() {
                "Inside" => inkstitch_core::design::StrokeAlignment::Inside,
                "Outside" => inkstitch_core::design::StrokeAlignment::Outside,
                _ => inkstitch_core::design::StrokeAlignment::Center,
            },
            params,
            commands,
            markers: Vec::new(),
            clip: None,
            transform: Affine::IDENTITY,
            knockout_original: None,
            density_image: None,
            density_mask: None,
            lettering: None,
            two_tone: None,
        });
    }
    // Apply stitch-order overrides (stable, so ties keep layer order). The
    // layer index is recorded so the app can compute keys for later moves.
    for (i, o) in objects.iter_mut().enumerate() {
        o.params.insert("_layer_index".to_string(), i.to_string());
    }
    let keys = stitch_order_keys(&objects, |o| o.params.get("_layer_index").and_then(|v| v.parse().ok()).unwrap_or(0.0));
    let mut order: Vec<usize> = (0..objects.len()).collect();
    order.sort_by(|a, b| keys[*a].partial_cmp(&keys[*b]).unwrap_or(std::cmp::Ordering::Equal));
    let mut slots: Vec<Option<SourceObject>> = objects.into_iter().map(Some).collect();
    let objects: Vec<SourceObject> = order.into_iter().filter_map(|i| slots[i].take()).collect();

    let name = raw.title.rsplit('/').next().unwrap_or("").trim_end_matches(".af").to_string();
    Snapshot {
        design: Design { name, objects, ..Default::default() },
        selection: raw.selection,
        hidden,
        document_path: raw.path,
        warnings: raw.errors.iter().map(|e| e.to_string()).collect(),
    }
}

/// Encode a document-space point as the `at_<command>` tag value for an
/// object with the given bounding box.
pub fn encode_position(point: Point, bbox: (Point, Point)) -> String {
    let (lo, hi) = bbox;
    let u = if hi.x > lo.x { (point.x - lo.x) / (hi.x - lo.x) } else { 0.5 };
    let v = if hi.y > lo.y { (point.y - lo.y) / (hi.y - lo.y) } else { 0.5 };
    format!("{u:.5} {v:.5}")
}
