// "Download all links" picker page.
import { localizePage, t } from "./i18n.ts";

import { formatBytes } from "./media.ts";
import { looksLikeFile, readSizes } from "./sizes.ts";
import { extensionCounts, filterLinks, urlExt, type PageLink } from "./logic.ts";

interface PickData {
  links: PageLink[];
  pageUrl?: string;
  title?: string;
  selectionOnly: boolean;
}

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
localizePage(document);
const key = new URLSearchParams(location.search).get("key") ?? "";
const selected = new Set<string>();
const activeExts = new Set<string>();
let data: PickData = { links: [], selectionOnly: false };
/** Asked already: the size, undefined = the server does not say, null = no answer yet. */
const sizes = new Map<string, number | undefined | null>();
const sizeCells = new Map<string, HTMLElement>();
const sizeText = (url: string) => {
  const s = sizes.get(url);
  return s === null ? "…" : s !== undefined ? formatBytes(s) || "0 B" : sizes.has(url) ? "–" : "";
};

function askSizes(links: PageLink[]): void {
  const urls = links.map((l) => l.url).filter((u) => !sizes.has(u) && /^https?:/i.test(u));
  for (const u of urls) {
    sizes.set(u, null);
    sizeCells.get(u)?.replaceChildren(sizeText(u));
  }
  void readSizes(urls, (url, size) => {
    sizes.set(url, size);
    sizeCells.get(url)?.replaceChildren(sizeText(url));
    if (selected.has(url)) updateButton();
  });
}

function render(): void {
  const shown = filterLinks(data.links, $<HTMLInputElement>("filter").value, activeExts);
  const tbody = $("rows");
  sizeCells.clear();
  tbody.replaceChildren(
    ...shown.map((l) => {
      const tr = document.createElement("tr");
      const cb = document.createElement("input");
      cb.type = "checkbox";
      cb.checked = selected.has(l.url);
      cb.setAttribute("aria-label", t("pickerSelectUrl", l.url));
      cb.addEventListener("change", () => {
        if (cb.checked) selected.add(l.url);
        else selected.delete(l.url);
        updateButton();
      });
      const cells = [cb, l.url, l.text || (l.kind === "image" ? "(image)" : ""), urlExt(l.url).toUpperCase(), sizeText(l.url)];
      for (const [i, c] of cells.entries()) {
        const td = document.createElement("td");
        if (i === 1) td.className = "url";
        if (i === 4) {
          td.className = "size";
          sizeCells.set(l.url, td);
        }
        if (typeof c === "string") td.textContent = c;
        else td.append(c);
        tr.append(td);
      }
      return tr;
    }),
  );
  updateButton();
}

function updateButton(): void {
  const b = $<HTMLButtonElement>("download");
  b.disabled = selected.size === 0;
  const total = [...selected].reduce((n, u) => n + (sizes.get(u) ?? 0), 0);
  $("total").textContent = total ? t("pickerTotal", formatBytes(total)) : "";
  b.textContent = selected.size === 1 ? t("pickerDownloadOne") : t("pickerDownloadMany", selected.size);
}

function renderChips(): void {
  const chips = $("chips");
  chips.replaceChildren(
    ...extensionCounts(data.links)
      .slice(0, 24)
      .map(([ext, n]) => {
        const b = document.createElement("button");
        b.className = "chip";
        b.textContent = `${ext.toUpperCase()} (${n})`;
        b.setAttribute("aria-pressed", "false");
        b.addEventListener("click", () => {
          if (activeExts.has(ext)) activeExts.delete(ext);
          else activeExts.add(ext);
          b.setAttribute("aria-pressed", String(activeExts.has(ext)));
          render();
        });
        return b;
      }),
  );
}

$("filter").addEventListener("input", render);
$("selectAll").addEventListener("click", () => {
  for (const l of filterLinks(data.links, $<HTMLInputElement>("filter").value, activeExts)) selected.add(l.url);
  render();
});
$("checkSizes").addEventListener("click", () => askSizes(filterLinks(data.links, $<HTMLInputElement>("filter").value, activeExts)));
$("selectNone").addEventListener("click", () => {
  selected.clear();
  render();
});
$("download").addEventListener("click", async () => {
  const b = $<HTMLButtonElement>("download");
  const result = $("result");
  b.disabled = true;
  result.className = "muted";
  result.textContent = t("sending");
  const r = (await chrome.runtime.sendMessage({
    type: "add-links",
    urls: [...selected],
    referer: data.pageUrl,
    title: data.title,
  })) as { ok: boolean; result?: { ok: boolean; error?: string }[]; error?: string };
  if (!r?.ok) {
    result.className = "error";
    result.textContent = r?.error ?? t("errNoResponse");
    b.disabled = false;
    return;
  }
  const failed = (r.result ?? []).filter((x) => !x.ok);
  result.className = failed.length ? "error" : "muted";
  result.textContent = failed.length
    ? t("pickerPartly", (r.result ?? []).length - failed.length, failed.length, failed[0]?.error ?? "")
    : t("pickerSent", (r.result ?? []).length);
  b.disabled = false;
});

void (async () => {
  const stored = await chrome.storage.session.get(key);
  data = (stored[key] as PickData | undefined) ?? data;
  await chrome.storage.session.remove(key);
  $("heading").textContent = data.selectionOnly ? t("pickerHeadingSelection") : t("pickerTitle");
  $("source").textContent = data.title ? `From: ${data.title}` : data.pageUrl ?? "";
  document.title = $("heading").textContent ?? document.title;
  renderChips();
  render();
  askSizes(data.links.filter(looksLikeFile).slice(0, 300));
  if (data.links.length === 0) $("result").textContent = t("pickerNoLinks");
})();
