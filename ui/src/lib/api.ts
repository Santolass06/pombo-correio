// Boundary with Rust.
//
// None of these functions move file bytes. The Tauri IPC serializes
// everything to JSON, so the content always stays on the Rust side and only
// names, sizes and counts pass through here.

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { Reception } from "./reception";
export type { Reception };

export type Me = { nome: string; numero_seguranca: string };

export type Neighbor = {
  nome: string;
  endereco: string;
  impressao: string | null;
};

export type Event =
  | ({ tipo: "rececao" } & Reception)
  | {
      tipo: "oferta";
      /** Identifies the card. The `id` belongs to the content, and repeats. */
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
      /** A send stopped before going out: the destination's number still has to be compared. */
      tipo: "por_confirmar";
      chave: string;
      nome: string;
      numero_seguranca: string;
      /** A device with this name was already confirmed, but with another key. */
      mudou: boolean;
    }
  | {
      /** A send stopped before going out: the destination has not accepted this device yet. */
      tipo: "a_espera_de_aceitacao";
      chave: string;
      nome: string;
      /** This device's number, which the other side has in front of it to compare. */
      meu_numero: string;
    }
  | {
      /** A device not yet accepted wanted to send here. */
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
  /** A family invitation arrived: the Family tab shows it. */
  | { tipo: "convite"; nome: string };

export const identity = () => invoke<Me>("identity");
export const receptionState = () => invoke<Reception>("reception_state");
export const devices = () => invoke<Neighbor[]>("devices");

/// The whole destination goes, not just the name: the address that already
/// came from the list saves Rust the network search before each send.
export const sendFile = (file: string, destination: Neighbor) =>
  invoke<void>("send_file", { file, destination });

/// On Android the file picker opens on the Rust side (it returns a
/// content:// URI, not a path), so sending is a command of its own.
export const sendAndroid = (destination: Neighbor) =>
  invoke<void>("send_android", { destination });

/// A file another app shared here through the share sheet.
export type SharedItem = { uri: string; nome: string };

/// What another app shared here since the last question. Consumes: the
/// answer only comes once, because the URI is not valid outside this app
/// session.
export const pendingShare = () => invoke<SharedItem[]>("pending_share");

export const sendShared = (destination: Neighbor, files: SharedItem[]) =>
  invoke<void>("send_shared", { destination, files });

/// The Android WebView identifies itself in the user agent; enough to pick
/// the right send path without one more platform plugin.
export const isAndroid = () => /Android/i.test(navigator.userAgent);

export const cancel = (key: string) => invoke<void>("cancel", { key });

/// Resumes a waiting send. The destination's number, when there is one, goes
/// back: Rust checks it against the identity the destination presents in the
/// new send, not the one it showed before.
export const resumeSend = (key: string, number: string | null) =>
  invoke<void>("resume_send", { key, number });

/// What waits for a person (sends and requests), for the notices given before
/// the window was listening, or before reloading.
export const pending = () => invoke<Event[]>("pending");

export const acceptDevice = (fingerprint: string) =>
  invoke<void>("accept_device", { fingerprint });

export const rejectDevice = (fingerprint: string) =>
  invoke<void>("reject_device", { fingerprint });

export const giveUpSend = (key: string) => invoke<void>("give_up_send", { key });

export const onEvent = (f: (e: Event) => void) =>
  listen<Event>("pombo", (m) => f(m.payload));

/// Sizes in units a person reads without counting zeros.
export function readableSize(bytes: number): string {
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

// --- Family -------------------------------------------------------------------
// The root code and passwords pass through here (small text); files do not:
// the pickers open in Rust, which reads and writes.

export type AdminView = { chave: string; nome: string; este: boolean };
export type RequestView = {
  id: string;
  autor: string;
  visado: string;
  nome: string;
  cancelado: boolean;
  /** It can no longer take effect: the requester or the target left meanwhile. */
  nao_se_aplica: boolean;
  /** Hours left before it takes effect on this device; `null` if it already does, was cancelled or does not apply. */
  falta_horas: number | null;
  contra_mim: boolean;
};
export type Device = {
  impressao: string;
  nome: string;
  este: boolean;
  /** The admin whose key this device holds, if known. */
  administra: string | null;
};
export type LogLine = {
  /** Seconds since 1970, by the signer's clock. */
  quando: number;
  /** `null`: it was the root. */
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
export type Panel = {
  familia: string;
  resta_dias: number | null;
  /** The list expired on this device: members are no longer accepted. */
  expirada: boolean;
  validade: number | null;
  administradores: AdminView[];
  /** Appointees waiting for a seat (rare); the root can remove them. */
  reserva: AdminView[];
  pedidos: RequestView[];
  /** At most 500. */
  membros: Device[];
  /** How many members there are. */
  membros_total: number;
  /** At most 500; first those that hold an admin key. */
  revogados: Device[];
  /** How many revoked devices there are. */
  revogados_total: number;
  /** No member recognizes this device: it can leave. */
  desconhecida: boolean;
  /** The most recent lines (at most 200). */
  registo: LogLine[];
  /** How many lines the whole log has. */
  registo_total: number;
  administro: boolean;
};
export type InvitationView = {
  impressao: string;
  nome: string;
  numero_seguranca: string;
  /** The admin whose key signed the invitation. */
  administrador: string;
  /** The start of the family root. */
  familia: string;
  /** Date (seconds) of the list's most recent entry: an old one may be an earlier copy. */
  atualizada: number;
};
export type FamilyView = {
  problema: string | null;
  painel: Panel | null;
  /** Pending invitations (only without a family). */
  convites: InvitationView[];
};
/** Where the root comes from: paper, or the file already chosen with `familyOpenFile`. */
export type Root =
  | { tipo: "papel"; codigo: string }
  | { tipo: "ficheiro"; palavra_passe: string };

/** The code to put on paper, and the two groups to ask back. */
export type Code = { grupos: string[]; pedir: [number, number] };
export type Created = { vista: FamilyView; aviso: string | null };
export type Who = { nome: string; numero_seguranca: string };

export const familyView = () => invoke<FamilyView>("family_view");
/** Repairs a familia.json with invalid entries; returns the view and where the copy went. */
export const familyRepair = () => invoke<[FamilyView, string]>("family_repair");
export const familyBegin = () =>
  invoke<Code>("family_begin");
export const familyConfirm = (typed: [string, string]) =>
  invoke<void>("family_confirm", { typed });
export const familySuggest = () => invoke<string>("family_suggest");
export const familyRatePassword = (password: string) =>
  invoke<string | null>("family_rate_password", { password });
export const familyGiveUp = () => invoke<void>("family_give_up");
/** `null`: the person gave up on the picker and nothing changed. */
export const familyCreate = (password: string | null) =>
  invoke<Created | null>("family_create", { password });
/** `false`: the person gave up on the picker. */
export const familyOpenFile = () => invoke<boolean>("family_open_file");
export const familyAppointThis = (root: Root) => invoke<FamilyView>("family_appoint_this", { root });
export const familyRemove = (admin: string, root: Root | null) =>
  invoke<FamilyView>("family_remove", { admin, root: root });
export const familyCancel = (targetAdmin: string | null, root: Root | null) =>
  invoke<FamilyView>("family_cancel", { targetAdmin, root });
export const familyRevoke = (fingerprint: string) =>
  invoke<FamilyView>("family_revoke", { fingerprint });
/** By name or by the start of the fingerprint, in the whole list. */
export const familyRevokeByName = (name: string) =>
  invoke<FamilyView>("family_revoke_by_name", { name });
export const familyLeave = () => invoke<FamilyView>("family_leave");
export const familyValidity = (days: number | null) =>
  invoke<FamilyView>("family_validity", { days });
export const familyAcceptInvitation = (fingerprint: string) =>
  invoke<FamilyView>("family_accept_invitation", { fingerprint });
export const familyRejectInvitation = (fingerprint: string) =>
  invoke<FamilyView>("family_reject_invitation", { fingerprint });
/** Who is at a destination, to compare the number before enrolling it. */
export const familyWhoIs = (destination: Neighbor) =>
  invoke<Who>("family_who_is", { destination });
export const familyEnroll = (destination: Neighbor, number: string) =>
  invoke<FamilyView>("family_enroll", { destination, number });
