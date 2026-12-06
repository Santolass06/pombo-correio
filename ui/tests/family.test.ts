import assert from "node:assert/strict";
import { test } from "node:test";
import { dateOf, sentence as sentenceIn } from "../src/lib/family.ts";
import { texts } from "../src/lib/texts.ts";

const sentence = (l: Parameters<typeof sentenceIn>[0]) => sentenceIn(l, texts.family.log);

const line = (action: string, target: string, author: string | null = "Portátil") =>
  ({ when: 0, author: author, action: action, target: target }) as Parameters<typeof sentenceIn>[0];

test("cada ato do registo tem a sua frase", () => {
  assert.equal(sentence(line("appoint", "Tablet", null)), "a raiz nomeou Tablet administrador");
  assert.equal(sentence(line("validity", "365")), "Portátil mudou a validade para 365 dias");
  assert.equal(sentence(line("validity", "nunca")), "Portátil pôs a lista a não expirar");
  assert.equal(sentence(line("cancel_removal", "Tablet")), "Portátil cancelou o pedido contra Tablet");
  assert.match(sentence(line("algo_novo", "")), /não conhece/);
});

test("datas em UTC", () => {
  assert.equal(dateOf(0), "1970-01-01");
  assert.equal(dateOf(951_782_400), "2000-02-29");
});

test("um instante absurdo, assinado por outro, não parte a data", () => {
  assert.equal(dateOf(18446744073709551615), "?");
  assert.equal(dateOf(253_402_300_799), "9999-12-31");
});
