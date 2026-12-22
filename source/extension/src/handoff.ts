// Moves one browser download to Velocity so that exactly one of the two keeps
// it. The browser calls are passed in, so the rules are unit-tested under Node.

/** The parts of chrome.downloads used here. */
export interface DownloadsApi {
  pause(id: number): Promise<void>;
  resume(id: number): Promise<void>;
  cancel(id: number): Promise<void>;
  search(query: { id: number }): Promise<{ state?: string }[]>;
  removeFile(id: number): Promise<void>;
  erase(query: { id: number }): Promise<unknown>;
}

export interface HandOffSteps {
  /** Quick guess from remembered settings: would Velocity take it? True when nothing is remembered. */
  likely(): Promise<boolean>;
  /** The decision with Velocity's current settings (may have to start Velocity first). */
  wanted(): Promise<boolean>;
  /** Gives the download to Velocity; throws when it was not accepted. */
  give(): Promise<void>;
}

const quiet = async (p: Promise<unknown>): Promise<boolean> => p.then(() => true, () => false);

async function finished(api: DownloadsApi, id: number): Promise<boolean> {
  try {
    return (await api.search({ id }))[0]?.state === "complete";
  } catch {
    return false;
  }
}

/** Removes the browser's copy: the running download, or the file it had just finished. */
export async function discard(api: DownloadsApi, id: number): Promise<void> {
  await quiet(api.cancel(id));
  if (await finished(api, id)) await quiet(api.removeFile(id));
  await quiet(api.erase({ id }));
}

/**
 * True when Velocity took the download (the browser's copy is gone); false when
 * the browser keeps it. Errors from `wanted` and `give` are thrown after the
 * browser's download was resumed.
 */
export async function handOff(api: DownloadsApi, id: number, steps: HandOffSteps): Promise<boolean> {
  // Pause before asking Velocity: starting it can take seconds, and the browser
  // must not download meanwhile.
  let paused = false;
  const pause = async () => {
    if (!paused) paused = await quiet(api.pause(id));
  };
  const keep = async () => {
    if (paused) await quiet(api.resume(id));
    return false;
  };
  if (await steps.likely()) await pause();
  try {
    if (!(await steps.wanted())) return await keep();
    await pause();
    // The browser finished in the meantime (it waits 15 s at most): one copy is enough.
    if (await finished(api, id)) return false;
    await steps.give();
  } catch (e) {
    await keep();
    throw e;
  }
  // Velocity has it: from here on the browser's copy goes, whatever fails.
  await discard(api, id);
  return true;
}
