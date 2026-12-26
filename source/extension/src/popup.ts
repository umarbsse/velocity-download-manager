// Toolbar popup: connection status, on/off switch, quick actions.
import { localizePage, t } from "./i18n.ts";

interface StatusResult {
  connected: boolean;
  enabled: boolean;
  ping?: { host_version: string; core_version: string | null; config: { enabled: boolean } };
  error?: string;
}

interface Reply<T> {
  ok: boolean;
  result?: T;
  error?: string;
}

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
localizePage(document);

async function send<T>(msg: unknown): Promise<T> {
  const r = (await chrome.runtime.sendMessage(msg)) as Reply<T>;
  if (!r?.ok) throw new Error(r?.error ?? t("popupNoResponse"));
  return r.result as T;
}

async function refresh(): Promise<void> {
  const status = $("status");
  const enabled = $<HTMLInputElement>("enabled");
  try {
    const s = await send<StatusResult>({ type: "status" });
    enabled.checked = s.enabled;
    if (s.connected && s.ping) {
      const appOff = s.ping.config.enabled === false;
      status.className = "status muted";
      status.textContent = appOff
        ? t("popupCatchingOff")
        : t("popupConnected", s.ping.core_version ?? "");
    } else {
      status.className = "status error";
      status.textContent = t("popupCannotReach");
      status.title = s.error ?? "";
    }
  } catch (e) {
    status.className = "status error";
    status.textContent = e instanceof Error ? e.message : String(e);
  }
}

$<HTMLInputElement>("enabled").addEventListener("change", async () => {
  await send({ type: "toggle" });
  await refresh();
});

$("open").addEventListener("click", async () => {
  try {
    await send({ type: "open-ui" });
    window.close();
  } catch (e) {
    $("status").textContent = e instanceof Error ? e.message : String(e);
  }
});

$("all").addEventListener("click", async () => {
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  if (tab?.id === undefined) return;
  try {
    await send({ type: "pick-all", tabId: tab.id });
    window.close();
  } catch (e) {
    $("status").textContent = e instanceof Error ? e.message : String(e);
  }
});

// -- media the page played ------------------------------------------------------

interface Detected {
  id: number;
  url: string;
  kind: "hls" | "dash" | "file";
  size?: number;
}
interface Menu {
  entries: { label: string; detail?: string; selection: unknown }[];
  message?: string;
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, cls?: string, text?: string): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text !== undefined) e.textContent = text;
  return e;
}

function nameOf(m: Detected): string {
  let last = "";
  try {
    last = decodeURIComponent(new URL(m.url).pathname.split("/").pop() ?? "");
  } catch {
    /* keep empty */
  }
  return m.kind === "file" ? last || m.url : last ? t("popupStreamNamed", m.kind.toUpperCase(), last) : t("popupStream", m.kind.toUpperCase());
}

async function showMedia(): Promise<void> {
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  if (tab?.id === undefined) return;
  const tabId = tab.id;
  let items: Detected[] = [];
  try {
    items = await send<Detected[]>({ type: "media-list", tabId });
  } catch {
    return;
  }
  if (items.length === 0) return;
  $("media").hidden = false;
  const list = $("media-list");
  for (const m of items) {
    const box = el("div", "media-item");
    const name = el("div", "name", nameOf(m));
    name.title = m.url;
    const choices = el("div", "choices");
    const pick = el("button", "", t("popupDownload"));
    pick.addEventListener("click", async () => {
      choices.replaceChildren(el("span", "muted", t("popupReadingQualities")));
      try {
        const menu = await send<Menu>({ type: "media-menu", tabId, id: m.id });
        choices.replaceChildren();
        for (const entry of menu.entries) {
          const b = el("button", "", entry.detail ? `${entry.label} · ${entry.detail}` : entry.label);
          b.addEventListener("click", async () => {
            try {
              const r = await send<{ awaiting_confirmation?: boolean } | null>({ type: "media-download", tabId, id: m.id, selection: entry.selection });
              // Velocity shows its download window then: nothing to add here.
              choices.replaceChildren(...(r?.awaiting_confirmation ? [] : [el("span", "muted", t("added"))]));
            } catch (e) {
              choices.replaceChildren(el("span", "error", e instanceof Error ? e.message : String(e)));
            }
          });
          choices.append(b);
        }
        if (menu.message) choices.append(el("div", menu.entries.length ? "muted" : "error", menu.message));
      } catch (e) {
        choices.replaceChildren(el("span", "error", e instanceof Error ? e.message : String(e)));
      }
    });
    choices.append(pick);
    box.append(name, choices);
    list.append(box);
  }
}

void refresh();
void showMedia();
