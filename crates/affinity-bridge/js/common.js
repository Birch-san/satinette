// Shared helpers, prepended to every script the bridge sends to Affinity.
// Runs inside Affinity's scripting engine (see sdk.affinity.studio).
'use strict';
const { Document } = require('/document.js');
const { DocumentCommand } = require('/commands.js');
const { Selection } = require('/selections.js');

const TAG_PREFIX = 'inkstitch:';

function num(v) { return (typeof v === 'number' && isFinite(v)) ? v : 0; }
function pt(p) { return [num(p.x), num(p.y)]; }

function rgbOf(colour) {
    // -> [r, g, b, a] as 0..1 floats, or null
    if (!colour) return null;
    try {
        const c = colour.getRGBAuf(true);
        if (Array.isArray(c)) return [c[0], c[1], c[2], c.length > 3 ? c[3] : 1];
        if (c && typeof c === 'object') {
            const r = c.r ?? c.red ?? c.x, g = c.g ?? c.green ?? c.y, b = c.b ?? c.blue ?? c.z, a = c.a ?? c.alpha ?? c.w ?? 1;
            return [num(r), num(g), num(b), num(a)];
        }
    } catch (e) { /* fall through */ }
    return null;
}

function applyTransform(t, x, y) {
    // Affinity transforms: data = [a, b, tx, c, d, ty]; x' = a x + b y + tx, y' = c x + d y + ty
    const m = t && t.data;
    if (!m) return [x, y];
    return [m[0] * x + m[1] * y + m[2], m[3] * x + m[4] * y + m[5]];
}

function paintOf(descriptor, node) {
    // -> {type:'none'} | {type:'solid', rgba:[..]} | {type:'linear', start, end, stops:[[pos,r,g,b,a],..]}
    //    | {type:'other', kind:string, rgba?:[..]}
    try {
        if (!descriptor) return { type: 'none' };
        const fill = descriptor.fill;
        if (!fill) return { type: 'none' };
        if (fill.isVisible === false) return { type: 'none' };
        if (fill.colour !== undefined) {
            const rgba = rgbOf(fill.colour);
            if (rgba) return { type: 'solid', rgba: rgba, alpha: num(fill.alpha ?? 1) };
        }
        if (fill.gradient) {
            const stops = [];
            for (const s of fill.gradient.stops) {
                const c = rgbOf(s.colour);
                if (c) stops.push([num(s.position), c[0], c[1], c[2], c[3]]);
            }
            const kind = String(fill.gradientFillType);
            if (kind === 'Linear' && stops.length > 0) {
                // the fill's transform maps the unit gradient line (0,0)-(1,0) into the object's
                // base space (checked against Affinity's own SVG export); then to the spread
                const t = descriptor.transform;
                const toSpread = node ? node.baseToSpreadTransform : null;
                const a = applyTransform(t, 0, 0), b = applyTransform(t, 1, 0);
                const start = descriptor.isAnchoredToSpread ? a : applyTransform(toSpread, a[0], a[1]);
                const end = descriptor.isAnchoredToSpread ? b : applyTransform(toSpread, b[0], b[1]);
                const axisStart = applyTransform(toSpread, 0, 0), axisEnd = applyTransform(toSpread, 1, 0);
                return { type: 'linear', start: start, end: end, stops: stops, axisStart: axisStart, axisEnd: axisEnd };
            }
            if (stops.length > 0) return { type: 'other', kind: kind, rgba: stops[0].slice(1) };
        }
        return { type: 'other', kind: String(descriptor.fillType) };
    } catch (e) {
        return { type: 'none', error: String(e) };
    }
}

function plainRectangleOf(node) {
    // Affinity exports a plain rectangle shape as <rect>, which inkex (and so Ink/Stitch) turns into
    // "M left,top h w v h h -w z": starting top-left, clockwise, closed with a relative `z`. Affinity's
    // own outline starts elsewhere, which changes where fills start and travel, so mirror the export.
    try {
        if (!node.isShapeNode || String(node.shapeType) !== 'Rectangle' || !node.shape || !node.shape.isPlainRectangle) return null;
        const base = node.polyCurve;
        if (!base) return null;
        let minX = Infinity, minY = Infinity, maxX = -Infinity, maxY = -Infinity;
        const n = base.curveCount;
        for (let i = 0; i < n; i++) {
            const curve = base.at ? base.at(i) : base.curves.at(i);
            for (const b of curve.beziers.toArray()) {
                for (const q of [b.start, b.end]) {
                    minX = Math.min(minX, q.x); minY = Math.min(minY, q.y);
                    maxX = Math.max(maxX, q.x); maxY = Math.max(maxY, q.y);
                }
            }
        }
        if (!(maxX > minX && maxY > minY)) return null;
        const t = node.baseToSpreadTransform;
        const c = [[minX, minY], [maxX, minY], [maxX, maxY], [minX, maxY]].map(([x, y]) => applyTransform(t, x, y).map(num));
        const segs = [];
        for (let i = 1; i < 4; i++) segs.push([c[i - 1][0], c[i - 1][1], c[i][0], c[i][1], c[i][0], c[i][1]]);
        return [{ closed: true, relativeClose: true, start: c[0], segs: segs }];
    } catch (e) {
        return null;
    }
}

function curvesOf(node) {
    // Outline in spread coordinates as cubic segments.
    // -> [{closed:bool, start:[x,y], segs:[[c1x,c1y,c2x,c2y,x,y],...], relativeClose?:bool}]
    const rect = plainRectangleOf(node);
    if (rect) return rect;
    const out = [];
    let poly = node.polyCurve;
    if (!poly) return out;
    poly = poly.clone();
    poly.transform(node.baseToSpreadTransform);
    const curves = poly.curves;
    const n = poly.curveCount;
    for (let i = 0; i < n; i++) {
        const curve = poly.at ? poly.at(i) : curves.at(i);
        if (!curve || curve.isEmpty) continue;
        const bez = curve.beziers.toArray();
        if (bez.length === 0) continue;
        const segs = [];
        for (const b of bez) segs.push([num(b.c1.x), num(b.c1.y), num(b.c2.x), num(b.c2.y), num(b.end.x), num(b.end.y)]);
        out.push({ closed: !!curve.isClosed, start: pt(bez[0].start), segs: segs });
    }
    return out;
}

// A stroke only counts when it has both a paint and a non-zero weight
// (Affinity keeps a pen fill on objects whose stroke weight is 0).
function strokeOf(node) {
    const weight = num(node.lineWeight);
    if (!(weight > 0)) return { paint: { type: 'none' }, weight: 0, alignment: 'Center' };
    let alignment = 'Center';
    try { alignment = String(node.strokeAlignment || 'Center'); } catch (e) { /* older Affinity: centred */ }
    return { paint: paintOf(node.penFillDescriptor, node), weight: weight, alignment: alignment };
}

// The stroke's pressure profile: the control points of a cubic Bézier curve
// (start, then c1, c2, end per segment) whose x runs 0..1 along the stroke and
// whose y is the share of the weight drawn there. null when there is none.
function pressureOf(node) {
    try {
        const p = node.lineStyleDescriptor.pressure;
        if (!p || p.isEmpty) return null;
        const n = p.pointCount;
        if (!(n >= 4)) return null;
        const pts = [];
        let flat = true;
        for (let i = 0; i < n; i++) {
            const q = p.path[i];
            pts.push([num(q.x), num(q.y)]);
            if (num(q.y) < 0.999) flat = false;
        }
        return flat ? null : pts;
    } catch (e) { return null; }
}

// How the stroke ends and turns corners, as SVG names them: cap "butt",
// "round" or "square"; join "miter", "round" or "bevel"; and the mitre limit.
// null when unreadable.
function lineStyleOf(node) {
    try {
        const ls = node.lineStyleDescriptor.lineStyle;
        const lower = (v) => (v === undefined || v === null) ? null : String(v).toLowerCase();
        let join = lower(ls.join);
        if (join === 'mitre') join = 'miter';
        return { cap: lower(ls.cap), join: join, miterLimit: num(ls.miterLimit) };
    } catch (e) { return null; }
}

function tagsOf(node, keys) {
    const tags = {};
    for (const key of keys) {
        const full = TAG_PREFIX + key;
        try {
            if (node.hasKey ? node.hasKey(full) : node.tagInterface.hasKey(full)) {
                const v = node.getValueForKey ? node.getValueForKey(full) : node.tagInterface.getValueForKey(full);
                if (v !== undefined && v !== null && v !== '') tags[key] = String(v);
            }
        } catch (e) { /* no tag */ }
    }
    return tags;
}

function isHidden(node) {
    try { return node.isVisible === false; } catch (e) { return false; }
}

// A compound (Layer ▸ Geometry ▸ Add/Subtract/… kept non-destructive) is the one vector node
// that is none of the specific kinds: its children are only operands, and its own `polyCurve`
// is the combined outline (checked live: a union of six shapes reads as one 19-segment curve).
// A shape with objects clipped inside it is a ShapeNode or PolyCurveNode, so it is not caught here.
function isCompound(node) {
    try {
        return !!node.isVectorNode && !node.isShapeNode && !node.isPolyCurveNode && !node.isImageNode
            && !node.isTextNode && !!node.firstChild;
    } catch (e) {
        return false;
    }
}

// Depth-first over direct children (note `children.all` is *all descendants*,
// so siblings are followed explicitly). Bottom-most first: stitching order is
// stacking order. `visit(node, depth, hiddenAncestor)`. A compound is visited
// but not entered: it is sewn as the one shape it draws.
function walk(node, visit, depth, hidden) {
    for (let child = node.firstChild; child; child = child.nextSibling) {
        const h = hidden || isHidden(child);
        visit(child, depth, h);
        if (!child.isTextNode && !isCompound(child)) walk(child, visit, depth + 1, h);
    }
}

// The object a selected node belongs to: the outermost compound around it, or itself.
function objectOf(node) {
    let found = node;
    try {
        for (let p = node.parent; p; p = p.parent) if (isCompound(p)) found = p;
    } catch (e) { /* keep what we have */ }
    return found;
}

// The group around a node that draws it differently from its own outline (a warp group, which the
// scripting API cannot read): its name, or null. Affinity's exact visible box only changes when parents' effects
// are counted for such a node (checked live: a perspective-warped ellipse, and nothing else, differs).
function warpedBy(node) {
    try {
        const a = node.getExactSpreadVisibleBox(false, false), b = node.getExactSpreadVisibleBox(true, false);
        const d = Math.max(Math.abs(a.x - b.x), Math.abs(a.y - b.y), Math.abs(a.width - b.width), Math.abs(a.height - b.height));
        if (!(d > 1e-3 * Math.max(1, a.width, a.height))) return null;
        // a layer effect (a shadow, a glow) on a parent changes the box too, but not the shape sewn
        const hasEffects = (n) => { try { return !!n.layerEffectsInterface.hasAnyVisibleEffects; } catch (e) { return false; } };
        for (let p = node.parent; p; p = p.parent) {
            if (p.isGroupNode && !hasEffects(p)) return String(p.userDescription || p.description || 'a group');
        }
        return null;
    } catch (e) {
        return null;
    }
}

function vectorNodes(doc) {
    const found = [];
    walk(doc.rootNode, (node, depth, hidden) => {
        if (node.isVectorNode && !node.isImageNode && !node.isTextNode) found.push({ node: node, hidden: hidden });
    }, 0, false);
    return found;
}

function nodeKey(node) { return String(node.nodeId); }

function selectedKeys(doc) {
    try { return [...new Set(doc.selection.nodes.toArray().map(n => nodeKey(objectOf(n))))]; } catch (e) { return []; }
}

// Raster image layers (guides, not stitched; hidden ones too): where their
// pixels lie in the spread. -> [{id, name, hidden, width, height, transform}]
// with transform = [a, b, tx, c, d, ty] from pixel to spread coordinates.
function imagesOf(doc) {
    const out = [];
    walk(doc.rootNode, (node, depth, hidden) => {
        if (!node.isImageNode) return;
        try {
            const ri = node.rasterInterface;
            const w = num(ri.width), h = num(ri.height);
            const r = ri.rasterBoundingBox;
            const t = node.baseToSpreadTransform.data;
            // pixel -> base: scale to the raster's bounding box in base units
            const sx = num(r.width) / Math.max(w, 1), sy = num(r.height) / Math.max(h, 1);
            const ox = num(r.x), oy = num(r.y);
            out.push({
                id: nodeKey(node),
                name: String(node.description || ''),
                hidden: hidden,
                width: w,
                height: h,
                transform: [t[0] * sx, t[1] * sy, t[0] * ox + t[1] * oy + t[2], t[3] * sx, t[4] * sy, t[3] * ox + t[4] * oy + t[5]],
            });
        } catch (e) { /* not readable */ }
    }, 0, false);
    return out;
}
