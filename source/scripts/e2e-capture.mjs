// Real-browser capture test: does the browser keep its own copy of a file that
// Velocity took? Drives Chrome or Edge through the DevTools pipe with a
// throwaway profile, an isolated vdmcore and vdm-testserver.
//
//   node scripts/e2e-capture.mjs [--browser <exe>] [--only <case,case>] [--port <n>] [--log]
//   node scripts/e2e-capture.mjs --sites <address> [<address> ...] [--quality 360] [--parallel 4] [--panel]
//     real video pages (network): what the panel offers and how fast, then the whole
//     video is downloaded ("embed:<address>": shown in a frame of a local page), decoded, and compared with the length of the page's video
//
// The bridge is registered under a test name (com.velocity_dm.nmhost_e2e<port>) used
// by a changed copy of the extension, so an installed Velocity keeps its own.
import { spawn, execFileSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { connect } from "node:net";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { randomUUID } from "node:crypto";

const root = dirname(dirname(fileURLToPath(import.meta.url)));
const bin = join(root, "target", "debug");
const arg = (n, d) => { const i = process.argv.indexOf(n); return i > 0 ? process.argv[i + 1] : d; };
const browser = arg("--browser", "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe");
const sites = process.argv.includes("--sites") ? process.argv.slice(process.argv.indexOf("--sites") + 1).filter((a) => /^(embed:)?http/.test(a)) : [];
const only = sites.length ? "sites" : arg("--only", "");
const port = Number(arg("--port", "8793")); // runs side by side need their own
const NAME = "com.velocity_dm.nmhost", TEST_NAME = `${NAME}_e2e${port}`;
const KEYS = ["Google\\Chrome", "Microsoft\\Edge"].map((b) => `HKCU\\Software\\${b}\\NativeMessagingHosts\\${TEST_NAME}`);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const until = async (f, ms, what) => { const end = Date.now() + ms; for (;;) { const v = await f(); if (v) return v; if (Date.now() > end) { if (what) throw new Error(`timeout: ${what}`); return undefined; } await sleep(200); } };

const work = mkdtempSync(join(tmpdir(), "vdm-capture-"));
const dirs = Object.fromEntries(["data", "velocity", "browser", "profile", "ext"].map((n) => { const p = join(work, n); mkdirSync(p); return [n, p]; }));
const pipeName = "vdm-e2e-" + randomUUID();
const env = { ...process.env, VDM_DATA_DIR: dirs.data, VDM_PIPE_NAME: pipeName, VDM_NO_TRAY: "1", VDM_CORE_PATH: join(bin, "vdmcore.exe"), VDM_UI_PATH: join(work, "none.exe") };

cpSync(arg("--ext", join(root, "extension", "dist", "chromium")), dirs.ext, { recursive: true });
for (const f of readdirSync(dirs.ext).filter((x) => x.endsWith(".js")))
  writeFileSync(join(dirs.ext, f), readFileSync(join(dirs.ext, f), "utf8").replaceAll(NAME, TEST_NAME));
const manifest = JSON.parse(readFileSync(join(dirs.ext, "manifest.json"), "utf8"));
const wrapper = join(work, "host.bat");
writeFileSync(wrapper, ["@echo off", ...Object.keys(env).filter((k) => k.startsWith("VDM_")).map((k) => `set ${k}=${env[k]}`),
  `if exist "${work}\\slow" ping -n 3 127.0.0.1 >nul`, `if exist "${work}\\late" ping -n 19 127.0.0.1 >nul`, `"${bin}\\vdm-nmhost.exe" %*`].join("\r\n"));
const hostJson = join(work, "host.json");
const EXT_ID = "ffoaehjafnlkjecfaigcfajdmkmhhbgf";
writeFileSync(hostJson, JSON.stringify({ name: TEST_NAME, description: "test", path: wrapper, type: "stdio", allowed_origins: [`chrome-extension://${EXT_ID}/`] }));

// -- vdmcore client -----------------------------------------------------------
let core, coreId = 1, coreBuf = Buffer.alloc(0); const coreWait = new Map();
function coreCall(req) {
  const id = coreId++; const b = Buffer.from(JSON.stringify({ ...req, id })); const h = Buffer.alloc(4); h.writeUInt32LE(b.length);
  return new Promise((ok, bad) => { coreWait.set(id, (m) => (m.ok ? ok(m.result) : bad(new Error(JSON.stringify(m))))); core.write(Buffer.concat([h, b])); });
}
async function coreConnect() {
  await until(() => existsSync(join(dirs.data, "ipc.token")), 10000, "vdmcore token");
  core = await until(() => new Promise((r) => { const s = connect("\\\\.\\pipe\\" + pipeName, () => r(s)); s.on("error", () => r(undefined)); }), 10000, "vdmcore pipe");
  core.on("data", (d) => {
    coreBuf = Buffer.concat([coreBuf, d]);
    while (coreBuf.length >= 4 && coreBuf.length >= 4 + coreBuf.readUInt32LE()) {
      const n = coreBuf.readUInt32LE(); const m = JSON.parse(coreBuf.subarray(4, 4 + n)); coreBuf = coreBuf.subarray(4 + n);
      if (m.type === "response") { coreWait.get(m.id)?.(m); coreWait.delete(m.id); }
    }
  });
  await coreCall({ type: "hello", token: readFileSync(join(dirs.data, "ipc.token"), "utf8").trim(), client: "e2e", protocol: 1 });
}

// -- DevTools pipe --------------------------------------------------------------
let br, cdpId = 1, cdpBuf = ""; const cdpWait = new Map();
function cdp(method, params = {}, sessionId) {
  const id = cdpId++;
  if (br.exitCode !== null) return Promise.reject(new Error("the browser was closed"));
  return new Promise((ok, bad) => { cdpWait.set(id, (m) => (m.error ? bad(new Error(`${method}: ${m.error.message}`)) : ok(m.result))); br.stdio[3].write(JSON.stringify({ id, method, params, sessionId }) + "\0"); });
}
async function worker(expression) {
  const t = await until(async () => (await cdp("Target.getTargets")).targetInfos.find((x) => x.type === "service_worker" && x.url.includes(EXT_ID)), 10000, "extension worker");
  const { sessionId } = await cdp("Target.attachToTarget", { targetId: t.targetId, flatten: true });
  const r = await cdp("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true }, sessionId);
  await cdp("Target.detachFromTarget", { sessionId });
  if (r.exceptionDetails) throw new Error(JSON.stringify(r.exceptionDetails));
  return r.result.value;
}

const cases = [
  { name: "normal", size: 3000000, q: "&rate=1000000" },
  { name: "small-fast", size: 40000, q: "" },
  { name: "large-fast", size: 60000000, q: "" },
  { name: "confirm", size: 3000000, q: "&rate=1000000", confirm: true },
  { name: "confirm-small", size: 40000, q: "", confirm: true },
  { name: "slow-bridge", size: 3000000, q: "&rate=1000000", slow: true },
  { name: "slow-bridge-small", size: 40000, q: "", slow: true },
  { name: "worker-asleep", size: 40000, q: "", stop: true },
  { name: "worker-asleep-slow-bridge", size: 3000000, q: "&rate=1000000", stop: true, slow: true },
  { name: "redirect", size: 40000, q: "", redirect: true },
  { name: "two-clicks", size: 40000, q: "", clicks: 2 },
  { name: "late-bridge", size: 40000, q: "", stop: true, late: true },
];

let srv, coreProc, failed = 0;
try {
  for (const k of KEYS) execFileSync("reg", ["add", k, "/ve", "/d", hostJson, "/f"], { stdio: "ignore" });
  srv = spawn(join(bin, "vdm-testserver.exe"), ["--addr", `127.0.0.1:${port}`], { stdio: "ignore" });
  coreProc = spawn(join(bin, "vdmcore.exe"), [], { env, stdio: "ignore" });
  await coreConnect();
  const s = await coreCall({ type: "get_settings" });
  s.default_dir = dirs.velocity; for (const c of s.categories) c.folder = dirs.velocity;
  mkdirSync(join(dirs.profile, "Default"));
  writeFileSync(join(dirs.profile, "Default", "Preferences"), JSON.stringify({ download: { default_directory: dirs.browser, prompt_for_download: false } }));
  const launch = async () => {
  cdpBuf = ""; const b = br = spawn(browser, [`--user-data-dir=${dirs.profile}`, "--remote-debugging-pipe", "--enable-unsafe-extension-debugging", "--no-first-run", "--no-default-browser-check", "--disable-sync",
    ...(sites.length ? ["--autoplay-policy=no-user-gesture-required", "--mute-audio", "--disable-backgrounding-occluded-windows", "--disable-renderer-backgrounding"] : []), "about:blank"],
    { env, stdio: ["ignore", "ignore", "ignore", "pipe", "pipe"] });
  // Someone closed the browser window: end the run instead of waiting for answers.
  b.on("exit", () => { if (b !== br) return; for (const f of cdpWait.values()) f({ error: { message: "the browser was closed" } }); cdpWait.clear(); });
  br.stdio[3].on("error", () => {});
  br.stdio[4].on("data", (d) => {
    cdpBuf += d; let i;
    while ((i = cdpBuf.indexOf("\0")) >= 0) { const m = JSON.parse(cdpBuf.slice(0, i)); cdpBuf = cdpBuf.slice(i + 1); if (m.id) { cdpWait.get(m.id)?.(m); cdpWait.delete(m.id); } }
  });
  return (await cdp("Browser.getVersion")).product;
  };
  console.log((await launch(), await cdp("Browser.getVersion")).product, "extension", manifest.version);
  await cdp("Extensions.loadUnpacked", { path: dirs.ext });
  await sleep(1500);
  await worker(`(() => { globalThis.__log = []; chrome.downloads.onCreated.addListener(i => __log.push("created " + i.id + " " + i.state));
    chrome.downloads.onChanged.addListener(d => __log.push(JSON.stringify(d))); chrome.downloads.onErased.addListener(i => __log.push("erased " + i));
    const w = console.warn; console.warn = (...a) => { __log.push("WARN " + a.map(String).join(" ")); w(...a); }; })()`);

  for (const c of cases.filter((c) => !only || only.split(",").includes(c.name))) {
    s.browser.confirm_dialog = !!c.confirm; await coreCall({ type: "set_settings", settings: s });
    if (c.slow) writeFileSync(join(work, "slow"), ""); else rmSync(join(work, "slow"), { force: true });
    if (c.late) writeFileSync(join(work, "late"), ""); else rmSync(join(work, "late"), { force: true });
    if (c.stop) {
      const w = (await cdp("Target.getTargets")).targetInfos.find((x) => x.type === "service_worker" && x.url.includes(EXT_ID));
      if (w) await cdp("Target.closeTarget", { targetId: w.targetId });
      await sleep(1000);
    } else await worker("(globalThis.__log ??= []).length = 0");
    const file = `cap-${c.name}.zip`;
    const direct = `/file/${c.size}?seed=7${c.q}&name=${file}`;
    const url = `http://127.0.0.1:${port}${direct}`;
    const link = c.redirect ? `http://127.0.0.1:${port}/redirect/1?to=${encodeURIComponent(direct)}` : url;
    const { targetId } = await cdp("Target.createTarget", { url: "about:blank" });
    const { sessionId } = await cdp("Target.attachToTarget", { targetId, flatten: true });
    await cdp("Runtime.evaluate", { expression: `(() => { const a = document.createElement("a"); a.href = ${JSON.stringify(link)}; document.body.append(a); a.click(); ${c.clicks ? "setTimeout(() => a.click(), 300);" : ""} })()`, userGesture: true }, sessionId);
    const took = await until(async () => c.confirm
      ? (await coreCall({ type: "take_pending_adds" })).some((p) => p.add.url === url)
      : (await coreCall({ type: "list" })).some((d) => d.url === url && d.status === "completed"), c.late ? 40000 : 20000);
    await sleep(c.size > 1e6 ? 4000 : 2000);
    const copies = readdirSync(dirs.browser);
    const left = await worker(`chrome.downloads.search({}).then(l => l.map(i => i.id + " " + i.state + (i.paused ? " paused" : "") + " " + i.filename))`);
    // Past the browser's 15 s limit the browser may keep the file, but then Velocity must not have it too.
    const ok = c.late ? !!took !== copies.length > 0 : took && !copies.length && !left.length;
    if (!ok) failed++;
    console.log(`${ok ? "ok    " : "FAILED"} ${c.name}: Velocity ${took ? "took it" : "did not take it"}; browser files [${copies}]; browser list [${left}]`);
    if (!ok || process.argv.includes("--log")) console.log("   " + (await worker("globalThis.__log ?? []")).join("\n   "));
    for (const f of copies) rmSync(join(dirs.browser, f), { force: true });
    await cdp("Target.closeTarget", { targetId }).catch(() => {});
  }
  // The bridge answers normally again.
  for (const f of ["slow", "late"]) rmSync(join(work, f), { force: true });

  // -- the other browser features ------------------------------------------------
  const base = `http://127.0.0.1:${port}`;
  const check = (name, ok, detail = "") => { if (!ok) failed++; console.log(`${ok ? "ok    " : "FAILED"} ${name}${ok ? "" : ": " + detail}`); };
  const wants = (n) => !only || only.split(",").includes(n);
  const page = async (url) => {
    const { targetId } = await cdp("Target.createTarget", { url });
    const { sessionId } = await cdp("Target.attachToTarget", { targetId, flatten: true });
    const run = async (expression) => (await cdp("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true, userGesture: true }, sessionId)).result.value;
    // Not the empty page a new tab starts with: a link clicked there would be lost.
    await until(() => run("location.href !== 'about:blank' && document.readyState === 'complete'"), 10000, "page " + url);
    return { targetId, sessionId, run, close: () => cdp("Target.closeTarget", { targetId }).catch(() => {}) };
  };
  // New settings reach the extension at once with a new worker.
  const restartWorker = async () => {
    const w = (await cdp("Target.getTargets")).targetInfos.find((x) => x.type === "service_worker" && x.url.includes(EXT_ID));
    if (w) await cdp("Target.closeTarget", { targetId: w.targetId });
    await sleep(1000);
  };
  const click = (p, link) => p.run(`(() => { const a = document.createElement("a"); a.href = ${JSON.stringify(link)}; document.body.append(a); a.click(); })()`);
  s.browser.confirm_dialog = false; await coreCall({ type: "set_settings", settings: s });
  await restartWorker();

  if (wants("refresh")) {
    // An expired address: the next download of that file in the browser continues it.
    const old = await coreCall({ type: "add", url: `${base}/expiring/40000?seed=3&name=again.zip&exp=1`, file_name: "again.zip", dest_dir: dirs.velocity, start: true });
    const id = old.id ?? old.download?.id;
    const state = async () => (await coreCall({ type: "list" })).find((d) => d.id === id);
    await until(async () => (await state())?.status === "failed", 10000, "expired download fails");
    await coreCall({ type: "capture_refresh", download_id: id });
    const before = (await coreCall({ type: "list" })).length;
    const p = await page(`${base}/hls/page`);
    await click(p, `${base}/expiring/40000?seed=3&name=again.zip&exp=99999999999`);
    const done = await until(async () => (await state())?.status === "completed", 15000);
    check("refresh: the waiting download got the new address", done && (await coreCall({ type: "list" })).length === before, JSON.stringify([(await state())?.error, (await coreCall({ type: "list" })).length - before, readdirSync(dirs.browser), await worker(`chrome.downloads.search({}).then((l) => l.map((i) => i.state + " " + i.url))`)]));
    await p.close();
  }

  if (wants("video")) {
    // A quality picked in the page's panel: Velocity's window asks first, "Download all" does not.
    s.browser.confirm_dialog = true; await coreCall({ type: "set_settings", settings: s });
    await restartWorker();
    const url = `${base}/hls/media.m3u8?segs=4&size=9000&seed=5`;
    const p = await page(`${base}/hls/page`);
    const tab = await until(() => worker(`chrome.tabs.query({}).then((l) => Math.max(...l.map((t) => t.id)))`), 5000, "tab");
    const say = (m) => worker(`chrome.scripting.executeScript({ target: { tabId: ${tab} }, args: [${JSON.stringify(m)}], func: (m) => chrome.runtime.sendMessage(m) }).then((r) => r[0].result)`);
    const seen = await until(async () => { await p.run(`fetch(${JSON.stringify(url)}).then((r) => r.text())`); return (await say({ type: "media-list" }))?.result?.find((m) => m.url === url); }, 8000);
    check("video: the stream is offered", !!seen, "not seen");
    if (seen) {
      const pick = { type: "media-download", id: seen.id, selection: { container: "ts" } };
      const listed = async () => (await coreCall({ type: "list" })).filter((d) => d.url === url).length;
      const r = await say(pick);
      const waiting = (await coreCall({ type: "take_pending_adds" })).filter((x) => x.add.url === url);
      check("video: the download window is asked for", r?.result?.awaiting_confirmation === true && waiting.length === 1 && waiting[0].add.media?.container === "ts" && !(await listed()), JSON.stringify([r, waiting]));
      const d = await say({ ...pick, direct: true });
      check("video: several at once start directly", d?.ok && (await listed()) === 1 && !(await coreCall({ type: "take_pending_adds" })).length, JSON.stringify(d));
    }
    s.browser.confirm_dialog = false; await coreCall({ type: "set_settings", settings: s });
    await restartWorker();
    await p.close();
  }

  /** What the video panel of the page says after a click on it (it lives in a closed shadow root). */
  const panelRows = async (p, streams) => {
    await cdp("Target.activateTarget", { targetId: p.targetId });
    const inPanel = async () => {
      const { root } = await cdp("DOM.getDocument", { depth: -1, pierce: true }, p.sessionId);
      const find = (n) => (n.nodeName === "VELOCITY-DM-PANEL" ? n : [...(n.children ?? []), ...(n.shadowRoots ?? [])].map(find).find(Boolean));
      const host = find(root); if (!host) return undefined;
      const cls = (n) => { const i = (n.attributes ?? []).indexOf("class"); return i < 0 ? "" : n.attributes[i + 1]; };
      const text = (n) => n.nodeValue || (n.children ?? []).map(text).filter(Boolean).join(" ");
      const all = (n) => [n, ...[...(n.children ?? []), ...(n.shadowRoots ?? [])].flatMap(all)];
      const nodes = all(host);
      return { main: nodes.find((n) => cls(n) === "main"), rows: nodes.filter((n) => /^(item|msg.*)$/.test(cls(n))).map(text) };
    };
    const panel = await until(async () => { await p.run(`Promise.all(${JSON.stringify([streams].flat())}.map((u) => fetch(u).then((r) => r.text()))).then(() => 1)`); await sleep(300); return (await inPanel())?.main ? inPanel() : undefined; }, 10000, "video panel");
    const { model } = await cdp("DOM.getBoxModel", { backendNodeId: panel.main.backendNodeId }, p.sessionId);
    const [x, y] = [(model.content[0] + model.content[2]) / 2, (model.content[1] + model.content[5]) / 2];
    for (const type of ["mousePressed", "mouseReleased"]) await cdp("Input.dispatchMouseEvent", { type, x, y, button: "left", clickCount: 1 }, p.sessionId);
    await sleep(500);
    return until(async () => { const r = (await inPanel())?.rows; return r?.length && !r.some((x) => x.endsWith("\u2026")) ? r : undefined; }, 15000);
  };

  if (wants("selection")) {
    const p = await page(`${base}/hls/page`);
    await p.run(`document.body.innerHTML = '<p id=x>one <a href="/file/2048?name=a.zip">a</a> <a href="/file/5000?name=b.zip">b</a> <a href="/file/70/c.zip">c</a></p>'`);
    const select = `(() => { const r = document.createRange(); r.selectNodeContents(document.getElementById("x")); getSelection().removeAllRanges(); getSelection().addRange(r); })()`;
    const mouse = async (x, y) => { for (const type of ["mousePressed", "mouseReleased"]) await cdp("Input.dispatchMouseEvent", { type, x, y, button: "left", clickCount: 1 }, p.sessionId); };
    const key = () => cdp("Input.dispatchKeyEvent", { type: "keyUp", key: "Shift" }, p.sessionId);
    await cdp("Target.activateTarget", { targetId: p.targetId });
    await p.run(select); await key();
    const box = await until(() => p.run(`(() => { const r = document.querySelector("velocity-dm-selection")?.getBoundingClientRect(); return r && r.width ? { x: r.left + 40, y: r.top + r.height / 2 } : null; })()`), 5000);
    check("selection: button appears for several links", !!box, "no button");
    if (box) {
      await mouse(box.x, box.y);
      const t = await until(async () => (await cdp("Target.getTargets")).targetInfos.find((x) => x.url.includes("picker.html")), 8000);
      check("selection: the button opens the list", !!t, "no list page");
      if (t) {
        const { sessionId } = await cdp("Target.attachToTarget", { targetId: t.targetId, flatten: true });
        const run = async (expression) => (await cdp("Runtime.evaluate", { expression, returnByValue: true }, sessionId)).result.value;
        const rows = `[...document.querySelectorAll("#rows tr")].map((r) => r.cells[1].textContent.replace(/.*\\//, "") + "|" + r.cells[4].textContent)`;
        await until(async () => (await run(rows))?.length === 3, 5000);
        await run(`document.getElementById("checkSizes").click()`);
        const got = await until(async () => { const r = await run(rows); return r.every((x) => /\|./.test(x) && !x.endsWith("…")) ? r : undefined; }, 8000);
        check("selection: sizes are shown", got?.includes("2048?name=a.zip|2.0 KB") && got.includes("5000?name=b.zip|4.9 KB"), JSON.stringify(got ?? (await run(rows))));
        await cdp("Target.closeTarget", { targetId: t.targetId });
      }
    }
    // Turned off in Velocity: no button.
    s.browser.selection_button = false; await coreCall({ type: "set_settings", settings: s });
    await restartWorker();
    await click(p, `${base}/file/10?name=wake.zip`); await sleep(2500);
    await p.run(select); await key(); await sleep(500);
    check("selection: no button when turned off", !(await p.run(`!!document.querySelector("velocity-dm-selection")`)), "button shown");
    s.browser.selection_button = true; await coreCall({ type: "set_settings", settings: s });
    await p.close();
  }

  if (wants("proxy")) {
    // Another extension sends the browser through a proxy (the test server, which answers for any name).
    const vpn = join(work, "vpn"); mkdirSync(vpn);
    writeFileSync(join(vpn, "manifest.json"), JSON.stringify({ manifest_version: 3, name: "Test VPN", version: "1", permissions: ["proxy"], background: { service_worker: "b.js" } }));
    writeFileSync(join(vpn, "b.js"), `chrome.proxy.settings.set({ value: { mode: "fixed_servers", rules: { singleProxy: { scheme: "http", host: "127.0.0.1", port: ${port} } } }, scope: "regular" });`);
    await cdp("Extensions.loadUnpacked", { path: vpn }); await sleep(1500);
    s.browser.use_browser_proxy = true; await coreCall({ type: "set_settings", settings: s });
    await restartWorker();
    const url = "http://files.invalid/file/40000?seed=8&name=vpn.zip";
    const p = await page(`${base}/hls/page`);
    await click(p, url);
    const d = await until(async () => (await coreCall({ type: "list" })).find((x) => x.url === url && x.status === "completed"), 15000);
    check("proxy: downloaded through the other extension's proxy", !!d, JSON.stringify((await coreCall({ type: "list" })).find((x) => x.url === url)));
    await p.close();
  }

  if (wants("update")) {
    // After an update the browser may run the old background script beside the new panel.
    const install = (change) => { for (const f of ["background.js", "manifest.json"]) writeFileSync(join(dirs.ext, f), change(readFileSync(join(root, "extension", "dist", "chromium", f), "utf8").replaceAll(NAME, TEST_NAME))); };
    const running = () => worker("chrome.runtime.getManifest().version").catch(() => "");
    // Like for everyone who loads the extension from Velocity's folder: Chrome turns it off at a reload otherwise.
    const settings = await page("chrome://extensions/");
    await settings.run("chrome.developerPrivate.updateProfileConfiguration({ inDeveloperMode: true })");
    await settings.close();
    install((t) => t.replaceAll('"media-best"', '"not-known"').replace(/"version": "[^"]+"/, '"version": "0.0.1"'));
    await cdp("Extensions.loadUnpacked", { path: dirs.ext });
    await sleep(1500);
    const p = await page(`${base}/hls/page`); // wakes the worker
    check("update: the old background script runs", await until(async () => (await running()) === "0.0.1", 10000), await running());
    const rows = await panelRows(p, [`${base}/hls/media.m3u8?segs=6&size=9000&seed=5`, `${base}/hls/master.m3u8?segs=6&size=9000&seed=5`]);
    check("update: qualities with title, quality and type, also from an older background script",
      rows?.some((r) => /1\. Stream test page 1080p HD · MP4 · /.test(r)) && rows.some((r) => /360p · MP4/.test(r)) && !rows.some((r) => /m3u8|did not/.test(r)), JSON.stringify(rows));
    install((t) => t);
    await restartWorker();
    await page(`${base}/hls/page`); // wakes the worker
    check("update: the extension loads its new files by itself", await until(async () => (await running()) === manifest.version, 25000), await running());
    const q = await page(`${base}/hls/page`);
    const now = await panelRows(q, `${base}/hls/master.m3u8?segs=6&size=9000&seed=5`);
    check("update: the panel works after that", now?.some((r) => /1080p HD · MP4/.test(r)), JSON.stringify(now));
    if (process.argv.includes("--log")) console.log(rows, now);
    await p.close(); await q.close();
  }

  if (sites.length) {
    s.media.ytdlp_path = join(root, "third_party", "yt-dlp", "yt-dlp.exe"); s.browser.confirm_dialog = false; await coreCall({ type: "set_settings", settings: s });
    await restartWorker();
    await page(`${base}/hls/page`); // wakes the worker
    const height = arg("--quality", "360");
    const probe = (args) => new Promise((ok) => { const p = spawn(args[0], args.slice(1), { stdio: ["ignore", "pipe", "pipe"] }); let out = "", err = "";
      p.stdout.on("data", (d) => (out += d)); p.stderr.on("data", (d) => (err += d)); p.on("close", (code) => ok({ code, out, err })); });
    // An article with someone else's player in a frame.
    const article = createServer((q, r) => { r.setHeader("content-type", "text/html"); const u = new URL(q.url, "http://x").searchParams.get("u") ?? "";
      r.end(`<!doctype html><title>An article</title><h1>Article</h1><iframe width="800" height="450" allow="autoplay; encrypted-media" src="${u.replaceAll("&", "&amp;").replaceAll('"', "")}"></iframe>`); });
    await new Promise((ok) => article.listen(0, "127.0.0.1", ok)); article.unref();
    /** Opens the page in its own window, plays its video (also in frames), and downloads what the panel offers. */
    const visit = async (site) => {
      const url = site.startsWith("embed:") ? `http://127.0.0.1:${article.address().port}/?u=${encodeURIComponent(site.slice(6))}` : site;
      const lines = []; let bad = "";
      const tabId = await worker(`chrome.windows.create({ url: ${JSON.stringify(url)}, width: 1100, height: 800 }).then((w) => w.tabs[0].id)`);
      const inTab = (func, args = [], all = false) => worker(`chrome.scripting.executeScript({ target: { tabId: ${tabId}, allFrames: ${all} }, args: ${JSON.stringify(args)}, func: ${func} }).then((r) => r.map((x) => x.result)).catch((e) => ["ERROR " + e.message])`);
      const say = async (m) => (await inTab("(m) => chrome.runtime.sendMessage(m)", [m]))[0];
      // The page may have changed its address since it was opened.
      const attach = async () => {
        const at = await worker(`chrome.tabs.get(${tabId}).then((t) => t.url)`);
        const target = (await cdp("Target.getTargets")).targetInfos.find((x) => x.type === "page" && x.url === at);
        if (!target) throw new Error("page not found: " + at);
        return { targetId: target.targetId, sessionId: (await cdp("Target.attachToTarget", { targetId: target.targetId, flatten: true })).sessionId };
      };
      let tries = 0;
      try {
        const list = await until(async () => {
          // Many players load nothing before someone presses play: click the middle of the player.
          if (++tries % 4 === 0) {
            const at = (await inTab(`() => { const r = [...document.querySelectorAll("video, iframe")].map((x) => x.getBoundingClientRect()).filter((r) => r.width >= 300 && r.height >= 150 && r.top < innerHeight && r.bottom > 0).sort((a, b) => b.width * b.height - a.width * a.height)[0]; return r && [r.x + r.width / 2, r.y + r.height / 2]; }`))[0];
            if (Array.isArray(at)) { const { sessionId } = await attach();
              for (const type of ["mousePressed", "mouseReleased"]) await cdp("Input.dispatchMouseEvent", { type, x: at[0], y: at[1], button: "left", clickCount: 1 }, sessionId); }
          }
          await inTab(`() => { document.querySelector('iframe[src*="youtube"], iframe[src*="vimeo"], iframe[src*="dailymotion"]')?.scrollIntoView();
            for (const v of document.querySelectorAll("video")) { v.muted = true; v.play().catch(() => {}); }
            for (const b of document.querySelectorAll("button, [role=button]")) if (/^(accept|agree|allow all|reject|continue without|play\\b.*|watch now)/i.test((b.getAttribute("aria-label") || b.title || b.innerText || "").trim())) { b.click(); break; } }`, [], true);
          await sleep(1200);
          const l = (await say({ type: "media-list" }))?.result ?? [];
          return l.length ? l : undefined;
        }, 25000);
        if (!list) {
          if (process.argv.includes("--log")) lines.push(JSON.stringify(await inTab(`() => [location.href.slice(0, 120), document.title, innerWidth, [...document.querySelectorAll("video")].map((v) => [v.currentSrc.slice(0, 100), v.readyState, v.getBoundingClientRect().width]), (document.body?.innerText ?? "").slice(0, 300)]`, [], true)));
          throw new Error("nothing offered");
        }
        await sleep(2500); // the streams a player loads after the page
        // Some pages move to another address first (a translated page).
        const now = await until(async () => { const l = (await say({ type: "media-list" }))?.result; return l?.length ? l : undefined; }, 15000, "media after the page moved");
        lines.push("seen: " + now.map((x) => x.kind + (x.frameId ? "(frame)" : "")).join(", "));
        if (process.argv.includes("--log")) for (const x of now) lines.push(`  ${x.kind} ${x.contentType ?? ""} ${x.size ?? ""} ${x.url.slice(0, 260)} sent ${JSON.stringify(x.sent ?? {})}`);
        const seconds = (await inTab(`() => Math.max(0, ...[...document.querySelectorAll("video")].map((v) => (Number.isFinite(v.duration) ? v.duration : 0)))`))[0] || now.find((x) => x.seconds)?.seconds;
        const t0 = Date.now(); const shown = (await inTab(`() => { const v = [...document.querySelectorAll("video")].sort((a, b) => b.clientWidth - a.clientWidth)[0];
          return { src: v?.currentSrc || undefined, width: v?.videoWidth, height: v?.videoHeight, title: document.querySelector('meta[property="og:title"]')?.content || document.title }; }`))[0];
        const menu = await say({ type: "media-best", seconds: seconds || undefined, ...shown }); const ms = Date.now() - t0;
        const rows = menu?.result?.entries ?? [];
        if (process.argv.includes("--panel")) {
          const { targetId, sessionId } = await attach();
          lines.push(...((await panelRows({ targetId, sessionId, run: async () => 1 }, []).catch((e) => [e.message])) ?? ["no rows"]).map((r) => "  panel: " + r));
        }
        lines.push(`menu after ${ms} ms from ${rows[0]?.kind}: ` + (rows.map((r) => `${r.label} ${r.detail ?? ""}`.trim()).join(" | ") || JSON.stringify(menu)));
        const pick = rows.find((r) => r.label.startsWith(height + "p")) ?? rows.filter((r) => /^\d+p/.test(r.label)).at(-1) ?? rows[0];
        if (!pick) throw new Error(menu?.error ?? menu?.result?.message ?? "no qualities");
        const t1 = Date.now(); const before = new Set((await coreCall({ type: "list" })).map((x) => x.id));
        if (process.argv.includes("--log")) lines.push("  before: " + [...before].join(","));
        const added = await say({ type: "media-download", id: pick.id, selection: pick.selection, named: pick.named, title: shown.title });
        const newId = added?.result?.id ;
        const from = now.find((x) => x.id === pick.id)?.url;
        if (process.argv.includes("--log")) lines.push("  added: " + JSON.stringify(added).slice(0, 300));
        if (!added?.ok) throw new Error("not added: " + added?.error);
        if (process.argv.includes("--log")) for (let i = 0; i < 60 && newId; i++) { const x = (await coreCall({ type: "list" })).find((y) => y.id === newId); lines.push(`  ${Date.now() - t1} ms ${x?.status} ${x?.downloaded} connections ${x?.connections}`); if (x?.status === "completed") break; await sleep(700); }
        const d = await until(async () => (await coreCall({ type: "list" })).find((x) => (newId ? x.id === newId : !before.has(x.id) && x.url === from) && ["completed", "failed"].includes(x.status)), 150000);
        if (d?.status !== "completed") throw new Error("not downloaded: " + JSON.stringify(d?.error ?? d?.status ?? "timeout"));
        const q = JSON.parse((await probe(["ffprobe", "-v", "error", "-show_entries", "stream=codec_type,codec_name,height:format=duration", "-of", "json", d.final_path])).out);
        const kinds = q.streams.map((x) => x.codec_name + (x.height ? " " + x.height : "")).join(" + ");
        lines.push(`${pick.label} in ${Math.round((Date.now() - t1) / 1000)} s: ${d.file_name}, ${(statSync(d.final_path).size / 1e6).toFixed(1)} MB, ${Math.round(q.format.duration)} s, ${kinds}`);
        const broken = (await probe(["ffmpeg", "-v", "error", "-xerror", "-i", d.final_path, "-map", "0", "-fps_mode", "passthrough", "-f", "null", "-"])).err.slice(0, 200);
        if (broken) bad = "damaged: " + broken;
        else if (!q.streams.some((x) => x.codec_type === "video")) bad = "no picture";
        else if (seconds && Math.abs(seconds - q.format.duration) > Math.max(3, seconds * 0.03)) bad = `the page's video is ${Math.round(seconds)} s long`;
        else if (d.note) bad = d.note;
        else if (!q.streams.some((x) => x.codec_type === "audio")) lines.push("(no sound)");
      } catch (e) { bad = e.message; }
      if (process.argv.includes("--log")) lines.push("  core: " + readFileSync(join(dirs.data, "logs", "core.log"), "utf8").trim().split("\n").slice(-8).join("\n         core: "));
      check(`sites: ${site}`, !bad, bad); for (const l of lines) console.log("       " + l);
      await worker(`chrome.tabs.remove(${tabId})`).catch(() => {});
    };
    const todo = [...sites]; await Promise.all(Array.from({ length: Number(arg("--parallel", "4")) }, async () => { for (let u; (u = todo.shift()); ) await visit(u); }));
  }
} catch (e) { failed++; console.log("ERROR", e.message); }
finally {
  if (br) { await Promise.race([cdp("Browser.close").catch(() => {}), sleep(3000)]); await sleep(1000); br.kill(); }
  if (core) await Promise.race([coreCall({ type: "shutdown" }).catch(() => {}), sleep(2000)]);
  coreProc?.kill(); srv?.kill();
  for (const k of KEYS) try { execFileSync("reg", ["delete", k, "/f"], { stdio: "ignore" }); } catch { /* not there */ }
  await sleep(500); try { rmSync(work, { recursive: true, force: true, maxRetries: 5, retryDelay: 300 }); } catch { console.log("left:", work); }
}
console.log(failed ? `FAILED (${failed})` : "PASS"); process.exit(failed ? 1 : 0);
