// Turns the extension's translations into the browsers' _locales format and
// checks them against English (used by build.mjs and the tests).
import { EN } from "./i18n.ts";

/** Browser locale folder names (Chrome and Firefox use underscores). */
export const LOCALES = ["ar", "de", "es", "fr", "pt_BR", "ru", "zh_CN"] as const;

type Messages = Record<string, { message: string; placeholders?: Record<string, { content: string }> }>;

const holes = (s: string) => [...new Set(s.match(/\$\d/g) ?? [])].sort();

/** $1 becomes the named placeholder $P1$ (the documented form in both browsers). */
export function toBrowserMessages(map: Record<string, string>): Messages {
  const out: Messages = {};
  for (const [key, text] of Object.entries(map)) {
    const h = holes(text);
    out[key] = { message: text.replace(/\$(\d)/g, "$$P$1$$") };
    if (h.length) out[key].placeholders = Object.fromEntries(h.map((x) => [`p${x.slice(1)}`, { content: x }]));
  }
  return out;
}

/** Problems with one translation: missing or extra keys, different placeholders. */
export function checkLocale(map: Record<string, string>): string[] {
  const errors: string[] = [];
  for (const [key, en] of Object.entries(EN)) {
    const t = map[key];
    if (typeof t !== "string" || !t.trim()) errors.push(`missing ${key}`);
    else if (holes(t).join() !== holes(en).join()) errors.push(`${key}: placeholders ${holes(t)} vs ${holes(en)}`);
  }
  for (const key of Object.keys(map)) if (!(key in EN)) errors.push(`unknown key ${key}`);
  return errors;
}
