// After an update of Velocity the browser can keep running the old background
// script beside the new files on disk. The extension then loads itself again.

export interface Runtime {
  /** Version the browser loaded. */
  running: string;
  /** Version of the files on disk. */
  onDisk: () => Promise<string>;
  /** The version already reloaded for: never twice, or a failing reload would repeat for ever. */
  tried: () => Promise<unknown>;
  setTried: (v: string) => Promise<void>;
  sleep: (ms: number) => Promise<void>;
  reload: () => void;
}

const real: () => Runtime = () => ({
  running: chrome.runtime.getManifest().version,
  onDisk: async () => String(((await (await fetch(chrome.runtime.getURL("manifest.json"), { cache: "no-store" })).json()) as { version?: unknown }).version ?? ""),
  tried: async () => (await chrome.storage.local.get("reloadedFor")).reloadedFor,
  setTried: (v) => chrome.storage.local.set({ reloadedFor: v }),
  sleep: (ms) => new Promise((r) => setTimeout(r, ms)),
  reload: () => chrome.runtime.reload(),
});

/** `settle`: time for the installer to finish writing the other files. Returns whether it reloaded. */
export async function reloadIfReplaced(settle = 10_000, rt: Runtime = real()): Promise<boolean> {
  try {
    const seen = await rt.onDisk();
    if (!seen || seen === rt.running || (await rt.tried()) === seen) return false;
    await rt.sleep(settle);
    if ((await rt.onDisk()) !== seen) return false; // still changing: the next check decides
    await rt.setTried(seen);
    rt.reload();
    return true;
  } catch {
    return false; // files being replaced right now
  }
}
