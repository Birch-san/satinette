// Full read of the current document: every vector object with its outline,
// paint, stroke weight and embroidery tags, plus the selection.
// `PARAM_KEYS` is injected by the bridge (the list of tag names to read).
function main() {
    const doc = Document.current;
    if (!doc) return { ok: false, reason: 'no-document' };
    const objects = [];
    const errors = [];
    // Affinity lists children top-most first in some collections; `zOrder`
    // lets the host verify and, if needed, reverse.
    for (const entry of vectorNodes(doc)) {
        const node = entry.node;
        try {
            objects.push({
                id: nodeKey(node),
                label: String(node.userDescription || ''),
                type: String(node.description || ''),
                hidden: entry.hidden,
                curves: curvesOf(node),
                fill: paintOf(node.brushFillDescriptor, node),
                stroke: strokeOf(node).paint,
                strokeWidth: strokeOf(node).weight,
                strokeAlignment: strokeOf(node).alignment,
                strokePressure: pressureOf(node),
                lineStyle: lineStyleOf(node),
                tags: tagsOf(node, PARAM_KEYS),
                warpedBy: warpedBy(node),
            });
        } catch (e) {
            errors.push({ id: nodeKey(node), error: String(e) });
        }
    }
    return {
        ok: true,
        title: String(doc.title || ''),
        path: String(doc.path || ''),
        dpi: num(doc.dpi),
        objects: objects,
        selection: selectedKeys(doc),
        images: imagesOf(doc),
        errors: errors,
    };
}
