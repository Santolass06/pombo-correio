// O registo da família em frases. Fora do componente para ter teste.

import type { Linha } from "./api";
import type { textos } from "./textos";

/** A frase de uma linha do registo, com os textos da língua `t`. */
export function frase(l: Linha, t: typeof textos.familia.registo): string {
  const quem = l.autor ?? t.raiz;
  switch (l.acao) {
    case "nomear":
      return t.nomear(quem, l.alvo);
    case "inscrever":
      return t.inscrever(quem, l.alvo);
    case "revogar":
      return t.revogar(quem, l.alvo);
    case "validade":
      return l.alvo === "nunca" ? t.nuncaExpira(quem) : t.validade(quem, l.alvo);
    case "retirar":
      return t.retirar(quem, l.alvo);
    case "pedir_retirada":
      return t.pedirRetirada(quem, l.alvo);
    case "cancelar_retirada":
      return t.cancelarRetirada(quem, l.alvo);
    default:
      return t.desconhecida(quem);
  }
}

/** A data (UTC) de um instante em segundos, AAAA-MM-DD; «?» se não for uma
 * data que se mostre (o instante vem assinado por outro aparelho). */
export function data(segundos: number): string {
  const d = new Date(segundos * 1000);
  return Number.isNaN(d.getTime()) ? "?" : d.toISOString().slice(0, 10);
}
