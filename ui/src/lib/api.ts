// Boundary with Rust.
//
// None of these functions move file bytes. The Tauri IPC serializes
// everything to JSON, so the content always stays on the Rust side and only
// names, sizes and counts pass through here.

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { Reception } from "./reception";
export type { Reception };

export type Me = { name: string; safety_number: string; notices: string[] };

export type Neighbor = {
  name: string;
  address: string;
  fingerprint: string | null;
};

export type Event =
  | ({ kind: "reception" } & Reception)
  | {
      kind: "offer";
      /** Identifies the card. The `id` belongs to the content, and repeats. */
      key: string;
      id: string;
      outgoing: boolean;
      from: string;
      safety_number: string;
      file: string;
      size: number;
      previous_name: string | null;
      resume: number;
      total: number;
    }
  | { kind: "destination"; name: string; safety_number: string }
  | {
      /** A send stopped before going out: the destination's number still has to be compared. */
      kind: "to_confirm";
      key: string;
      name: string;
      safety_number: string;
      /** A device with this name was already confirmed, but with another key. */
      changed: boolean;
    }
  | {
      /** A send stopped before going out: the destination has not accepted this device yet. */
      kind: "awaiting_acceptance";
      key: string;
      name: string;
      /** This device's number, which the other side has in front of it to compare. */
      my_number: string;
    }
  | {
      /** A device not yet accepted wanted to send here. */
      kind: "request";
      fingerprint: string;
      name: string;
      safety_number: string;
      file: string;
      size: number;
    }
  | {
      kind: "progress";
      key: string;
      done: number;
      total: number;
      bytes: number;
      bytes_per_sec: number;
    }
  | { kind: "received"; key: string; path: string }
  | { kind: "sent"; key: string }
  | { kind: "cancelled"; key: string }
  | { kind: "failed"; key: string; error: string }
  | { kind: "alert"; text: string }
  /** A family invitation arrived: the Family tab shows it. */
  | { kind: "invitation"; name: string };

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
export type SharedItem = { uri: string; name: string };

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

export type AdminView = { key: string; name: string; this_one: boolean };
export type RequestView = {
  id: string;
  author: string;
  target_admin: string;
  name: string;
  cancelled: boolean;
  /** It can no longer take effect: the requester or the target left meanwhile. */
  not_applicable: boolean;
  /** Hours left before it takes effect on this device; `null` if it already does, was cancelled or does not apply. */
  hours_left: number | null;
  against_me: boolean;
};
export type Device = {
  fingerprint: string;
  name: string;
  this_one: boolean;
  /** The admin whose key this device holds, if known. */
  admin_of: string | null;
};
export type LogLine = {
  /** Seconds since 1970, by the signer's clock. */
  when: number;
  /** `null`: it was the root. */
  author: string | null;
  action:
    | "appoint"
    | "enroll"
    | "revoke"
    | "validity"
    | "remove"
    | "request_removal"
    | "cancel_removal"
    | "unknown";
  target: string;
};
export type Panel = {
  family: string;
  days_left: number | null;
  /** The list expired on this device: members are no longer accepted. */
  expired: boolean;
  validity: number | null;
  admins: AdminView[];
  /** Appointees waiting for a seat (rare); the root can remove them. */
  standby: AdminView[];
  requests: RequestView[];
  /** At most 500. */
  members: Device[];
  /** How many members there are. */
  members_total: number;
  /** At most 500; first those that hold an admin key. */
  revoked: Device[];
  /** How many revoked devices there are. */
  revoked_total: number;
  /** No member recognizes this device: it can leave. */
  unknown: boolean;
  /** The most recent lines (at most 200). */
  log: LogLine[];
  /** How many lines the whole log has. */
  log_total: number;
  i_administer: boolean;
};
export type InvitationView = {
  fingerprint: string;
  name: string;
  safety_number: string;
  /** The admin whose key signed the invitation. */
  admin: string;
  /** The start of the family root. */
  family: string;
  /** Date (seconds) of the list's most recent entry: an old one may be an earlier copy. */
  updated: number;
};
export type FamilyView = {
  problem: string | null;
  panel: Panel | null;
  /** Pending invitations (only without a family). */
  invitations: InvitationView[];
};
/** Where the root comes from: paper, or the file already chosen with `familyOpenFile`. */
export type Root =
  | { kind: "paper"; code: string }
  | { kind: "file"; password: string };

/** The code to put on paper, and the two groups to ask back. */
export type Code = { groups: string[]; ask: [number, number] };
export type Created = { view: FamilyView; notice: string | null };
export type Who = { name: string; safety_number: string };

export const familyView = () => invoke<FamilyView>("family_view");
/** Repairs a family.json with invalid entries; returns the view and where the copy went. */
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
