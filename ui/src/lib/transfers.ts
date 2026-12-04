// What each event from Rust does to the list of transfers.
//
// Kept outside the component so it can be proven without a window: a card
// that never reaches a final state is a defect only visible on screen.

import type { Event } from "./api";

export type Transfer = {
  key: string;
  id: string;
  outgoing: boolean;
  file: string;
  size: number;
  done: number;
  total: number;
  status: "running" | "done" | "cancelled" | "failed";
  detail?: string;
  /** Speed in bytes per second, measured by Rust and only displayed here. */
  speed: number;
};

/** The events that concern a transfer. */
export type TransferEvent = Exclude<
  Event,
  | { tipo: "rececao" }
  | { tipo: "destino" }
  | { tipo: "alerta" }
  | { tipo: "por_confirmar" }
  | { tipo: "a_espera_de_aceitacao" }
  | { tipo: "pedido" }
  | { tipo: "convite" }
>;

export function apply(
  list: Transfer[],
  e: TransferEvent,
): { transfers: Transfer[]; notice?: string } {
  if (e.tipo === "oferta") {
    const fresh: Transfer = {
      key: e.chave,
      id: e.id,
      outgoing: e.envio,
      file: e.ficheiro,
      size: e.tamanho,
      done: e.retoma,
      total: e.total,
      status: "running",
      speed: 0,
      detail:
        e.retoma > 0
          ? "Retomada — o progresso anterior foi mantido"
          : e.nome_anterior
            ? `Este aparelho chamava-se «${e.nome_anterior}»`
            : undefined,
    };
    // Repeating replaces the already finished card of the same content and
    // direction; a running one is another transfer, and stays.
    const repeatedItem = (t: Transfer) =>
      t.key === e.chave || (t.id === e.id && t.outgoing === e.envio && t.status !== "running");
    return { transfers: [fresh, ...list.filter((t) => !repeatedItem(t))] };
  }

  const transfers = list.map((t): Transfer => {
    if (t.key !== e.chave) return t;
    switch (e.tipo) {
      case "progresso":
        return { ...t, done: e.feitos, speed: e.bytes_por_seg };
      case "recebido":
        return { ...t, status: "done", done: t.total, detail: e.caminho };
      case "enviado":
        return { ...t, status: "done", done: t.total };
      case "cancelado":
        return { ...t, status: "cancelled", detail: "Cancelado — o que já passou fica guardado" };
      case "falhou":
        return { ...t, status: "failed", detail: e.erro };
    }
  });

  // A failure before any transfer exists (an unreachable destination, for
  // instance) has nothing to attach to, and is shown separately.
  if (e.tipo === "falhou" && !list.some((t) => t.key === e.chave)) {
    return { transfers, notice: e.erro };
  }
  return { transfers };
}
