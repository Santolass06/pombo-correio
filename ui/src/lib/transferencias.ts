// O que cada acontecimento do Rust faz à lista de transferências.
//
// Fica fora do componente para se poder provar sem janela: um cartão que nunca
// chega a um estado final é um defeito que só se veria à vista.

import type { Evento } from "./api";

export type Transferencia = {
  id: string;
  ficheiro: string;
  tamanho: number;
  feitos: number;
  total: number;
  estado: "a_correr" | "pronto" | "cancelado" | "falhou";
  detalhe?: string;
  /** Velocidade em bytes por segundo, medida pelo Rust e só mostrada aqui. */
  velocidade: number;
  /** Só na primeira vez que se vê um dispositivo. */
  porVerificar?: { de: string; numero: string };
};

/** Os acontecimentos que dizem respeito a uma transferência. */
export type EventoDeTransferencia = Exclude<
  Evento,
  { tipo: "a_escutar" } | { tipo: "destino" } | { tipo: "alerta" }
>;

export function aplicar(
  lista: Transferencia[],
  e: EventoDeTransferencia,
): { transferencias: Transferencia[]; aviso?: string } {
  if (e.tipo === "oferta") {
    // Um envio e a receção correspondente partilham identificador — é a raiz
    // de Merkle do ficheiro — por isso substitui-se em vez de acumular.
    const nova: Transferencia = {
      id: e.id,
      ficheiro: e.ficheiro,
      tamanho: e.tamanho,
      feitos: e.retoma,
      total: e.total,
      estado: "a_correr",
      velocidade: 0,
      detalhe: e.retoma > 0 ? "Retomada — o progresso anterior foi mantido" : undefined,
      porVerificar: e.novo ? { de: e.de, numero: e.numero_seguranca } : undefined,
    };
    return { transferencias: [nova, ...lista.filter((t) => t.id !== e.id)] };
  }

  const transferencias = lista.map((t): Transferencia => {
    if (t.id !== e.id) return t;
    switch (e.tipo) {
      case "progresso":
        return { ...t, feitos: e.feitos, velocidade: e.bytes_por_seg };
      case "recebido":
        return { ...t, estado: "pronto", feitos: t.total, detalhe: e.caminho };
      case "enviado":
        return { ...t, estado: "pronto", feitos: t.total };
      case "cancelado":
        return { ...t, estado: "cancelado", detalhe: "Cancelado — o que já passou fica guardado" };
      case "falhou":
        return { ...t, estado: "falhou", detalhe: e.erro };
    }
  });

  // Uma falha antes de existir transferência — destino inalcançável, por
  // exemplo — não tem a que se colar, e mostra-se à parte.
  if (e.tipo === "falhou" && !lista.some((t) => t.id === e.id)) {
    return { transferencias, aviso: e.erro };
  }
  return { transferencias };
}
