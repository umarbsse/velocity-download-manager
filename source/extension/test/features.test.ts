import { test } from "node:test";
import assert from "node:assert/strict";
import { proxyFromRequest, proxyFromSettings } from "../src/proxy.ts";
import { looksLikeFile, readSizes, sizeOf } from "../src/sizes.ts";
import { fileType, menuFor, type MediaInfo } from "../src/media.ts";
import { buildManifest } from "../src/manifest.ts";

test("proxy set by another extension: fixed servers and bypass list", () => {
  const one = { mode: "fixed_servers", rules: { singleProxy: { scheme: "https", host: "vpn.test", port: 8443 }, bypassList: ["*.lan.test", "<local>", "skip.test:8080"] } };
  assert.equal(proxyFromSettings(one, "https://a.test/f"), "https://vpn.test:8443");
  assert.equal(proxyFromSettings(one, "http://nas.lan.test/f"), undefined);
  assert.equal(proxyFromSettings(one, "http://nas/f"), undefined);
  assert.equal(proxyFromSettings(one, "http://skip.test:8080/f"), undefined);
  assert.equal(proxyFromSettings(one, "http://skip.test/f"), "https://vpn.test:8443");
  const per = { mode: "fixed_servers", rules: { proxyForHttps: { scheme: "socks5", host: "10.0.0.1" }, fallbackProxy: { host: "f.test" } } };
  assert.equal(proxyFromSettings(per, "https://a.test/f"), "socks5h://10.0.0.1:1080");
  assert.equal(proxyFromSettings(per, "http://a.test/f"), "http://f.test:80");
  assert.equal(proxyFromSettings({ mode: "fixed_servers", rules: { singleProxy: { scheme: "quic", host: "q.test", port: 1 } } }, "https://a.test/"), undefined);
  for (const mode of ["direct", "system", "auto_detect"]) assert.equal(proxyFromSettings({ mode }, "https://a.test/"), undefined);
});

test("proxy set by another extension: scripts naming one server, and Firefox", () => {
  const pac = (data: string) => proxyFromSettings({ mode: "pac_script", pacScript: { data } }, "https://a.test/");
  assert.equal(pac('function FindProxyForURL(u,h){ if (h=="x") return "DIRECT"; return "HTTPS n1.vpn.test:443; HTTPS n1.vpn.test:443"; }'), "https://n1.vpn.test:443");
  assert.equal(pac('return "PROXY a.test:1; PROXY b.test:2"'), undefined);
  assert.equal(pac('return "SOCKS5 a.test:9"'), "socks5h://a.test:9");
  assert.equal(proxyFromRequest({ type: "socks", host: "s.test", port: 1080, proxyDNS: false }), "socks5://s.test:1080");
  assert.equal(proxyFromRequest({ type: "https", host: "s.test", port: 443 }), "https://s.test:443");
  assert.equal(proxyFromRequest({ type: "direct", host: "", port: 0 }), undefined);
  assert.equal(proxyFromRequest(null), undefined);
});

test("link sizes: what is asked and how answers are read", async () => {
  const link = (url: string, kind: "link" | "image" = "link") => ({ url, text: "", kind });
  assert.ok(looksLikeFile(link("https://a.test/x.zip")));
  assert.ok(looksLikeFile(link("https://a.test/thumb", "image")));
  assert.ok(!looksLikeFile(link("https://a.test/logout")));
  assert.ok(!looksLikeFile(link("https://a.test/index.php")));
  assert.ok(!looksLikeFile(link("ftp://a.test/x.zip")));
  const answer = (h: Record<string, string>, ok = true) => ({ ok, headers: { get: (n: string) => h[n] ?? null } });
  assert.equal(sizeOf(answer({ "content-length": "1234" })), 1234);
  assert.equal(sizeOf(answer({ "content-length": "1234", "content-encoding": "gzip" })), undefined);
  assert.equal(sizeOf(answer({ "content-length": "9" }, false)), undefined);
  assert.equal(sizeOf(answer({})), undefined);

  const urls = Array.from({ length: 20 }, (_, i) => `https://a.test/${i}`);
  const got = new Map<string, number | undefined>();
  let now = 0, most = 0;
  await readSizes(urls, (u, s) => got.set(u, s), async (u, init) => {
    assert.equal(init.method, "HEAD");
    most = Math.max(most, ++now);
    await new Promise((r) => setTimeout(r, 2));
    now--;
    if (u.endsWith("/3")) throw new Error("offline");
    return answer({ "content-length": u.split("/").pop()! });
  });
  assert.equal(got.size, 20);
  assert.equal(got.get("https://a.test/7"), 7);
  assert.equal(got.get("https://a.test/3"), undefined);
  assert.equal(most, 6);
});

test("video panel: a row for every chosen type, and types of direct files", () => {
  const info: MediaInfo = {
    kind: "hls", drm: false, live: false, audio: [], subtitles: [], ffmpeg_available: true,
    variants: [{ id: "a", label: "720p", height: 720, bandwidth: 1 }, { id: "b", label: "360p", height: 360, bandwidth: 1 }],
  };
  assert.deepEqual(menuFor(info, ["mp4", "mkv"], false).entries.map((e) => `${e.label} ${e.selection.container}`), ["720p mp4", "720p mkv", "360p mp4", "360p mkv"]);
  assert.deepEqual(menuFor(info, [], false).entries.map((e) => e.selection.container), ["", ""]);
  assert.deepEqual(menuFor({ ...info, variants: [] }, ["mp4", "ts"], false).entries.map((e) => e.detail), ["MP4", "TS"]);
  assert.equal(fileType("https://a.test/v.flv?x=1", "video/mp4"), "flv");
  assert.equal(fileType("https://a.test/get.php", "video/webm; codecs=vp9"), "webm");
  assert.equal(fileType("https://a.test/play", undefined), "");
});

test("store packages: no fixed key, data use declared for Firefox", () => {
  assert.ok(!("key" in buildManifest("chromium", "1.0", true)));
  assert.ok("key" in buildManifest("chromium", "1.0"));
  assert.ok((buildManifest("chromium", "1.0").permissions as string[]).includes("proxy"));
  assert.ok(!(buildManifest("firefox", "1.0").permissions as string[]).includes("proxy"));
  assert.match(JSON.stringify(buildManifest("firefox", "1.0", true)), /data_collection_permissions/);
  assert.doesNotMatch(JSON.stringify(buildManifest("firefox", "1.0")), /data_collection/);
});
