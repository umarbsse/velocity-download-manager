import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { EN, fill, t } from "../src/i18n.ts";
import { LOCALES, checkLocale, toBrowserMessages } from "../src/locales.ts";

test("every translation has every English message with the same placeholders", () => {
  assert.deepEqual(readdirSync("locales").map((f) => f.replace(".json", "")).sort(), [...LOCALES].sort());
  for (const lang of LOCALES) {
    const map = JSON.parse(readFileSync(`locales/${lang}.json`, "utf8"));
    assert.deepEqual(checkLocale(map), [], lang);
  }
});

test("messages are converted to named placeholders", () => {
  const m = toBrowserMessages({ a: "$1 sent; $2 not accepted ($3).", b: "plain" });
  assert.equal(m.a!.message, "$P1$ sent; $P2$ not accepted ($P3$).");
  assert.deepEqual(m.a!.placeholders, { p1: { content: "$1" }, p2: { content: "$2" }, p3: { content: "$3" } });
  assert.equal(m.b!.placeholders, undefined);
});

test("outside a browser the English text is used", () => {
  assert.equal(t("pickerDownloadMany", 3), "Download 3 files");
  assert.equal(fill("$2 / $1", ["a", "b"]), "b / a");
  assert.equal(t("menuLink"), EN.menuLink);
});

test("every message key used in the source exists", () => {
  for (const f of readdirSync("src").filter((n) => n.endsWith(".ts"))) {
    const src = readFileSync(`src/${f}`, "utf8");
    for (const m of src.matchAll(/\bt\("([A-Za-z0-9_]+)"/g)) assert.ok(m[1]! in EN, `${f}: ${m[1]}`);
  }
  for (const f of readdirSync("static").filter((n) => n.endsWith(".html"))) {
    const html = readFileSync(`static/${f}`, "utf8");
    for (const m of html.matchAll(/data-i18n(?:-[a-z-]+)?="([^"]+)"/g)) assert.ok(m[1]! in EN, `${f}: ${m[1]}`);
  }
});
