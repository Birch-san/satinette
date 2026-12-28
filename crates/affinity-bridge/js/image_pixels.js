// The pixels of one image layer, every `stride`-th in each direction from
// (x0, y0) up to (x1, y1), as base64 RGB. `ARGS = { id, stride, x0, y0, x1, y1 }`.
const { PixelReaderRGBA8 } = require('/pixelaccessor.js');

const B64 = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/';
function base64(bytes) {
    // in chunks joined once: growing one string is slow here
    const chunks = [];
    for (let start = 0; start < bytes.length; start += 3 * 4096) {
        const end = Math.min(bytes.length, start + 3 * 4096);
        const part = new Array(Math.ceil((end - start) / 3));
        let j = 0;
        for (let i = start; i < end; i += 3) {
            const a = bytes[i], b = i + 1 < end ? bytes[i + 1] : 0, c = i + 2 < end ? bytes[i + 2] : 0;
            const n = (a << 16) | (b << 8) | c;
            part[j++] = B64[(n >> 18) & 63] + B64[(n >> 12) & 63] + (i + 1 < end ? B64[(n >> 6) & 63] : '=') + (i + 2 < end ? B64[n & 63] : '=');
        }
        chunks.push(part.join(''));
    }
    return chunks.join('');
}

function main() {
    const doc = Document.current;
    if (!doc) return { ok: false, reason: 'no-document' };
    let found = null;
    walk(doc.rootNode, (node) => { if (!found && node.isImageNode && nodeKey(node) === ARGS.id) found = node; }, 0, false);
    if (!found) return { ok: false, reason: 'not-found' };
    const stride = Math.max(1, ARGS.stride | 0);
    const bitmap = found.rasterInterface.createCompatibleBitmap(true);
    const reader = PixelReaderRGBA8.create(bitmap);
    const x0 = Math.max(0, ARGS.x0 | 0), y0 = Math.max(0, ARGS.y0 | 0);
    const x1 = Math.min(bitmap.width, ARGS.x1 | 0), y1 = Math.min(bitmap.height, ARGS.y1 | 0);
    if (x1 <= x0 || y1 <= y0) return { ok: false, reason: 'empty-region' };
    const w = Math.floor((x1 - x0 + stride - 1) / stride), h = Math.floor((y1 - y0 + stride - 1) / stride);
    const bytes = new Uint8Array(w * h * 3);
    let k = 0;
    for (let y = 0; y < h; y++) {
        for (let x = 0; x < w; x++) {
            const p = reader.readPixel(x0 + x * stride, y0 + y * stride);
            // composite over white where transparent
            const a = (p.alpha === undefined ? 255 : p.alpha) / 255;
            bytes[k++] = Math.round(p.r * a + 255 * (1 - a));
            bytes[k++] = Math.round(p.g * a + 255 * (1 - a));
            bytes[k++] = Math.round(p.b * a + 255 * (1 - a));
        }
    }
    reader.dispose();
    return { ok: true, x0: x0, y0: y0, width: w, height: h, stride: stride, data: base64(bytes) };
}
