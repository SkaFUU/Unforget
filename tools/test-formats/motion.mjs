// Synthetische bewegte Fotos fuer den Formattest (tests/fixtures/gen), aus den vorhandenen Testdateien – keine echten
// Fotos. Aufbau wie bei den Herstellern (siehe uf-core/src/motion.rs):
//   motion-pixel.jpg      Pixel „Motion Photo“: XMP GCamera:MotionPhoto + Container:Directory, MP4 am Ende
//   motion-pixel-hdr.jpg  dasselbe mit Ultra HDR (Gain-Map) davor – wie aktuelle Pixel (PXL_….MP.jpg)
//   motion-mvimg.jpg      altes Pixel-Format (MVIMG): XMP GCamera:MicroVideoOffset
//   motion-samsung.jpg    Samsung: SEF-Anhang mit „MotionPhoto_Data“
//   live-photo.heic/.mov  iPhone Live Photo: Foto und kurzes MOV mit gleichem Namen
// Video: tools/test-formats/motion-clip.mp4 bzw. .mov (bewegtes ffmpeg-Testbild mit Ton, motion-clip.sh) – sieht
// anders aus als das Standbild, damit man das Abspielen auf Bildschirmfotos erkennt.
//   node tools/test-formats/motion.mjs
import fs from 'node:fs';
import path from 'node:path';

const root = path.resolve(path.dirname(new URL(import.meta.url).pathname.replace(/^\/(\w:)/, '$1')), '..', '..');
const gen = path.join(root, 'src-tauri', 'crates', 'uf-core', 'tests', 'fixtures', 'gen');
const read = n => fs.readFileSync(path.join(gen, n));
const write = (n, b) => { fs.writeFileSync(path.join(gen, n), b); console.log(`${n}  ${b.length} Bytes`); };
const XMP_NS = Buffer.from('http://ns.adobe.com/xap/1.0/\0', 'latin1');
const u16be = v => { const b = Buffer.alloc(2); b.writeUInt16BE(v); return b; };
const u32be = v => { const b = Buffer.alloc(4); b.writeUInt32BE(v); return b; };
const u32le = v => { const b = Buffer.alloc(4); b.writeUInt32LE(v); return b; };

// XMP-Block (APP1) hinter den vorhandenen APP-Segmenten einfuegen (vor DQT/SOF …)
function withXmp(jpg, xmp) {
  const seg = Buffer.concat([Buffer.from([0xFF, 0xE1]), u16be(XMP_NS.length + Buffer.byteLength(xmp) + 2), XMP_NS, Buffer.from(xmp, 'utf8')]);
  let p = 2;
  while (p + 4 <= jpg.length && jpg[p] === 0xFF && jpg[p + 1] >= 0xE0 && jpg[p + 1] <= 0xEF) p += 2 + jpg.readUInt16BE(p + 2);
  return Buffer.concat([jpg.subarray(0, p), seg, jpg.subarray(p)]);
}
const desc = attrs => `<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">` +
  `<rdf:Description rdf:about="" xmlns:GCamera="http://ns.google.com/photos/1.0/camera/" xmlns:Container="http://ns.google.com/photos/1.0/container/" ` +
  `xmlns:Item="http://ns.google.com/photos/1.0/container/item/" ${attrs}</rdf:Description></rdf:RDF></x:xmpmeta>`;
const google = n => desc(`GCamera:MotionPhoto="1" GCamera:MotionPhotoVersion="1" GCamera:MotionPhotoPresentationTimestampUs="0">` +
  `<Container:Directory><rdf:Seq><rdf:li rdf:parseType="Resource"><Container:Item Item:Mime="image/jpeg" Item:Semantic="Primary" Item:Length="0" Item:Padding="0"/></rdf:li>` +
  `<rdf:li rdf:parseType="Resource"><Container:Item Item:Mime="video/mp4" Item:Semantic="MotionPhoto" Item:Length="${n}" Item:Padding="0"/></rdf:li></rdf:Seq></Container:Directory>`);
const mvimg = n => desc(`GCamera:MicroVideo="1" GCamera:MicroVideoVersion="1" GCamera:MicroVideoOffset="${n}" GCamera:MicroVideoPresentationTimestampUs="0">`);
// Kasten „free“ am Ende: anderer Inhalt (eigene Pruefsumme), Datei bleibt gueltig
const free = (b, tag) => Buffer.concat([b, u32be(8 + tag.length), Buffer.from('free'), Buffer.from(tag)]);

const here = path.join(root, 'tools', 'test-formats');
const vid = fs.readFileSync(path.join(here, 'motion-clip.mp4'));
const base = read('jpeg-exif.jpg');
write('motion-pixel.jpg', Buffer.concat([withXmp(base, google(vid.length)), vid]));
write('motion-pixel-hdr.jpg', Buffer.concat([withXmp(read('jpeg-ultrahdr.jpg'), google(vid.length)), vid]));
write('motion-mvimg.jpg', Buffer.concat([withXmp(base, mvimg(vid.length)), vid]));

// Samsung: Block (0000, Typ 0x0A30, Namenslaenge, Name, Video), dann SEFH-Verzeichnis, Groesse, „SEFT“ (little endian)
{
  const name = Buffer.from('MotionPhoto_Data');
  const block = Buffer.concat([Buffer.from([0, 0, 0x30, 0x0A]), u32le(name.length), name, vid]);
  const pre = base.length;
  const sefh = Buffer.concat([Buffer.from('SEFH'), u32le(106), u32le(1), Buffer.from([0, 0, 0x30, 0x0A]), u32le(block.length), u32le(block.length)]);
  write('motion-samsung.jpg', Buffer.concat([base, block, sefh, u32le(sefh.length), Buffer.from('SEFT')]));
  void pre;
}

// Live Photo: gleiche Namen, eigener Inhalt
write('live-photo.heic', free(read('heic-exif.heic'), 'unforget-live'));
write('live-photo.mov', fs.readFileSync(path.join(here, 'motion-clip.mov')));
