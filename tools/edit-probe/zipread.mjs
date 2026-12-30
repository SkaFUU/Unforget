// Prüfstand: ZIP lesen (docx, xlsx, odt … sind ZIP-Dateien) -> [[Name, Buffer], …]
import zlib from 'node:zlib';

export function unzip(b) {
  b = Buffer.from(b);
  const e = b.lastIndexOf(Buffer.from([0x50, 0x4b, 5, 6])), n = b.readUInt16LE(e + 10), out = [];
  let p = b.readUInt32LE(e + 16);
  for (let i = 0; i < n; i++) {
    const m = b.readUInt16LE(p + 10), cs = b.readUInt32LE(p + 20), nl = b.readUInt16LE(p + 28), loc = b.readUInt32LE(p + 42);
    const name = b.toString('utf8', p + 46, p + 46 + nl), at = loc + 30 + b.readUInt16LE(loc + 26) + b.readUInt16LE(loc + 28), raw = b.subarray(at, at + cs);
    out.push([name, m === 8 ? zlib.inflateRawSync(raw) : Buffer.from(raw)]);
    p += 46 + nl + b.readUInt16LE(p + 30) + b.readUInt16LE(p + 32);
  }
  return out;
}
