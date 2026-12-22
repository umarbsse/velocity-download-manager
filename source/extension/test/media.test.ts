import { test } from "node:test";
import assert from "node:assert/strict";
import {
  addDetection,
  classify,
  displayName,
  menuFor,
  rowDetail,
  primary,
  sizeFromHeaders,
  MAX_PER_TAB,
  MIN_FILE_BYTES,
  type DetectedMedia,
  type MediaInfo,
} from "../src/media.ts";

test("classifies manifests, files and segments", () => {
  assert.equal(classify("https://v.test/a/master.m3u8?token=1", undefined, undefined), "hls");
  assert.equal(classify("https://v.test/play", "application/vnd.apple.mpegurl; charset=utf-8", 300), "hls");
  assert.equal(classify("https://v.test/play", "application/x-mpegURL", 300), "hls");
  assert.equal(classify("https://v.test/manifest.mpd", "text/plain", 300), "dash");
  assert.equal(classify("https://v.test/x", "application/dash+xml", undefined), "dash");
  assert.equal(classify("https://v.test/movie.mp4", "video/mp4", 50_000_000), "file");
  assert.equal(classify("https://v.test/song", "audio/mpeg", MIN_FILE_BYTES), "file");
  assert.equal(classify("https://v.test/beep.mp3", "audio/mpeg", 2000), null, "too small");
  assert.equal(classify("https://v.test/clip.mp4", "video/mp4", undefined), null, "unknown size");
  assert.equal(classify("https://v.test/seg-1.ts", "video/mp2t", 9_000_000), null, "segment");
  assert.equal(classify("https://v.test/chunk.m4s", "video/mp4", 9_000_000), null, "segment");
  assert.equal(classify("https://v.test/page.html", "text/html", 9_000_000), null);
  assert.equal(classify("blob:https://v.test/1", "video/mp4", 9_000_000), null);
});

test("size comes from Content-Range total or Content-Length", () => {
  assert.equal(sizeFromHeaders([{ name: "Content-Length", value: "100" }]), 100);
  assert.equal(sizeFromHeaders([{ name: "content-length", value: "100" }, { name: "Content-Range", value: "bytes 0-99/5000" }]), 5000);
  assert.equal(sizeFromHeaders([{ name: "Content-Range", value: "bytes 0-99/*" }]), undefined);
  assert.equal(sizeFromHeaders(undefined), undefined);
});

const d = (id: number, url: string, kind: DetectedMedia["kind"], size?: number): DetectedMedia => ({ id, url, kind, size, at: id });

test("detections are de-duplicated, streams first, capped", () => {
  let list: DetectedMedia[] = [];
  list = addDetection(list, d(1, "https://v.test/movie.mp4?range=1", "file", 9e6))!;
  list = addDetection(list, d(2, "https://v.test/master.m3u8", "hls"))!;
  assert.equal(addDetection(list, d(3, "https://v.test/movie.mp4?range=2", "file", 9e6)), null, "same file, other query");
  assert.equal(addDetection(list, d(4, "https://v.test/master.m3u8", "hls")), null);
  list = addDetection(list, d(5, "https://v.test/master.m3u8?v=2", "hls"))!;
  assert.deepEqual(list.map((m) => m.id), [2, 5, 1]);
  assert.equal(primary(list)?.id, 2);
  assert.equal(primary([d(1, "https://a/1.mp4", "file", 1e6), d(2, "https://a/2.mp4", "file", 5e6)])?.id, 2);
  for (let i = 10; i < 100; i++) list = addDetection(list, d(i, `https://v.test/${i}.m3u8`, "hls")) ?? list;
  assert.equal(list.length, MAX_PER_TAB);
  assert.equal(displayName(d(1, "https://v.test/a/My%20Song.mp3", "file")), "My Song.mp3");
  assert.equal(displayName(d(1, "https://v.test/a/index.m3u8", "hls")), "HLS stream (index.m3u8)");
});

const info: MediaInfo = {
  kind: "hls",
  drm: false,
  live: false,
  duration: 60,
  variants: [
    { id: "v1", label: "1080p · 5.0 Mbit/s", height: 1080, bandwidth: 5_000_000 },
    { id: "v0", label: "360p", height: 360, bandwidth: 800_000 },
  ],
  audio: [],
  subtitles: [],
  ffmpeg_available: true,
};

test("menu offers qualities and audio only; refuses DRM and live", () => {
  const m = menuFor(info, "mkv");
  assert.deepEqual(m.entries.map((e) => e.label), ["1080p", "360p", "Audio only"]);
  assert.deepEqual(m.entries[0]!.selection, { video: "v1", container: "mkv" });
  assert.equal(m.entries[0]!.detail, "5.0 Mbit/s");
  assert.deepEqual(m.entries[2]!.selection, { audio_only: true, container: "m4a" });
  assert.equal(m.message, undefined);
  assert.match(menuFor({ ...info, ffmpeg_available: false }).message ?? "", /FFmpeg/);
  assert.deepEqual(menuFor({ ...info, drm: true }).entries, []);
  assert.match(menuFor({ ...info, drm: true }).message ?? "", /DRM/);
  assert.match(menuFor({ ...info, live: true }).message ?? "", /Live/);
  assert.equal(menuFor({ ...info, variants: [] }).entries[0]!.label, "Video");
});

test("pieces of adaptive streams are never offered as files", () => {
  const big = 5 * 1024 * 1024;
  assert.equal(classify("https://rr3---sn-x.googlevideo.com/videoplayback?itag=137&range=0-999", "video/mp4", big), null);
  assert.equal(classify("https://cdn.test/v.mp4?range=0-500000", "video/mp4", big), null);
  assert.equal(classify("https://cdn.test/v?rn=3&rbuf=0", "video/mp4", big), null);
  assert.equal(classify("https://cdn.test/movie.mp4?token=1", "video/mp4", big), "file");
});

test("the page's own video comes first and its menu reads the site", () => {
  const at = 1;
  const file: DetectedMedia = { id: 1, url: "https://v.test/a.mp4", kind: "file", size: 9e6, at };
  const hls: DetectedMedia = { id: 2, url: "https://v.test/m.m3u8", kind: "hls", at: 2 };
  const page: DetectedMedia = { id: 3, url: "https://www.youtube.test/watch?v=1", kind: "page", at: 3 };
  let list = addDetection([], file)!;
  list = addDetection(list, page)!;
  list = addDetection(list, hls)!;
  assert.deepEqual(list.map((m) => m.kind), ["hls", "page", "file"]);
  assert.equal(primary(list)?.kind, "page");
  assert.equal(addDetection(list, { ...page, id: 9 }), null, "same page once");
  assert.match(displayName(page), /./);

  const info: MediaInfo = {
    kind: "site",
    title: "Clip",
    drm: false,
    live: false,
    variants: [
      { id: "137", label: "1080p60", height: 1080, bandwidth: 4_000_000, size: 50 * 1024 * 1024 },
      { id: "18", label: "360p", height: 360, bandwidth: 500_000 },
    ],
    audio: [],
    subtitles: [],
    ffmpeg_available: true,
  };
  const menu = menuFor(info, "");
  assert.equal(menu.entries[0]!.label, "1080p60");
  assert.equal(menu.entries[0]!.detail, "50.0 MB");
  assert.equal(menu.entries[1]!.detail, "0.5 Mbit/s");
  assert.ok(menu.entries.every((e) => e.selection.source === "site"));
  assert.deepEqual(menu.entries.slice(-2).map((e) => e.selection.container), ["m4a", "mp3"]);
});

test("panel options: minimum file size and audio entries", () => {
  assert.equal(classify("https://v.test/a.mp4", "video/mp4", 300 * 1024), null);
  assert.equal(classify("https://v.test/a.mp4", "video/mp4", 300 * 1024, 100 * 1024), "file");
  const info: MediaInfo = { kind: "hls", drm: false, live: false, variants: [], audio: [], subtitles: [], ffmpeg_available: true };
  assert.equal(menuFor(info, "", false).entries.length, 1);
  assert.equal(menuFor(info, "", true).entries.length, 2);
});

test("menu rows read like a file list", () => {
  assert.equal(rowDetail({ label: "480p", selection: { container: "" } }, { kind: "hls" }), "MP4 file, quality 480p");
  assert.equal(rowDetail({ label: "1080p60", detail: "50.0 MB", selection: { container: "mkv" } }, { kind: "page" }), "MKV file, quality 1080p60 HD, 50.0 MB");
  assert.equal(rowDetail({ label: "Audio only", detail: "MP3", selection: { audio_only: true } }, { kind: "page" }), "Audio only, MP3");
  assert.equal(rowDetail({ label: "Download", selection: {} }, { kind: "file", size: 2048 }), "2.0 KB");
});
