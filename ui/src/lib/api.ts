// Fronteira com o Rust.
//
// Nenhuma destas funções move bytes de ficheiros. O IPC do Tauri serializa tudo
// para JSON, por isso o conteúdo fica sempre do lado do Rust e daqui só passam
// nomes, tamanhos e contagens.

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { Rececao } from "./reception";
export type { Rececao };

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
  | { tipo: "alerta"; texto: string }
  /** Chegou um convite para a família: a aba Família mostra-o. */
  | { tipo: "convite"; nome: string };

export const identidade = () => invoke<Eu>("identity");
export const estadoDaRececao = () => invoke<Rececao>("reception_state");
export const dispositivos = () => invoke<Vizinho[]>("devices");

/// O destino vai inteiro, e não só o nome: o endereço que já veio da lista
/// poupa ao Rust a busca na rede antes de cada envio.
export const enviarFicheiro = (ficheiro: string, destino: Vizinho) =>
  invoke<void>("send_file", { file: ficheiro, destination: destino });

/// No Android o seletor de ficheiros abre-se do lado do Rust (devolve um URI
/// content://, não um caminho), por isso o envio é um comando próprio.
export const enviarAndroid = (destino: Vizinho) =>
  invoke<void>("send_android", { destination: destino });

/// Um ficheiro que outra app partilhou para cá pela folha de partilha.
export type Partilhado = { uri: string; nome: string };

/// O que outra app partilhou para cá desde a última pergunta. Consome: a
/// resposta só vem uma vez, porque o URI não vale fora desta sessão da app.
export const partilhaPendente = () => invoke<Partilhado[]>("pending_share");

export const enviarPartilhados = (destino: Vizinho, ficheiros: Partilhado[]) =>
  invoke<void>("send_shared", { destination: destino, files: ficheiros });

/// O WebView do Android identifica-se no user agent; chega para escolher o
/// caminho de envio certo sem mais um plugin de plataforma.
export const eAndroid = () => /Android/i.test(navigator.userAgent);

export const cancelar = (chave: string) => invoke<void>("cancel", { key: chave });

/// Retoma um envio à espera. O número do destino, quando o há, vai de volta: o
/// Rust confere-o com a identidade que o destino apresentar no novo envio, e não
/// com a que mostrou antes.
export const retomarEnvio = (chave: string, numero: string | null) =>
  invoke<void>("resume_send", { key: chave, number: numero });

/// O que espera por uma pessoa (envios e pedidos), para os avisos dados antes
/// de a janela ouvir, ou antes de recarregar.
export const pendencias = () => invoke<Evento[]>("pending");

export const aceitarAparelho = (impressao: string) =>
  invoke<void>("accept_device", { fingerprint: impressao });

export const recusarAparelho = (impressao: string) =>
  invoke<void>("reject_device", { fingerprint: impressao });

export const desistirDoEnvio = (chave: string) => invoke<void>("give_up_send", { key: chave });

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

// --- Família ----------------------------------------------------------------
// O código da raiz e as palavras-passe passam por aqui (texto pequeno); os
// ficheiros não: os seletores abrem-se no Rust, que lê e grava.

export type AdminVisto = { chave: string; nome: string; este: boolean };
export type PedidoVisto = {
  id: string;
  autor: string;
  visado: string;
  nome: string;
  cancelado: boolean;
  /** Já não pode valer: quem pediu ou o visado saiu entretanto. */
  nao_se_aplica: boolean;
  /** Horas que faltam para valer neste aparelho; `null` se já vale, foi cancelado ou não se aplica. */
  falta_horas: number | null;
  contra_mim: boolean;
};
export type Aparelho = {
  impressao: string;
  nome: string;
  este: boolean;
  /** O administrador cuja chave este aparelho guarda, se se sabe. */
  administra: string | null;
};
export type Linha = {
  /** Segundos desde 1970, pelo relógio de quem assinou. */
  quando: number;
  /** `null`: foi a raiz. */
  autor: string | null;
  acao:
    | "nomear"
    | "inscrever"
    | "revogar"
    | "validade"
    | "retirar"
    | "pedir_retirada"
    | "cancelar_retirada"
    | "desconhecida";
  alvo: string;
};
export type Painel = {
  familia: string;
  resta_dias: number | null;
  /** A lista expirou neste aparelho: os membros já não são aceites. */
  expirada: boolean;
  validade: number | null;
  administradores: AdminVisto[];
  /** Nomeados à espera de um lugar (raro); a raiz pode retirá-los. */
  reserva: AdminVisto[];
  pedidos: PedidoVisto[];
  /** No máximo 500. */
  membros: Aparelho[];
  /** Quantos membros há. */
  membros_total: number;
  /** No máximo 500; primeiro os que guardam uma chave de administração. */
  revogados: Aparelho[];
  /** Quantos revogados há. */
  revogados_total: number;
  /** Nenhum membro reconhece este aparelho: pode sair-se. */
  desconhecida: boolean;
  /** As linhas mais recentes (no máximo 200). */
  registo: Linha[];
  /** Quantas linhas tem o registo inteiro. */
  registo_total: number;
  administro: boolean;
};
export type ConviteVisto = {
  impressao: string;
  nome: string;
  numero_seguranca: string;
  /** O administrador cuja chave assinou o convite. */
  administrador: string;
  /** O início da raiz da família. */
  familia: string;
  /** Data (segundos) do ato mais recente da lista: velha pode ser uma cópia de antes. */
  atualizada: number;
};
export type VistaDaFamilia = {
  problema: string | null;
  painel: Painel | null;
  /** Convites por decidir (só sem família). */
  convites: ConviteVisto[];
};
/** De onde vem a raiz: o papel, ou o ficheiro já escolhido com `familiaAbrirFicheiro`. */
export type Raiz =
  | { tipo: "papel"; codigo: string }
  | { tipo: "ficheiro"; palavra_passe: string };

/** O código para passar a papel, e os dois grupos a pedir de volta. */
export type Codigo = { grupos: string[]; pedir: [number, number] };
export type Criada = { vista: VistaDaFamilia; aviso: string | null };
export type Quem = { nome: string; numero_seguranca: string };

export const familiaVista = () => invoke<VistaDaFamilia>("family_view");
/** Repara um familia.json com atos que não valem; devolve a vista e onde ficou a cópia. */
export const familiaReparar = () => invoke<[VistaDaFamilia, string]>("family_repair");
export const familiaComecar = () =>
  invoke<Codigo>("family_begin");
export const familiaConfirmar = (escritos: [string, string]) =>
  invoke<void>("family_confirm", { typed: escritos });
export const familiaSugerir = () => invoke<string>("family_suggest");
export const familiaAvaliar = (palavraPasse: string) =>
  invoke<string | null>("family_rate_password", { password: palavraPasse });
export const familiaDesistir = () => invoke<void>("family_give_up");
/** `null`: a pessoa desistiu do seletor e nada mudou. */
export const familiaCriar = (palavraPasse: string | null) =>
  invoke<Criada | null>("family_create", { password: palavraPasse });
/** `false`: a pessoa desistiu do seletor. */
export const familiaAbrirFicheiro = () => invoke<boolean>("family_open_file");
export const familiaNomearEste = (raiz: Raiz) => invoke<VistaDaFamilia>("family_appoint_this", { root: raiz });
export const familiaRetirar = (admin: string, raiz: Raiz | null) =>
  invoke<VistaDaFamilia>("family_remove", { admin, root: raiz });
export const familiaCancelar = (visado: string | null, raiz: Raiz | null) =>
  invoke<VistaDaFamilia>("family_cancel", { targetAdmin: visado, root: raiz });
export const familiaRevogar = (impressao: string) =>
  invoke<VistaDaFamilia>("family_revoke", { fingerprint: impressao });
/** Pelo nome ou pelo início da impressão, na lista inteira. */
export const familiaRevogarNome = (nome: string) =>
  invoke<VistaDaFamilia>("family_revoke_by_name", { name: nome });
export const familiaSair = () => invoke<VistaDaFamilia>("family_leave");
export const familiaValidade = (dias: number | null) =>
  invoke<VistaDaFamilia>("family_validity", { days: dias });
export const familiaAceitarConvite = (impressao: string) =>
  invoke<VistaDaFamilia>("family_accept_invitation", { fingerprint: impressao });
export const familiaRecusarConvite = (impressao: string) =>
  invoke<VistaDaFamilia>("family_reject_invitation", { fingerprint: impressao });
/** Quem está num destino, para comparar o número antes de o inscrever. */
export const familiaQuemE = (destino: Vizinho) =>
  invoke<Quem>("family_who_is", { destination: destino });
export const familiaInscrever = (destino: Vizinho, numero: string) =>
  invoke<VistaDaFamilia>("family_enroll", { destination: destino, number: numero });
