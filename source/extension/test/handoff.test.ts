import assert from "node:assert/strict";
import { test } from "node:test";
import { handOff, type DownloadsApi, type HandOffSteps } from "../src/handoff.ts";

function setup(state = "in_progress", fail: string[] = []) {
  const log: string[] = [];
  const item = { state };
  const call = (name: string) => async () => {
    log.push(name);
    if (fail.includes(name)) throw new Error(name);
  };
  const api: DownloadsApi = {
    pause: call("pause"),
    resume: call("resume"),
    cancel: call("cancel"),
    removeFile: call("removeFile"),
    erase: call("erase"),
    search: async () => [item],
  };
  const steps = (o: Partial<HandOffSteps> = {}): HandOffSteps => ({
    likely: async () => true,
    wanted: async () => (log.push("wanted"), true),
    give: async () => void log.push("give"),
    ...o,
  });
  return { log, item, api, steps };
}

test("pauses the browser before asking Velocity, then drops the browser's copy", async () => {
  const s = setup();
  assert.equal(await handOff(s.api, 1, s.steps()), true);
  assert.deepEqual(s.log, ["pause", "wanted", "give", "cancel", "erase"]);
});

test("a file the browser finished while Velocity started is not downloaded twice", async () => {
  const s = setup("complete");
  assert.equal(await handOff(s.api, 1, s.steps()), false);
  assert.ok(!s.log.includes("give"));
  assert.ok(!s.log.includes("removeFile"), "the only copy is kept");
});

test("a file the browser finished during the hand-off is removed", async () => {
  const s = setup();
  const give = async () => void (s.item.state = "complete");
  assert.equal(await handOff(s.api, 1, s.steps({ give })), true);
  assert.deepEqual(s.log.slice(-3), ["cancel", "removeFile", "erase"]);
});

test("once Velocity took it, a failing cancel never resumes the browser", async () => {
  const s = setup("in_progress", ["cancel", "erase"]);
  assert.equal(await handOff(s.api, 1, s.steps()), true);
  assert.ok(!s.log.includes("resume"));
});

test("the browser goes on when Velocity does not want or accept the file", async () => {
  const no = setup();
  assert.equal(await handOff(no.api, 1, no.steps({ wanted: async () => false })), false);
  assert.deepEqual(no.log, ["pause", "resume"]);
  for (const step of ["wanted", "give"] as const) {
    const s = setup();
    await assert.rejects(handOff(s.api, 1, s.steps({ [step]: async () => { throw new Error("no host"); } })));
    assert.equal(s.log.at(-1), "resume");
    assert.ok(!s.log.includes("cancel"));
  }
});

test("files Velocity does not take are never paused", async () => {
  const s = setup();
  assert.equal(await handOff(s.api, 1, s.steps({ likely: async () => false, wanted: async () => false })), false);
  assert.deepEqual(s.log, []);
});
