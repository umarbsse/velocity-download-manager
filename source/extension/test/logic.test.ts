import { test } from "node:test";
import assert from "node:assert/strict";
import {
  BypassList,
  candidateFromItem,
  cookieHeader,
  extensionCounts,
  filterLinks,
  normalizeLinks,
  toInterceptionSettings,
  urlExt,
  type BrowserConfig,
  type PageLink,
} from "../src/logic.ts";
import { decide } from "../src/interception.ts";
import { buildManifest, CHROMIUM_DEV_ID, CHROMIUM_PUBLIC_KEY } from "../src/manifest.ts";
import { createHash } from "node:crypto";

const cfg: BrowserConfig = {
  enabled: true,
  extensions: ["zip", "exe"],
  excluded_sites: ["intranet.test"],
  included_sites: [],
  min_size_kb: 10,
  confirm_dialog: true,
  send_cookies: false,
};

test("settings combine app config with the local switch", () => {
  const s = toInterceptionSettings(cfg, true);
  assert.equal(s.enabled, true);
  assert.equal(s.minSizeBytes, 10240);
  assert.equal(toInterceptionSettings(cfg, false).enabled, false);
  assert.equal(toInterceptionSettings({ ...cfg, enabled: false }, true).enabled, false);
});

test("download items map to candidates and decisions", () => {
  const item = { url: "https://r.test/go", finalUrl: "https://cdn.test/f.zip", filename: "", mime: "application/zip", fileSize: -1, totalBytes: 50000, referrer: "https://page.test/" };
  const c = candidateFromItem(item, false);
  assert.equal(c.fileSize, 50000);
  assert.equal(c.filename, undefined);
  assert.equal(c.pageUrl, "https://page.test/");
  assert.equal(decide(c, toInterceptionSettings(cfg, true)).intercept, true);
  // Too small, excluded site, bypass.
  assert.equal(decide(candidateFromItem({ ...item, totalBytes: 100 }, false), toInterceptionSettings(cfg, true)).intercept, false);
  assert.equal(decide(candidateFromItem({ ...item, referrer: "https://intranet.test/x" }, false), toInterceptionSettings(cfg, true)).intercept, false);
  assert.equal(decide(candidateFromItem(item, true), toInterceptionSettings(cfg, true)).intercept, false);
});

test("cookie header is built safely", () => {
  assert.equal(cookieHeader([{ name: "a", value: "1" }, { name: "b", value: "x y" }]), "a=1; b=x y");
  assert.equal(cookieHeader([{ name: "bad\r\n", value: "1" }, { name: "c", value: "2\n3" }]), undefined);
  assert.equal(cookieHeader([]), undefined);
});

test("links are normalized, deduplicated and filtered", () => {
  const raw: PageLink[] = [
    { url: "https://a.test/f.zip#top", text: " Zip ", kind: "link" },
    { url: "https://a.test/f.zip", text: "dup", kind: "link" },
    { url: "javascript:void(0)", text: "x", kind: "link" },
    { url: "mailto:a@b.test", text: "mail", kind: "link" },
    { url: "https://a.test/img/p.PNG", text: "", kind: "image" },
    { url: "https://a.test/doc.pdf?x=1", text: "Manual", kind: "link" },
    { url: "not a url", text: "", kind: "link" },
  ];
  const links = normalizeLinks(raw);
  assert.deepEqual(links.map((l) => l.url), ["https://a.test/f.zip", "https://a.test/img/p.PNG", "https://a.test/doc.pdf?x=1"]);
  assert.equal(links[0]!.text, "Zip");
  assert.equal(urlExt("https://a.test/doc.pdf?x=1"), "pdf");
  assert.equal(urlExt("https://a.test/dir/"), "");
  assert.deepEqual(extensionCounts(links).map(([e]) => e).sort(), ["pdf", "png", "zip"]);
  assert.equal(filterLinks(links, "manual", new Set()).length, 1);
  assert.equal(filterLinks(links, "", new Set(["zip", "png"])).length, 2);
  assert.equal(filterLinks(links, "a.test", new Set(["pdf"])).length, 1);
});

test("bypass list expires and is consumed once", () => {
  let now = 1000;
  const b = new BypassList(5000, () => now);
  b.add("https://a.test/x.zip");
  assert.equal(b.take("https://other.test/"), false);
  assert.equal(b.take(undefined, "https://a.test/x.zip"), true);
  assert.equal(b.take("https://a.test/x.zip"), false);
  b.add("https://a.test/y.zip");
  now += 6000;
  assert.equal(b.take("https://a.test/y.zip"), false);
});

test("manifest key yields the ID the native host allows", () => {
  const der = Buffer.from(CHROMIUM_PUBLIC_KEY, "base64");
  const hex = createHash("sha256").update(der).digest("hex").slice(0, 32);
  const id = [...hex].map((c) => String.fromCharCode(97 + parseInt(c, 16))).join("");
  assert.equal(id, CHROMIUM_DEV_ID);
  const m = buildManifest("chromium", "0.1.0") as { key: string; action: { default_popup: string }; content_scripts: unknown[] };
  assert.equal(m.key, CHROMIUM_PUBLIC_KEY);
  assert.equal(m.action.default_popup, "popup.html");
  assert.equal(m.content_scripts.length, 1);
  assert.equal("key" in buildManifest("firefox", "0.1.0"), false);
});
