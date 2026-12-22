// Messaging with vdm-nmhost (native messaging) and config caching.
import { t } from "./i18n.ts";

import { NATIVE_HOST_NAME } from "./manifest.ts";
import type { BrowserConfig, HostDownload } from "./logic.ts";

interface HostReply {
  id: number;
  ok: boolean;
  result?: unknown;
  error?: string;
}

let nextId = 1;

export class HostError extends Error {}

/** Send one message to the native host (the browser starts a host process per call). */
export async function callHost<T>(type: string, body: Record<string, unknown> = {}): Promise<T> {
  const msg = { id: nextId++, type, ...body };
  let reply: HostReply;
  try {
    reply = (await chrome.runtime.sendNativeMessage(NATIVE_HOST_NAME, msg)) as HostReply;
  } catch (e) {
    throw new HostError(
      t("errNotInstalled", e instanceof Error ? e.message : String(e)),
    );
  }
  if (!reply || !reply.ok) throw new HostError(reply?.error ?? t("errNoReply"));
  return reply.result as T;
}

export interface PingResult {
  host_version: string;
  core_version: string | null;
  config: BrowserConfig;
}

const CONFIG_TTL_MS = 60_000;
let cached: { cfg: BrowserConfig; at: number } | undefined;

let onConfig: ((cfg: BrowserConfig) => void) | undefined;
/** Called with every newly read configuration. */
export function setConfigListener(f: (cfg: BrowserConfig) => void): void {
  onConfig = f;
}

/** Desktop-app settings for browser integration, cached for a minute. */
export async function getConfig(force = false): Promise<BrowserConfig> {
  if (!force && cached && Date.now() - cached.at < CONFIG_TTL_MS) return cached.cfg;
  const cfg = await callHost<BrowserConfig>("get_config");
  cached = { cfg, at: Date.now() };
  onConfig?.(cfg);
  void chrome.storage.local.set({ config: cfg }).catch(() => {});
  return cfg;
}

/** The last settings read, also after the browser stopped the worker; may be out of date. */
export async function rememberedConfig(): Promise<BrowserConfig | undefined> {
  if (cached) return cached.cfg;
  return (await chrome.storage.local.get("config")).config as BrowserConfig | undefined;
}

export interface AddResult {
  url: string;
  ok: boolean;
  started?: boolean;
  awaiting_confirmation?: boolean;
  error?: string;
}

export function addDownloads(downloads: HostDownload[]): Promise<AddResult[]> {
  return callHost<AddResult[]>("add", { downloads });
}
