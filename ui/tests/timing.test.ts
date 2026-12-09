import { test } from "node:test";
import assert from "node:assert/strict";
import { mock } from "node:test";
import { every, slot } from "../src/lib/timing.ts";

test("a slot keeps only the last timer armed", () => {
  mock.timers.enable({ apis: ["setTimeout"] });
  const fired: string[] = [];
  const s = slot();
  s.arm(100, () => fired.push("first"));
  s.arm(100, () => fired.push("second"));
  mock.timers.tick(100);
  assert.deepEqual(fired, ["second"]);
  s.arm(100, () => fired.push("third"));
  s.disarm();
  mock.timers.tick(200);
  assert.deepEqual(fired, ["second"]);
  mock.timers.reset();
});

test("every ticks until stopped", () => {
  mock.timers.enable({ apis: ["setInterval"] });
  let ticks = 0;
  const stop = every(50, () => ticks++);
  mock.timers.tick(150);
  stop();
  mock.timers.tick(150);
  assert.equal(ticks, 3);
  mock.timers.reset();
});
