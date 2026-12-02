// Fronteira com o Rust.
//
// Nenhuma destas funções move bytes de ficheiros. O IPC do Tauri serializa tudo
// para JSON, por isso o conteúdo fica sempre do lado do Rust e daqui só passam
// nomes, tamanhos e contagens.

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { Rececao } from "./rececao";

export type Eu = { nome: string; numero_seguranca: string };

export type Vizinho = {
  nome: string;
  endereco: string;
  impressao: string | null;
};

export type Evento =
  | ({ tipo: "rececao" } & Rececao)
  | {
      tipo: "oferta";
      /** Identifica o cartão. O `id` é do conteúdo, e repete-se. */
      chave: string;
      id: string;
      envio: boolean;
      de: string;
      numero_seguranca: string;
      ficheiro: string;
      tamanho: number;
      nome_anterior: string | null;
      retoma: number;
      total: number;
    }
  | { tipo: "destino"; nome: string; numero_seguranca: string }
  | {
      /** Um envio parou antes de sair: falta comparar o número do destino. */
      tipo: "por_confirmar";
      chave: string;
      nome: string;
      numero_seguranca: string;
      /** Já se confirmou um aparelho com este nome, mas com outra chave. */
      mudou: boolean;
    }
  | {
      /** Um envio parou antes de sair: o destino ainda não aceitou este aparelho. */
      tipo: "a_espera_de_aceitacao";
      chave: string;
      nome: string;
      /** O número deste aparelho, que o outro lado tem à frente para comparar. */
      meu_numero: string;
    }
  | {
      /** Um aparelho por aceitar quis enviar para cá. */
      tipo: "pedido";
      impressao: string;
      nome: string;
      numero_seguranca: string;
      ficheiro: string;
      tamanho: number;
    }
  | {
      tipo: "progresso";
      chave: string;
      feitos: number;
      total: number;
      bytes: number;
      bytes_por_seg: number;
    }
  | { tipo: "recebido"; chave: string; caminho: string }
  | { tipo: "enviado"; chave: string }
  | { tipo: "cancelado"; chave: string }
  | { tipo: "falhou"; chave: string; erro: string }
  | { tipo: "alerta"; texto: string };

export const identidade = () => invoke<Eu>("identidade");
export const estadoDaRececao = () => invoke<Rececao>("estado_da_rececao");
export const dispositivos = () => invoke<Vizinho[]>("dispositivos");

/// O destino vai inteiro, e não só o nome: o endereço que já veio da lista
/// poupa ao Rust a busca na rede antes de cada envio.
export const enviarFicheiro = (ficheiro: string, destino: Vizinho) =>
  invoke<void>("enviar_ficheiro", { ficheiro, destino });

/// No Android o seletor de ficheiros abre-se do lado do Rust (devolve um URI
/// content://, não um caminho), por isso o envio é um comando próprio.
export const enviarAndroid = (destino: Vizinho) =>
  invoke<void>("enviar_android", { destino });

/// Um ficheiro que outra app partilhou para cá pela folha de partilha.
export type Partilhado = { uri: string; nome: string };

/// O que outra app partilhou para cá desde a última pergunta. Consome: a
/// resposta só vem uma vez, porque o URI não vale fora desta sessão da app.
export const partilhaPendente = () => invoke<Partilhado[]>("partilha_pendente");

export const enviarPartilhados = (destino: Vizinho, ficheiros: Partilhado[]) =>
  invoke<void>("enviar_partilhados", { destino, ficheiros });

/// O WebView do Android identifica-se no user agent; chega para escolher o
/// caminho de envio certo sem mais um plugin de plataforma.
export const eAndroid = () => /Android/i.test(navigator.userAgent);

export const cancelar = (chave: string) => invoke<void>("cancelar", { chave });

/// Retoma um envio à espera. O número do destino, quando o há, vai de volta: o
/// Rust confere-o com a identidade que o destino apresentar no novo envio, e não
/// com a que mostrou antes.
export const retomarEnvio = (chave: string, numero: string | null) =>
  invoke<void>("retomar_envio", { chave, numero });

/// O que espera por uma pessoa (envios e pedidos), para os avisos dados antes
/// de a janela ouvir, ou antes de recarregar.
export const pendencias = () => invoke<Evento[]>("pendencias");

export const aceitarAparelho = (impressao: string) =>
  invoke<void>("aceitar_aparelho", { impressao });

export const recusarAparelho = (impressao: string) =>
  invoke<void>("recusar_aparelho", { impressao });

export const desistirDoEnvio = (chave: string) => invoke<void>("desistir_do_envio", { chave });

export const aoAcontecer = (f: (e: Evento) => void) =>
  listen<Evento>("pombo", (m) => f(m.payload));

/// Tamanhos em unidades que uma pessoa lê sem contar zeros.
export function tamanhoLegivel(bytes: number): string {
  if (bytes < 1000) return `${bytes} B`;
  const u = ["kB", "MB", "GB", "TB"];
  let i = -1;
  let n = bytes;
  while (n >= 1000 && i < u.length - 1) {
    n /= 1000;
    i++;
  }
  return `${n.toFixed(n < 10 ? 1 : 0)} ${u[i]}`;
}
