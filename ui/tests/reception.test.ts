import assert from "node:assert/strict";
import { test } from "node:test";
import { juntar, type Rececao } from "../src/lib/reception.ts";

const aArrancar: Rececao = { estado: "a_arrancar" };
const aEscuta: Rececao = { estado: "a_escuta", porta: 53318, anunciado: true };
const falhou: Rececao = { estado: "falhou", erro: "porta ocupada" };

test("o que se pergunta ao arrancar preenche o que se perdeu", () => {
  assert.deepEqual(juntar(aArrancar, aEscuta), aEscuta);
  assert.deepEqual(juntar(aArrancar, falhou), falhou);
});

test("uma resposta atrasada não volta a «a arrancar»", () => {
  assert.deepEqual(juntar(aEscuta, aArrancar), aEscuta);
  assert.deepEqual(juntar(falhou, aArrancar), falhou);
});

test("uma falha depois de estar à escuta mostra-se", () => {
  assert.deepEqual(juntar(aEscuta, falhou), falhou);
});
