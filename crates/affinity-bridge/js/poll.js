// Cheap change detection: which document is current, what is selected, and
// a digest that changes when any vector object's geometry, paint or
// embroidery tags change.
function main() {
    const doc = Document.current;
    if (!doc) return { ok: false, reason: 'no-document' };
    let h1 = 0x811c9dc5 | 0, count = 0;
    const mix = (v) => { h1 = Math.imul(h1 ^ (v | 0), 0x01000193); };
    const mixNum = (x) => { mix(Math.round(num(x) * 1000)); };
    const mixStr = (s) => { for (let i = 0; i < s.length; i++) mix(s.charCodeAt(i)); };
    for (const entry of vectorNodes(doc)) {
        const node = entry.node;
        count++;
        try {
            mixStr(nodeKey(node));
            mix(entry.hidden ? 1 : 0);
            const box = node.getSpreadBaseBox(false);
            if (box) { mixNum(box.x); mixNum(box.y); mixNum(box.width); mixNum(box.height); }
            mixNum(node.lineWeight);
            mixStr(strokeOf(node).alignment);
            const pressure = pressureOf(node);
            if (pressure) for (const q of pressure) { mixNum(q[0]); mixNum(q[1]); }
            const ls = lineStyleOf(node);
            if (ls) { mixStr(String(ls.cap)); mixStr(String(ls.join)); mixNum(ls.miterLimit); }
            const poly = node.polyCurve;
            if (poly) {
                const n = poly.curveCount;
                mix(n);
                for (let i = 0; i < n; i++) { const c = poly.at(i); mix(c.pointCount); mixNum(c.length); }
            }
            for (const p of [paintOf(node.brushFillDescriptor), strokeOf(node).paint]) {
                mixStr(p.type);
                if (p.rgba) for (const v of p.rgba) mixNum(v);
            }
            const tags = tagsOf(node, PARAM_KEYS);
            for (const k in tags) { mixStr(k); mixStr(tags[k]); }
        } catch (e) { mix(7); }
    }
    return { ok: true, title: String(doc.title || ''), path: String(doc.path || ''), digest: (h1 >>> 0), count: count, selection: selectedKeys(doc) };
}
