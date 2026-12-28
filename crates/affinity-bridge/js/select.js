// Select objects in Affinity. `ARGS = { ids: [nodeKey...] }`.
function main() {
    const doc = Document.current;
    if (!doc) return { ok: false, reason: 'no-document' };
    const wanted = new Set(ARGS.ids);
    const nodes = vectorNodes(doc).map(e => e.node).filter(n => wanted.has(nodeKey(n)));
    doc.selection = nodes;
    return { ok: true, selected: nodes.length };
}
