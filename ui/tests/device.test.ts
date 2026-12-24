import assert from "node:assert/strict";
import { test } from "node:test";
import { kindOf } from "../src/lib/device.ts";
import { deviceWords } from "../src/lib/portuguese.ts";

test("a name that says what the device is gets its drawing, and any other gets the neutral one", () => {
  for (const [name, kind] of [
    ["OnePlus Pad 2", "tablet"], ["Ana · iPhone", "phone"], ["Galaxy Tab S9", "tablet"], ["Ana · Pixel 9", "phone"],
    ["MacBook Pro", "computer"], ["DESKTOP-4F2", "computer"], [`${deviceWords.computer[0].toUpperCase()} 2`, "computer"], [`${deviceWords.phone[0]} Ana`.normalize("NFD"), "phone"],
    ["SM-A105FN", "device"], ["Table lamp", "device"], ["", "device"],
  ]) assert.equal(kindOf(name), kind, name);
});
