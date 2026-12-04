// `npm test`: Node runs the TypeScript directly, with no dependencies.

import assert from "node:assert/strict";
import { test } from "node:test";
import {
  apply,
  type TransferEvent,
  type Transfer,
} from "../src/lib/transfers.ts";

// By default each identifier is a card: the case of a reception.
const offer = (id: string, resume = 0, key = id, outgoing = false): TransferEvent => ({
  tipo: "oferta", chave: key, id, envio: outgoing, de: "Portátil", numero_seguranca: "1 2 3", ficheiro: `${id}.bin`,
  tamanho: 10, nome_anterior: null, retoma: resume, total: 4,
});
const progress = (key: string): TransferEvent =>
  ({ tipo: "progresso", chave: key, feitos: 2, total: 4, bytes: 5, bytes_por_seg: 100 });
const finals: ((id: string) => TransferEvent)[] = [
  (key) => ({ tipo: "recebido", chave: key, caminho: "/x" }),
  (key) => ({ tipo: "enviado", chave: key }),
  (key) => ({ tipo: "cancelado", chave: key }),
  (key) => ({ tipo: "falhou", chave: key, erro: "caiu" }),
];

const run = (events: TransferEvent[]) => {
  let list: Transfer[] = [];
  const notices: string[] = [];
  for (const e of events) {
    const r = apply(list, e);
    list = r.transfers;
    if (r.notice) notices.push(r.notice);
  }
  return { list, notices };
};

test("cada acontecimento final fecha o cartão, com ou sem progresso antes", () => {
  for (const end of finals) {
    for (const middle of [[], [progress("a")]]) {
      const { list } = run([offer("a"), ...middle, end("a")]);
      assert.notEqual(list[0].status, "running", end("a").tipo);
    }
  }
});

test("progresso atrasado não reabre um cartão fechado", () => {
  for (const end of finals) {
    const { list } = run([offer("a"), end("a"), progress("a")]);
    assert.notEqual(list[0].status, "running", end("a").tipo);
  }
});

test("repetir a oferta substitui o cartão em vez de o duplicar", () => {
  const { list } = run([offer("a"), finals[3]("a"), offer("a", 2)]);
  assert.equal(list.length, 1);
  assert.equal(list[0].status, "running");
  assert.equal(list[0].done, 2);
  assert.match(list[0].detail ?? "", /Retomada/);
});

test("o mesmo conteúdo a ir para dois destinos são dois cartões", () => {
  const { list } = run([
    offer("a", 0, "envio-1", true),
    offer("a", 0, "envio-2", true),
    progress("envio-1"),
    finals[2]("envio-2"),
  ]);
  assert.deepEqual(
    list.map((t) => [t.key, t.status, t.done]),
    [["envio-2", "cancelled", 0], ["envio-1", "running", 2]],
  );
});

test("enviar e receber o mesmo conteúdo não se substituem", () => {
  const { list } = run([offer("a", 0, "rececao-a"), finals[0]("rececao-a"), offer("a", 0, "envio-1", true)]);
  assert.equal(list.length, 2);
});

test("repetir um envio substitui o cartão acabado, e só esse", () => {
  const { list } = run([
    offer("a", 0, "envio-1", true),
    offer("a", 0, "envio-2", true),
    finals[3]("envio-1"),
    offer("a", 0, "envio-3", true),
  ]);
  assert.deepEqual(list.map((t) => t.key), ["envio-3", "envio-2"]);
});

test("uma falha sem transferência vai para o aviso e não mexe em cartões", () => {
  const { list, notices } = run([offer("a"), { tipo: "falhou", chave: "envio-9", erro: "sem destino" }]);
  assert.deepEqual(notices, ["sem destino"]);
  assert.equal(list[0].status, "running");
});

test("em sequências ao acaso, nenhum cartão fica aberto depois do seu fim", () => {
  let seed = 7;
  const random = (n: number) => (seed = (seed * 48271) % 2147483647) % n;
  for (let round = 0; round < 2000; round++) {
    const events: TransferEvent[] = [];
    // For each identifier: will it be open at the end of this sequence?
    const open = new Map<string, boolean>();
    for (let i = 0; i < 12; i++) {
      const id = "abc"[random(3)];
      const kind = random(3);
      if (kind === 0) {
        events.push(offer(id));
        open.set(id, true);
      } else if (kind === 1) {
        events.push(progress(id));
      } else {
        events.push(finals[random(finals.length)](id));
        if (open.has(id)) open.set(id, false);
      }
    }
    const { list } = run(events);
    assert.equal(list.length, open.size);
    for (const t of list) {
      assert.equal(t.status === "running", open.get(t.id), JSON.stringify(events));
    }
  }
});
