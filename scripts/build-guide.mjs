// Builds the built-in user guide EPUB from docs/guide.md.
//   node scripts/build-guide.mjs
// Each "# " heading starts a chapter; other non-empty lines are paragraphs.
// Output is byte-for-byte reproducible, so the book keeps the same id
// (its sha256) until the text changes.
import fs from "node:fs";
import path from "node:path";

const root = path.resolve(import.meta.dirname, "..");
const src = path.join(root, "docs/guide.md");
const out = path.join(root, "src-tauri/demo/guide.epub");

const TITLE = "book-sharing 使用说明";
const AUTHOR = "book-sharing";
const ID = "urn:uuid:7b0c6a52-3f4e-4d8a-9a51-6b2f1f6e0b11";
const MODIFIED = "2026-01-01T00:00:00Z";

function parseGuide(md) {
  const chapters = [];
  for (const line of md.split(/\r?\n/)) {
    const t = line.trim();
    if (!t) continue;
    if (t.startsWith("# ")) chapters.push({ title: t.slice(2).trim(), paragraphs: [] });
    else if (chapters.length) chapters.at(-1).paragraphs.push(t);
  }
  return chapters;
}

const esc = (s) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");

const xhtml = (title, body) => `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops" xml:lang="zh-CN" lang="zh-CN">
<head><meta charset="UTF-8"/><title>${esc(title)}</title></head>
<body>
${body}
</body>
</html>
`;

function epubFiles(chapters) {
  const files = [["mimetype", "application/epub+zip"]];
  files.push([
    "META-INF/container.xml",
    `<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles>
</container>
`,
  ]);
  const items = chapters.map((c, i) => ({ id: `ch${i + 1}`, href: `ch${i + 1}.xhtml`, ...c }));
  files.push([
    "OEBPS/content.opf",
    `<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="bookid" xml:lang="zh-CN">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="bookid">${ID}</dc:identifier>
    <dc:title>${esc(TITLE)}</dc:title>
    <dc:creator>${esc(AUTHOR)}</dc:creator>
    <dc:language>zh-CN</dc:language>
    <meta property="dcterms:modified">${MODIFIED}</meta>
  </metadata>
  <manifest>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
${items.map((c) => `    <item id="${c.id}" href="${c.href}" media-type="application/xhtml+xml"/>`).join("\n")}
  </manifest>
  <spine>
${items.map((c) => `    <itemref idref="${c.id}"/>`).join("\n")}
  </spine>
</package>
`,
  ]);
  files.push([
    "OEBPS/nav.xhtml",
    xhtml(
      "目录",
      `<nav epub:type="toc"><h1>目录</h1><ol>
${items.map((c) => `<li><a href="${c.href}">${esc(c.title)}</a></li>`).join("\n")}
</ol></nav>`,
    ),
  ]);
  for (const c of items)
    files.push([`OEBPS/${c.href}`, xhtml(c.title, [`<h1>${esc(c.title)}</h1>`, ...c.paragraphs.map((p) => `<p>${esc(p)}</p>`)].join("\n"))]);
  return files;
}

// ---- minimal ZIP writer (stored entries, fixed timestamps) ----------------
const CRC_TABLE = Array.from({ length: 256 }, (_, n) => {
  let c = n;
  for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
  return c >>> 0;
});
function crc32(buf) {
  let c = 0xffffffff;
  for (const b of buf) c = CRC_TABLE[(c ^ b) & 0xff] ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
}
function zip(entries) {
  const DOS_TIME = 0, DOS_DATE = (2026 - 1980) << 9 | 1 << 5 | 1; // 2026-01-01
  const locals = [], centrals = [];
  let offset = 0;
  for (const [name, text] of entries) {
    const nameBuf = Buffer.from(name, "utf8");
    const data = Buffer.from(text, "utf8");
    const crc = crc32(data);
    const local = Buffer.alloc(30);
    local.writeUInt32LE(0x04034b50, 0);
    local.writeUInt16LE(20, 4);
    local.writeUInt16LE(0x0800, 6); // UTF-8 names
    local.writeUInt16LE(0, 8); // stored
    local.writeUInt16LE(DOS_TIME, 10);
    local.writeUInt16LE(DOS_DATE, 12);
    local.writeUInt32LE(crc, 14);
    local.writeUInt32LE(data.length, 18);
    local.writeUInt32LE(data.length, 22);
    local.writeUInt16LE(nameBuf.length, 26);
    local.writeUInt16LE(0, 28);
    locals.push(local, nameBuf, data);
    const central = Buffer.alloc(46);
    central.writeUInt32LE(0x02014b50, 0);
    central.writeUInt16LE(20, 4);
    central.writeUInt16LE(20, 6);
    central.writeUInt16LE(0x0800, 8);
    central.writeUInt16LE(0, 10);
    central.writeUInt16LE(DOS_TIME, 12);
    central.writeUInt16LE(DOS_DATE, 14);
    central.writeUInt32LE(crc, 16);
    central.writeUInt32LE(data.length, 20);
    central.writeUInt32LE(data.length, 24);
    central.writeUInt16LE(nameBuf.length, 28);
    central.writeUInt32LE(offset, 42);
    centrals.push(central, nameBuf);
    offset += 30 + nameBuf.length + data.length;
  }
  const centralSize = centrals.reduce((n, b) => n + b.length, 0);
  const end = Buffer.alloc(22);
  end.writeUInt32LE(0x06054b50, 0);
  end.writeUInt16LE(entries.length, 8);
  end.writeUInt16LE(entries.length, 10);
  end.writeUInt32LE(centralSize, 12);
  end.writeUInt32LE(offset, 16);
  return Buffer.concat([...locals, ...centrals, end]);
}

const chapters = parseGuide(fs.readFileSync(src, "utf8"));
fs.mkdirSync(path.dirname(out), { recursive: true });
fs.writeFileSync(out, zip(epubFiles(chapters)));
console.log(`wrote ${path.relative(root, out)}: ${chapters.length} chapters`);
