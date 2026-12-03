import assert from "node:assert/strict";
import { test } from "node:test";
import { data, frase as fraseEm } from "../src/lib/familia.ts";
import { textos } from "../src/lib/textos.ts";

const frase = (l: Parameters<typeof fraseEm>[0]) => fraseEm(l, textos.familia.registo);

const linha = (acao: string, alvo: string, autor: string | null = "Portátil") =>
  ({ quando: 0, autor, acao, alvo }) as Parameters<typeof fraseEm>[0];

test("cada ato do registo tem a sua frase", () => {
  assert.equal(frase(linha("nomear", "Tablet", null)), "a raiz nomeou Tablet administrador");
  assert.equal(frase(linha("validade", "365")), "Portátil mudou a validade para 365 dias");
  assert.equal(frase(linha("validade", "nunca")), "Portátil pôs a lista a não expirar");
  assert.equal(frase(linha("cancelar_retirada", "Tablet")), "Portátil cancelou o pedido contra Tablet");
  assert.match(frase(linha("algo_novo", "")), /não conhece/);
});

test("datas em UTC", () => {
  assert.equal(data(0), "1970-01-01");
  assert.equal(data(951_782_400), "2000-02-29");
});

test("um instante absurdo, assinado por outro, não parte a data", () => {
  assert.equal(data(18446744073709551615), "?");
  assert.equal(data(253_402_300_799), "9999-12-31");
});
