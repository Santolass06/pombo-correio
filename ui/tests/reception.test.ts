import assert from "node:assert/strict";
import { test } from "node:test";
import { merge, type Reception } from "../src/lib/reception.ts";

const starting: Reception = { estado: "a_arrancar" };
const listening: Reception = { estado: "a_escuta", porta: 53318, anunciado: true };
const failed: Reception = { estado: "falhou", erro: "porta ocupada" };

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
