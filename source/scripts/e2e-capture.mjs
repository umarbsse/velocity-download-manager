// Real-browser capture test: does the browser keep its own copy of a file that
// Velocity took? Drives Chrome or Edge through the DevTools pipe with a
// throwaway profile, an isolated vdmcore and vdm-testserver.
//
//   node scripts/e2e-capture.mjs [--browser <exe>] [--only <case,case>] [--port <n>] [--log]
//   node scripts/e2e-capture.mjs --sites <address> [<address> ...] [--quality 360]
//     real video pages (network): time until the qualities show, then the whole
//     video is downloaded and checked with ffprobe (length, picture and sound)
//
// The bridge is registered under a test name (com.velocity_dm.nmhost_e2e<port>) used
// by a changed copy of the extension, so an installed Velocity keeps its own.
import { spawn, execFileSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { connect } from "node:net";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { randomUUID } from "node:crypto";

const root = dirname(dirname(fileURLToPath(import.meta.url)));
const bin = join(root, "target", "debug");
const arg = (n, d) => { const i = process.argv.indexOf(n); return i > 0 ? process.argv[i + 1] : d; };
const browser = arg("--browser", "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe");
const sites = process.argv.includes("--sites") ? process.argv.slice(process.argv.indexOf("--sites") + 1).filter((a) => a.startsWith("http")) : [];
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

cpSync(join(root, "extension", "dist", "chromium"), dirs.ext, { recursive: true });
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
  br = spawn(browser, [`--user-data-dir=${dirs.profile}`, "--remote-debugging-pipe", "--enable-unsafe-extension-debugging", "--no-first-run", "--no-default-browser-check", "--disable-sync", "about:blank"],
    { env, stdio: ["ignore", "ignore", "ignore", "pipe", "pipe"] });
  // Someone closed the browser window: end the run instead of waiting for answers.
  br.on("exit", () => { for (const f of cdpWait.values()) f({ error: { message: "the browser was closed" } }); cdpWait.clear(); });
  br.stdio[3].on("error", () => {});
  br.stdio[4].on("data", (d) => {
    cdpBuf += d; let i;
    while ((i = cdpBuf.indexOf("\0")) >= 0) { const m = JSON.parse(cdpBuf.slice(0, i)); cdpBuf = cdpBuf.slice(i + 1); if (m.id) { cdpWait.get(m.id)?.(m); cdpWait.delete(m.id); } }
  });
  console.log((await cdp("Browser.getVersion")).product, "extension", manifest.version);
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
    await until(() => run("document.readyState === 'complete'"), 10000, "page " + url);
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
    check("refresh: the waiting download got the new address", done && (await coreCall({ type: "list" })).length === before, JSON.stringify(await state()));
    await p.close();
  }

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

  if (sites.length) {
    s.media.ytdlp_path = join(root, "third_party", "yt-dlp", "yt-dlp.exe"); await coreCall({ type: "set_settings", settings: s });
    await restartWorker();
    const height = arg("--quality", "360");
    for (const url of sites) {
      const p = await page(url);
      await cdp("Target.activateTarget", { targetId: p.targetId });
      const shown = await until(() => p.run(`!!document.querySelector("velocity-dm-panel")`), 25000);
      check(`sites: panel on ${url}`, shown, "no panel");
      // What the panel sends when it is clicked, from the extension's own content script.
      const say = (m) => worker(`(async () => { const [tab] = await chrome.tabs.query({ active: true, lastFocusedWindow: true });
        const [r] = await chrome.scripting.executeScript({ target: { tabId: tab.id }, args: [${JSON.stringify(m)}], func: (m) => chrome.runtime.sendMessage(m) }); return r.result; })()`);
      const list = (await say({ type: "media-list" }))?.result ?? [];
      console.log("       offered:", list.map((x) => x.kind + (x.kind === "file" ? " " + x.url.slice(0, 90) : "")).join(", "));
      const item = list.find((x) => x.kind === "page"); if (!item) { check("sites: page video", false, "none"); continue; }
      const t0 = Date.now(); const menu = await say({ type: "media-menu", id: item.id }); const ms = Date.now() - t0;
      const rows = menu?.result?.entries ?? [];
      check(`sites: ${rows.length} qualities after ${ms} ms`, rows.length > 1 && ms < 3000, JSON.stringify(menu).slice(0, 300));
      console.log("       " + rows.map((r) => `${r.label} ${r.detail ?? ""}`).join(" | "));
      const pick = rows.find((r) => r.label.startsWith(height + "p")) ?? rows[0]; if (!pick) continue;
      const t1 = Date.now(); const added = await say({ type: "media-download", id: item.id, selection: pick.selection });
      check(`sites: ${pick.label} added after ${Date.now() - t1} ms`, added?.ok, JSON.stringify(added).slice(0, 300)); if (!added?.ok) continue;
      const d = await until(async () => (await coreCall({ type: "list" })).find((x) => x.id === added.result.id && ["completed", "failed"].includes(x.status)), 240000);
      check(`sites: downloaded in ${Math.round((Date.now() - t1) / 1000)} s`, d?.status === "completed", JSON.stringify(d ?? {}).slice(0, 500));
      if (d?.status === "completed") {
        const q = JSON.parse(execFileSync("ffprobe", ["-v", "error", "-show_entries", "stream=codec_type,codec_name,height,duration:format=duration", "-of", "json", d.final_path], { encoding: "utf8" }));
        let errors = "";
        try { execFileSync("ffmpeg", ["-v", "error", "-xerror", "-i", d.final_path, "-map", "0", "-f", "null", "-"], { stdio: ["ignore", "ignore", "pipe"] }); } catch (e) { errors = String(e.stderr).slice(0, 200) || e.message; }
        check(`sites: ${d.file_name} ${statSync(d.final_path).size} bytes, ${q.format.duration} s, ${q.streams.map((x) => x.codec_name + (x.height ? " " + x.height : "")).join(" + ")}`,
          ["video", "audio"].every((k) => q.streams.some((x) => x.codec_type === k)) && !errors && !d.note, errors || d.note || "a track is missing");
      }
      await p.close();
    }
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
