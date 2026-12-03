// O que cada acontecimento do Rust faz à lista de transferências.
//
// Fica fora do componente para se poder provar sem janela: um cartão que nunca
// chega a um estado final é um defeito que só se veria à vista.

import type { Evento } from "./api";

export type Transferencia = {
  chave: string;
  id: string;
  envio: boolean;
  ficheiro: string;
  tamanho: number;
  feitos: number;
  total: number;
  estado: "a_correr" | "pronto" | "cancelado" | "falhou";
  detalhe?: string;
  /** Velocidade em bytes por segundo, medida pelo Rust e só mostrada aqui. */
  velocidade: number;
};

/** Os acontecimentos que dizem respeito a uma transferência. */
export type EventoDeTransferencia = Exclude<
  Evento,
  | { tipo: "rececao" }
  | { tipo: "destino" }
  | { tipo: "alerta" }
  | { tipo: "por_confirmar" }
  | { tipo: "a_espera_de_aceitacao" }
  | { tipo: "pedido" }
  | { tipo: "convite" }
>;

export function aplicar(
  lista: Transferencia[],
  e: EventoDeTransferencia,
): { transferencias: Transferencia[]; aviso?: string } {
  if (e.tipo === "oferta") {
    const nova: Transferencia = {
      chave: e.chave,
      id: e.id,
      envio: e.envio,
      ficheiro: e.ficheiro,
      tamanho: e.tamanho,
      feitos: e.retoma,
      total: e.total,
      estado: "a_correr",
      velocidade: 0,
      detalhe:
        e.retoma > 0
          ? "Retomada — o progresso anterior foi mantido"
          : e.nome_anterior
            ? `Este aparelho chamava-se «${e.nome_anterior}»`
            : undefined,
    };
    // Repetir substitui o cartão já acabado do mesmo conteúdo e sentido; um a
    // decorrer é outra transferência, e fica.
    const repetido = (t: Transferencia) =>
      t.chave === e.chave || (t.id === e.id && t.envio === e.envio && t.estado !== "a_correr");
    return { transferencias: [nova, ...lista.filter((t) => !repetido(t))] };
  }

  const transferencias = lista.map((t): Transferencia => {
    if (t.chave !== e.chave) return t;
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
  if (e.tipo === "falhou" && !lista.some((t) => t.chave === e.chave)) {
    return { transferencias, aviso: e.erro };
  }
  return { transferencias };
}
