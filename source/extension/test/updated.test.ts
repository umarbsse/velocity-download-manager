import assert from "node:assert/strict";
import { test } from "node:test";
import { reloadIfReplaced, type Runtime } from "../src/updated.ts";

function fake(disk: string[], tried?: string) {
  const log: string[] = [];
  const rt: Runtime = {
    running: "0.7.3",
    onDisk: async () => {
      const v = disk.length > 1 ? disk.shift()! : disk[0]!;
      if (!v) throw new Error("no file");
      return v;
    },
    tried: async () => tried,
    setTried: async (v) => void log.push(`tried ${v}`),
    sleep: async () => {},
    reload: () => log.push("reload"),
  };
  return { rt, log };
}

test("the extension reloads itself once when its files were replaced", async () => {
  const a = fake(["0.7.6"]);
  assert.equal(await reloadIfReplaced(0, a.rt), true);
  assert.deepEqual(a.log, ["tried 0.7.6", "reload"]);
  for (const f of [fake(["0.7.3"]), fake(["0.7.6"], "0.7.6"), fake(["0.7.6", "0.7.7"]), fake([""])]) {
    assert.equal(await reloadIfReplaced(0, f.rt), false);
    assert.deepEqual(f.log, []);
  }
});
