import assert from "node:assert/strict";
import { test } from "node:test";
import { merge, type Reception } from "../src/lib/reception.ts";

const starting: Reception = { state: "starting" };
const listening: Reception = { state: "listening", port: 53318, announced: true };
const failed: Reception = { state: "failed", error: "port in use" };

test("what is asked on starting fills in what was lost", () => {
  assert.deepEqual(merge(starting, listening), listening);
  assert.deepEqual(merge(starting, failed), failed);
});

test("a late answer does not go back to «starting»", () => {
  assert.deepEqual(merge(listening, starting), listening);
  assert.deepEqual(merge(failed, starting), failed);
});

test("a failure after listening shows", () => {
  assert.deepEqual(merge(listening, failed), failed);
});
