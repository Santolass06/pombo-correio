import assert from "node:assert/strict";
import { test } from "node:test";
import { merge, type Reception } from "../src/lib/reception.ts";

const starting: Reception = { state: "starting" };
const listening: Reception = { state: "listening", port: 53318, announced: true };
const failed: Reception = { state: "failed", error: "porta ocupada" };

test("o que se pergunta ao arrancar preenche o que se perdeu", () => {
  assert.deepEqual(merge(starting, listening), listening);
  assert.deepEqual(merge(starting, failed), failed);
});

test("uma resposta atrasada não volta a «a arrancar»", () => {
  assert.deepEqual(merge(listening, starting), listening);
  assert.deepEqual(merge(failed, starting), failed);
});

test("uma falha depois de estar à escuta mostra-se", () => {
  assert.deepEqual(merge(listening, failed), failed);
});
