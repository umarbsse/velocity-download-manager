// Builds dist/chromium and dist/firefox from src/, static/ and icons/.
import { build } from "esbuild";
import { cpSync, mkdirSync, rmSync, writeFileSync, readFileSync } from "node:fs";
import { buildManifest } from "./src/manifest.ts";
import { EN } from "./src/i18n.ts";
import { LOCALES, checkLocale, toBrowserMessages } from "./src/locales.ts";

const pkg = JSON.parse(readFileSync(new URL("./package.json", import.meta.url), "utf8"));

for (const target of ["chromium", "firefox"]) {
  const out = `dist/${target}`;
  rmSync(out, { recursive: true, force: true });
  mkdirSync(out, { recursive: true });
  const common = {
    outdir: out,
    bundle: true,
    target: target === "chromium" ? "chrome116" : "firefox128",
    minify: true,
    sourcemap: false,
    legalComments: "none",
  };
  // Background, popup and picker are ES modules.
  await build({ ...common, entryPoints: ["src/background.ts", "src/popup.ts", "src/picker.ts"], format: "esm" });
  // Content scripts cannot be modules.
  await build({ ...common, entryPoints: ["src/content.ts"], format: "iife" });
  cpSync("static", out, { recursive: true });
  cpSync("icons", `${out}/icons`, { recursive: true });
  // _locales/<lang>/messages.json: English from src/i18n.ts, others from locales/.
  for (const lang of ["en", ...LOCALES]) {
    const map = lang === "en" ? EN : JSON.parse(readFileSync(`locales/${lang}.json`, "utf8"));
    const errors = checkLocale(map);
    if (errors.length) throw new Error(`locales/${lang}.json: ${errors.join("; ")}`);
    mkdirSync(`${out}/_locales/${lang}`, { recursive: true });
    writeFileSync(`${out}/_locales/${lang}/messages.json`, JSON.stringify(toBrowserMessages(map), null, 1));
  }
  writeFileSync(`${out}/manifest.json`, JSON.stringify(buildManifest(target, pkg.version), null, 2));
  console.log(`built ${out}`);
}
