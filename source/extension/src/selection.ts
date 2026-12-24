// "Download N links" button next to a selection that contains several links.
// In a closed shadow root, and only for trusted (real user) clicks.
import { t } from "./i18n.ts";

const CSS = `
:host { all: initial; position: fixed; z-index: 2147483647; }
.bar { display: flex; align-items: center; gap: 3px; height: 24px; box-sizing: border-box; padding: 0 3px; border: 1px solid #7f95b5; border-radius: 3px;
  font: 700 12px/1.35 "Segoe UI", Tahoma, system-ui, sans-serif; background: linear-gradient(#f4f8fd, #cbd9ec 48%, #b3c6e0 52%, #d5e2f2); box-shadow: 0 1px 4px rgba(0,0,0,.35); width: max-content; }
button { all: unset; cursor: pointer; box-sizing: border-box; }
button:focus-visible { outline: 2px solid #1d4ed8; outline-offset: -1px; }
.main { color: #c23a00; padding: 0 6px; white-space: nowrap; }
.small { width: 17px; height: 17px; text-align: center; font: 700 11px/15px Tahoma, sans-serif; color: #fff; border: 1px solid #2c5aa0; border-radius: 3px; background: linear-gradient(#8fb6ea, #3f76c6 50%, #2c62b4); }
@media (forced-colors: active) { .bar, .small { background: Canvas; color: CanvasText; } .main { color: LinkText; } }
`;

let host: HTMLElement | null = null;
let dismissed = false;

function hide(): void {
  host?.remove();
  host = null;
}

/** Different download addresses among the selected links. */
function selectedLinks(sel: Selection): number {
  const urls = new Set<string>();
  for (let i = 0; i < sel.rangeCount; i++) {
    const range = sel.getRangeAt(i);
    const area = range.commonAncestorContainer;
    const root = area instanceof Element ? area : area.parentElement;
    root?.querySelectorAll<HTMLAnchorElement>("a[href]").forEach((a) => {
      if (/^(https?|ftp):/i.test(a.href) && range.intersectsNode(a)) urls.add(a.href.split("#")[0]!);
    });
  }
  return urls.size;
}

function show(count: number, at: DOMRect): void {
  hide();
  host = document.createElement("velocity-dm-selection");
  const root = host.attachShadow({ mode: "closed" });
  const style = document.createElement("style");
  style.textContent = CSS;
  const bar = document.createElement("div");
  bar.className = "bar";
  // Pressing the button must not clear the selection.
  bar.addEventListener("mousedown", (e) => e.preventDefault());
  const main = document.createElement("button");
  main.className = "main";
  main.textContent = t("selectionButton", count);
  main.addEventListener("click", (e) => {
    if (!e.isTrusted) return;
    chrome.runtime.sendMessage({ type: "pick-selection" }).catch(() => {});
    hide();
  });
  const close = document.createElement("button");
  close.className = "small";
  close.textContent = "✕";
  close.title = t("panelHide");
  close.setAttribute("aria-label", t("panelHide"));
  close.addEventListener("click", (e) => {
    if (!e.isTrusted) return;
    dismissed = true;
    hide();
  });
  bar.append(main, close);
  root.append(style, bar);
  (document.body ?? document.documentElement).append(host);
  const { width, height } = host.getBoundingClientRect();
  host.style.left = `${Math.max(4, Math.min(innerWidth - width - 8, at.right + 6))}px`;
  host.style.top = `${Math.max(4, Math.min(innerHeight - height - 8, at.bottom + 6))}px`;
}

/** Watch the page's selection while `on()` allows it. */
export function watchSelection(on: () => boolean): void {
  const check = () => {
    const sel = getSelection();
    if (dismissed || !on() || !sel || sel.isCollapsed || !sel.rangeCount) return hide();
    const n = selectedLinks(sel);
    if (n < 2) return hide();
    show(n, sel.getRangeAt(sel.rangeCount - 1).getBoundingClientRect());
  };
  // After the mouse or keyboard selection is finished, not while it grows.
  const later = (e: Event) => {
    if (e.isTrusted && !(host && e.composedPath().includes(host))) setTimeout(check, 50);
  };
  document.addEventListener("mouseup", later, true);
  document.addEventListener("keyup", later, true);
  document.addEventListener("selectionchange", () => {
    if (host && getSelection()?.isCollapsed) hide();
  });
  addEventListener("scroll", hide, { passive: true });
}
