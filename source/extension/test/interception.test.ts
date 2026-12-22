import { test } from "node:test";
import assert from "node:assert/strict";
import { decide, hostMatches, extensionOf, DEFAULT_EXTENSIONS, type InterceptionSettings, addressMatches } from "../src/interception.ts";
import { buildManifest, FIREFOX_ID } from "../src/manifest.ts";

const settings = (over: Partial<InterceptionSettings> = {}): InterceptionSettings => ({
  enabled: true,
  extensions: [...DEFAULT_EXTENSIONS],
  excludedSites: [],
  includedSites: [],
  minSizeBytes: 0,
  ...over,
});

test("captures known extensions from filename, URL, or MIME", () => {
  assert.deepEqual(decide({ url: "https://a.test/x/setup.exe" }, settings()), { intercept: true, extension: "exe" });
  assert.deepEqual(decide({ url: "https://a.test/dl?id=1", filename: "C:\\Users\\me\\Downloads\\movie.MKV" }, settings()), {
    intercept: true,
    extension: "mkv",
  });
  assert.deepEqual(decide({ url: "https://a.test/dl?id=1", mime: "application/zip; charset=binary" }, settings()), {
    intercept: true,
    extension: "zip",
  });
  assert.deepEqual(decide({ url: "https://a.test/a%20b.tar.gz" }, settings()), { intercept: true, extension: "gz" });
});

test("wildcard extensions like r0? match split archives", () => {
  assert.equal(decide({ url: "https://a.test/f.r01" }, settings()).intercept, true);
  assert.equal(decide({ url: "https://a.test/f.r123" }, settings()).intercept, false);
});

test("skips non-captured types and unknown types", () => {
  assert.deepEqual(decide({ url: "https://a.test/page.html" }, settings()), {
    intercept: false,
    reason: "extension .html not captured",
  });
  assert.deepEqual(decide({ url: "https://a.test/download" }, settings()), { intercept: false, reason: "unknown file type" });
});

test("respects disabled state, bypass key, and schemes", () => {
  assert.equal(decide({ url: "https://a.test/a.zip" }, settings({ enabled: false })).intercept, false);
  assert.equal(decide({ url: "https://a.test/a.zip", bypass: true }, settings()).intercept, false);
  assert.equal(decide({ url: "blob:https://a.test/123" }, settings()).intercept, false);
  assert.equal(decide({ url: "data:application/zip;base64,AA" }, settings()).intercept, false);
  assert.equal(decide({ url: "not a url" }, settings()).intercept, false);
  assert.equal(decide({ url: "ftp://a.test/pub/a.iso" }, settings()).intercept, true);
});

test("site exclude list checks download, final, and page hosts", () => {
  const s = settings({ excludedSites: ["example.com"] });
  assert.equal(decide({ url: "https://cdn.example.com/a.zip" }, s).intercept, false);
  assert.equal(decide({ url: "https://cdn.other.test/a.zip", pageUrl: "https://www.example.com/p" }, s).intercept, false);
  assert.equal(decide({ url: "https://r.test/go", finalUrl: "https://example.com/a.zip" }, s).intercept, false);
  assert.equal(decide({ url: "https://notexample.com/a.zip" }, s).intercept, true);
});

test("include list restricts capture to listed sites", () => {
  const s = settings({ includedSites: ["*.files.test"] });
  assert.equal(decide({ url: "https://dl.files.test/a.zip" }, s).intercept, true);
  assert.equal(decide({ url: "https://elsewhere.test/a.zip" }, s).intercept, false);
});

test("minimum size only applies when size is known", () => {
  const s = settings({ minSizeBytes: 1000 });
  assert.equal(decide({ url: "https://a.test/a.zip", fileSize: 999 }, s).intercept, false);
  assert.equal(decide({ url: "https://a.test/a.zip", fileSize: 1000 }, s).intercept, true);
  assert.equal(decide({ url: "https://a.test/a.zip", fileSize: -1 }, s).intercept, true);
});

test("hostMatches and extensionOf edge cases", () => {
  assert.equal(hostMatches("Example.COM.", "https://example.com/path"), true);
  assert.equal(hostMatches("example.com", ""), false);
  assert.equal(extensionOf(".bashrc"), "");
  assert.equal(extensionOf("file."), "");
  assert.equal(extensionOf("dir.d/file"), "");
});

test("manifests per target", () => {
  const c = buildManifest("chromium", "0.1.0");
  assert.equal(c.manifest_version, 3);
  assert.deepEqual(c.background, { service_worker: "background.js", type: "module" });
  assert.equal("browser_specific_settings" in c, false);
  const f = buildManifest("firefox", "0.1.0") as { browser_specific_settings: { gecko: { id: string } } };
  assert.equal(f.browser_specific_settings.gecko.id, FIREFOX_ID);
  assert.throws(() => buildManifest("chromium", "1.0-beta"));
});

test("excluded addresses cover a folder, not the whole site", () => {
  assert.ok(addressMatches("https://www.example.com/files/a.zip", "example.com/files/"));
  assert.ok(addressMatches("https://example.com/files", "https://example.com/files"));
  assert.ok(!addressMatches("https://example.com/files2/a.zip", "example.com/files"));
  assert.ok(addressMatches("https://example.com/x/y.exe", "example.com/*/y.exe"));
  assert.ok(!addressMatches("https://example.com/files/a.zip", "example.com"));
  const s = settings({ excludedSites: ["example.com/files/"] });
  assert.equal(decide({ url: "https://example.com/files/a.zip" }, s).intercept, false);
  assert.equal(decide({ url: "https://example.com/other/a.zip" }, s).intercept, true);
});
