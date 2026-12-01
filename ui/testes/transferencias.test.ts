// `npm test` — o Node corre o TypeScript diretamente, sem dependências.

import assert from "node:assert/strict";
import { test } from "node:test";
import {
  aplicar,
  type EventoDeTransferencia,
  type Transferencia,
} from "../src/lib/transferencias.ts";

// Por omissão cada identificador é um cartão: é o caso de uma receção.
const oferta = (id: string, retoma = 0, chave = id, envio = false): EventoDeTransferencia => ({
  tipo: "oferta", chave, id, envio, de: "Portátil", numero_seguranca: "1 2 3", ficheiro: `${id}.bin`,
  tamanho: 10, novo: false, nome_anterior: null, retoma, total: 4,
});
const progresso = (chave: string): EventoDeTransferencia =>
  ({ tipo: "progresso", chave, feitos: 2, total: 4, bytes: 5, bytes_por_seg: 100 });
const finais: ((id: string) => EventoDeTransferencia)[] = [
  (chave) => ({ tipo: "recebido", chave, caminho: "/x" }),
  (chave) => ({ tipo: "enviado", chave }),
  (chave) => ({ tipo: "cancelado", chave }),
  (chave) => ({ tipo: "falhou", chave, erro: "caiu" }),
];

const correr = (eventos: EventoDeTransferencia[]) => {
  let lista: Transferencia[] = [];
  const avisos: string[] = [];
  for (const e of eventos) {
    const r = aplicar(lista, e);
    lista = r.transferencias;
    if (r.aviso) avisos.push(r.aviso);
  }
  return { lista, avisos };
};

test("cada acontecimento final fecha o cartão, com ou sem progresso antes", () => {
  for (const fim of finais) {
    for (const meio of [[], [progresso("a")]]) {
      const { lista } = correr([oferta("a"), ...meio, fim("a")]);
      assert.notEqual(lista[0].estado, "a_correr", fim("a").tipo);
    }
  }
});

test("progresso atrasado não reabre um cartão fechado", () => {
  for (const fim of finais) {
    const { lista } = correr([oferta("a"), fim("a"), progresso("a")]);
    assert.notEqual(lista[0].estado, "a_correr", fim("a").tipo);
  }
});

test("repetir a oferta substitui o cartão em vez de o duplicar", () => {
  const { lista } = correr([oferta("a"), finais[3]("a"), oferta("a", 2)]);
  assert.equal(lista.length, 1);
  assert.equal(lista[0].estado, "a_correr");
  assert.equal(lista[0].feitos, 2);
  assert.match(lista[0].detalhe ?? "", /Retomada/);
});

test("o mesmo conteúdo a ir para dois destinos são dois cartões", () => {
  const { lista } = correr([
    oferta("a", 0, "envio-1", true),
    oferta("a", 0, "envio-2", true),
    progresso("envio-1"),
    finais[2]("envio-2"),
  ]);
  assert.deepEqual(
    lista.map((t) => [t.chave, t.estado, t.feitos]),
    [["envio-2", "cancelado", 0], ["envio-1", "a_correr", 2]],
  );
});

test("enviar e receber o mesmo conteúdo não se substituem", () => {
  const { lista } = correr([oferta("a", 0, "rececao-a"), finais[0]("rececao-a"), oferta("a", 0, "envio-1", true)]);
  assert.equal(lista.length, 2);
});

test("repetir um envio substitui o cartão acabado, e só esse", () => {
  const { lista } = correr([
    oferta("a", 0, "envio-1", true),
    oferta("a", 0, "envio-2", true),
    finais[3]("envio-1"),
    oferta("a", 0, "envio-3", true),
  ]);
  assert.deepEqual(lista.map((t) => t.chave), ["envio-3", "envio-2"]);
});

test("uma falha sem transferência vai para o aviso e não mexe em cartões", () => {
  const { lista, avisos } = correr([oferta("a"), { tipo: "falhou", chave: "envio-9", erro: "sem destino" }]);
  assert.deepEqual(avisos, ["sem destino"]);
  assert.equal(lista[0].estado, "a_correr");
});

test("em sequências ao acaso, nenhum cartão fica aberto depois do seu fim", () => {
  let semente = 7;
  const acaso = (n: number) => (semente = (semente * 48271) % 2147483647) % n;
  for (let volta = 0; volta < 2000; volta++) {
    const eventos: EventoDeTransferencia[] = [];
    // Para cada identificador: estará aberto no fim desta sequência?
    const aberto = new Map<string, boolean>();
    for (let i = 0; i < 12; i++) {
      const id = "abc"[acaso(3)];
      const tipo = acaso(3);
      if (tipo === 0) {
        eventos.push(oferta(id));
        aberto.set(id, true);
      } else if (tipo === 1) {
        eventos.push(progresso(id));
      } else {
        eventos.push(finais[acaso(finais.length)](id));
        if (aberto.has(id)) aberto.set(id, false);
      }
    }
    const { lista } = correr(eventos);
    assert.equal(lista.length, aberto.size);
    for (const t of lista) {
      assert.equal(t.estado === "a_correr", aberto.get(t.id), JSON.stringify(eventos));
    }
  }
});
