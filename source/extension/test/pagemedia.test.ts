import assert from "node:assert/strict";
import { test } from "node:test";
import { classify, isStreamPiece, menuFor } from "../src/media.ts";
import { facebookFile, facebookMedia, facebookTitle, isoSeconds, objectAfter, readableSite, vimeoPlayer, vimeoStreams, youtubeMedia } from "../src/pagemedia.ts";

const cdn = "https://video-x.xx.fbcdn.net/o1/v/t2";
const feed = "https://www.facebook.com/?sk=h_chr";
const manifest = `<?xml version="1.0"?><MPD type="static" mediaPresentationDuration="PT0H4M28.5S"><Period><AdaptationSet contentType="video">
<Representation id="11v" bandwidth="1872083" codecs="vp09.00.40.08" mimeType="video/mp4" width="1080" height="1920"><BaseURL>${cdn}/v.mp4?a=1&amp;oh=2</BaseURL><SegmentBase indexRange="1-2"/></Representation>
<Representation id="12v" bandwidth="10" codecs="vp09.00.40.08" mimeType="video/mp4" height="360"><BaseURL>https://evil.test/v.mp4</BaseURL></Representation></AdaptationSet>
<AdaptationSet><Representation id="13a" mimeType="audio/mp4" codecs="mp4a.40.29" bandwidth="49237"><BaseURL>${cdn}/a.mp4?b=1</BaseURL></Representation></AdaptationSet></Period></MPD>`;

test("only known sites are read", () => {
  assert.equal(readableSite("https://www.youtube.com/watch?v=1"), "youtube");
  assert.equal(readableSite("https://www.youtube-nocookie.com/embed/1"), "youtube");
  assert.equal(readableSite("https://www.facebook.com/"), "facebook");
  assert.equal(readableSite("https://notfacebook.com/"), null);
  assert.equal(readableSite("http://www.facebook.com/"), null);
  assert.equal(readableSite("x"), null);
});

test("facebook: qualities with their sound, only from Facebook's video servers", () => {
  const m = facebookMedia({ id: "10155", title: "(3) Facebook", manifest, hd: `${cdn}/hd.mp4`, sd: "javascript:alert(1)" }, feed)!;
  assert.equal(m.url, "https://www.facebook.com/watch/?v=10155");
  const j = JSON.parse(m.json);
  assert.deepEqual(j.formats.map((f: { format_id: string }) => f.format_id), ["hd", "11v", "13a"]);
  assert.equal(j.formats[1].url, `${cdn}/v.mp4?a=1&oh=2`);
  assert.deepEqual([j.formats[2].vcodec, j.formats[2].ext], ["none", "m4a"]);
  assert.equal(j.duration, 268.5);
  assert.equal(j.title, "Facebook video 10155");
  assert.equal(facebookMedia({ id: "../x", manifest }, feed), null);
  assert.equal(facebookMedia({ id: "1", manifest: "" }, feed), null);
  assert.equal(JSON.parse(facebookMedia({ id: "1", live: true }, feed)!.json).is_live, true);
});

test("facebook: titles, durations and whole files", () => {
  assert.equal(facebookTitle("(12) A talk | Facebook", "1"), "A talk");
  assert.equal(facebookTitle("Vote for\nus http://cnn.it/2eERh5f | CNN | Facebook", "1"), "Vote for us | CNN");
  assert.equal(facebookTitle(undefined, "7"), "Facebook video 7");
  assert.equal(isoSeconds("PT1H2M3S"), 3723);
  assert.equal(isoSeconds("P1D"), undefined);
  assert.equal(facebookFile(`${cdn}/v.mp4?oh=2&bytestart=939&byteend=1135490`), `${cdn}/v.mp4?oh=2`);
  assert.equal(facebookFile("https://fbcdn.net.evil.test/v"), undefined);
});

test("youtube: a list of qualities without addresses", () => {
  const raw = {
    title: "T", seconds: "634", formats: [
      { itag: 299, type: 'video/mp4; codecs="avc1.64002a"', width: 1920, height: 1080, fps: 60, bitrate: 3558000, size: "282209171", original: true },
      { itag: 140, type: 'audio/mp4; codecs="mp4a.40.2"', bitrate: 129000, size: "10271496", original: true },
      { itag: "x", type: "text/html" }, null,
    ],
  };
  const j = JSON.parse(youtubeMedia(raw, "https://www.youtube.com/watch?v=1")!.json);
  assert.equal(j.listing, true);
  assert.equal(j.duration, 634);
  assert.deepEqual(j.formats.map((f: { format_id: string; filesize: number }) => [f.format_id, f.filesize]), [["299", 282209171], ["140", 10271496]]);
  assert.equal(youtubeMedia({ formats: [] }, "https://www.youtube.com/watch?v=1"), null);
  assert.equal(youtubeMedia("no", "https://www.youtube.com/watch?v=1"), null);
});

test("the menu names codecs that not every player shows", () => {
  const v = (id: string, codecs: string | null) => ({ id, label: id, bandwidth: 1_400_000, codecs });
  const menu = menuFor({ kind: "site", drm: false, live: false, variants: [v("1", "av01.0.08"), v("2", "avc1.64"), v("3", null)], audio: [], subtitles: [], ffmpeg_available: true }, "mp4", false);
  assert.deepEqual(menu.entries.map((e) => e.detail), ["1.4 Mbit/s, AV1", "1.4 Mbit/s", "1.4 Mbit/s"]);
});

test("pieces of Facebook and Instagram videos are never offered as files", () => {
  const piece = `${cdn}/v.mp4?oh=2&bytestart=939&byteend=1135490`;
  assert.ok(isStreamPiece(piece));
  assert.equal(classify(piece, "video/mp4", 1_710_987), null);
  // Tracks without sound, also when asked for as a whole.
  const tag = btoa(JSON.stringify({ vencode_tag: "dash_r2av1-r1gen2vp9-adv_q80" }));
  assert.ok(isStreamPiece(`https://scontent.cdninstagram.com/v.mp4?efg=${encodeURIComponent(tag)}`));
  assert.ok(!isStreamPiece(`${cdn}/hd.mp4?efg=${encodeURIComponent(btoa('{"vencode_tag":"progressive_h264-basic"}'))}`));
});

test("vimeo: the player's address of a video page", () => {
  assert.equal(vimeoPlayer("https://vimeo.com/22439234"), "https://player.vimeo.com/video/22439234");
  assert.equal(vimeoPlayer("https://vimeo.com/channels/staffpicks/22439234?x=1"), "https://player.vimeo.com/video/22439234");
  assert.equal(vimeoPlayer("https://www.vimeo.com/22439234/abcdef1234"), "https://player.vimeo.com/video/22439234?h=abcdef1234");
  assert.equal(vimeoPlayer("https://player.vimeo.com/video/22439234?h=1"), "https://player.vimeo.com/video/22439234?h=1");
  for (const no of ["https://vimeo.com/", "https://vimeo.com/features", "http://vimeo.com/22439234", "https://notvimeo.com/22439234", "https://vimeo.com.evil.test/22439234", "x"])
    assert.equal(vimeoPlayer(no), undefined, no);
});

test("vimeo: streams from the player's settings, only on Vimeo's own servers", () => {
  const hls = {
    default_cdn: "b",
    cdns: {
      a: { url: "https://a.vimeocdn.com/x.m3u8" },
      b: { avc_url: "https://b.vimeocdn.com/avc.m3u8", url: "https://b.vimeocdn.com/all.m3u8" },
      c: { avc_url: "https://evil.test/x.m3u8", url: "http://c.vimeocdn.com/x.m3u8" },
    },
  };
  const page = `<script>window.playerConfig = ${JSON.stringify({ t: 'a "quoted" }{', request: { files: { hls } } })}; var other = {}</script>`;
  assert.deepEqual(vimeoStreams(objectAfter(page, "playerConfig")), ["https://b.vimeocdn.com/avc.m3u8", "https://a.vimeocdn.com/x.m3u8"]);
  assert.deepEqual(vimeoStreams(undefined), []);
  assert.deepEqual(vimeoStreams({ request: { files: { hls: { cdns: 3 } } } }), []);
  assert.equal(objectAfter("playerConfig = {broken", "playerConfig"), undefined);
  assert.equal(objectAfter("nothing", "playerConfig"), undefined);
});
