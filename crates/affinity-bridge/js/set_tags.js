// Write (or clear, when the value is null) embroidery tags on objects.
// `ARGS = { ids: [nodeKey...], tags: { key: value|null } }` injected by the bridge.
// All edits are grouped so one Undo in Affinity reverts them together.
function main() {
    const doc = Document.current;
    if (!doc) return { ok: false, reason: 'no-document' };
    const wanted = new Set(ARGS.ids);
    const nodes = vectorNodes(doc).map(e => e.node).filter(n => wanted.has(nodeKey(n)));
    if (nodes.length === 0) return { ok: false, reason: 'objects-not-found' };
    const selection = Selection.create(doc, nodes);
    let applied = 0;
    for (const key in ARGS.tags) {
        const value = ARGS.tags[key];
        const cmd = DocumentCommand.createSetTagValueForKey(selection, TAG_PREFIX + key, value === null ? '' : String(value));
        doc.executeCommand(cmd);
        applied++;
    }
    return { ok: true, objects: nodes.length, applied: applied };
}
