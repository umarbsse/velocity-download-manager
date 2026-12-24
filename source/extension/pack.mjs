// Makes the packages to upload to the browser stores (docs/STORE_GUIDE.md):
//   npm run build && npm run pack
// The Chrome Web Store and Edge Add-ons assign the extension's ID themselves
// and refuse a package with a "key".
import { deflateRawSync, crc32 } from "node:zlib";
import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { buildManifest } from "./src/manifest.ts";

const { version } = JSON.parse(readFileSync("package.json", "utf8"));

function zip(files) {
  const parts = [], dir = [];
  let at = 0;
  for (const [name, data] of files) {
    const n = Buffer.from(name), z = deflateRawSync(data, { level: 9 });
    const h = Buffer.alloc(26);
    h.writeUInt16LE(20, 0); h.writeUInt16LE(0x800, 2); h.writeUInt16LE(8, 4);
    h.writeUInt16LE(0, 6); h.writeUInt16LE(0x21, 8); // 1980-01-01: same input, same package
    h.writeUInt32LE(crc32(data), 10); h.writeUInt32LE(z.length, 14); h.writeUInt32LE(data.length, 18);
    h.writeUInt16LE(n.length, 22);
    const tail = Buffer.alloc(14);
    tail.writeUInt32LE(at, 10);
    dir.push(Buffer.from("PK\x01\x02\x14\0", "latin1"), h, tail, n);
    parts.push(Buffer.from("PK\x03\x04", "latin1"), h, n, z);
    at += 30 + n.length + z.length;
  }
  const d = Buffer.concat(dir), end = Buffer.alloc(22);
  end.write("PK\x05\x06", "latin1");
  end.writeUInt16LE(files.length, 8); end.writeUInt16LE(files.length, 10);
  end.writeUInt32LE(d.length, 12); end.writeUInt32LE(at, 16);
  return Buffer.concat([...parts, d, end]);
}

for (const target of ["chromium", "firefox"]) {
  const root = `dist/${target}`;
  const names = readdirSync(root, { recursive: true, withFileTypes: true })
    .filter((e) => e.isFile())
    .map((e) => `${e.parentPath}/${e.name}`.replaceAll("\\", "/").slice(root.length + 1))
    .sort();
  const files = names.map((n) => [n, n === "manifest.json" ? Buffer.from(JSON.stringify(buildManifest(target, version, true), null, 2)) : readFileSync(`${root}/${n}`)]);
  const out = `dist/velocity-${target}-store-${version}.zip`;
  writeFileSync(out, zip(files));
  console.log(`${out}: ${files.length} files`);
}
