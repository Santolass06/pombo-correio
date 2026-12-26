import type { Language } from "./texts";
import { Channel, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { Reception } from "./reception";
export type { Reception };

export type Me = { name: string; safety_number: string; notices: string[] };

export type Theme = "system" | "light" | "dark";

export type Neighbor = {
  name: string;
  address: string;
  fingerprint: string | null;
  member: string | null;
  away: boolean;
};

export type About = "wants_to_send" | "arrived" | "over" | "family";
export type Event =
  | ({ kind: "reception" } & Reception)
  | {
      kind: "offer";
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
      kind: "to_confirm";
      key: string;
      name: string;
      safety_number: string;
      changed: boolean;
    }
  | {
      kind: "awaiting_acceptance";
      key: string;
      name: string;
      my_number: string;
    }
  | {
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
  | { kind: "received"; key: string; path: string; can_open: boolean }
  | { kind: "sent"; key: string }
  | { kind: "on_mobile_data"; key: string; name: string; file: string; size: number }
  | { kind: "asked"; id: string; name: string; file: string; size: number }
  | { kind: "ask_ended"; id: string }
  | { kind: "update" }
  | { kind: "notice"; about: About; from: string; file: string }
  | { kind: "awaiting_answer"; key: string; file: string }
  | { kind: "through_relay" }
  | { kind: "waiting"; key: string; file: string }
  | { kind: "part_kept"; key: string; part: number; parts: number; done: number; total: number }
  | { kind: "kept"; key: string }
  | { kind: "cancelled"; key: string }
  | { kind: "failed"; key: string; error: string }
  | { kind: "alert"; text: string }
  | { kind: "invitation"; name: string }
  | { kind: "family" };

export const identity = () => invoke<Me>("identity");
export const startFailure = () => invoke<string | null>("start_failure");
export const receptionState = () => invoke<Reception>("reception_state");
export const devices = () => invoke<Neighbor[]>("devices");

export const sendFile = (file: string, destination: Neighbor) =>
  invoke<void>("send_file", { file, destination });

export const sendAndroid = (destination: Neighbor) =>
  invoke<void>("send_android", { destination });

export type SharedItem = { uri: string; name: string };

export const pendingShare = () => invoke<SharedItem[]>("pending_share");

export const sendShared = (destination: Neighbor, files: SharedItem[]) =>
  invoke<void>("send_shared", { destination, files });

export const openReceived = (key: string) => invoke<void>("open_received", { key });

export const isAndroid = () => /Android/i.test(navigator.userAgent);

export const cancel = (key: string) => invoke<void>("cancel", { key });

export const resumeSend = (key: string, number: string | null) =>
  invoke<void>("resume_send", { key, number });

export const pending = () => invoke<Event[]>("pending");
export const screenReady = () => invoke<void>("screen_ready");

export const acceptDevice = (fingerprint: string) =>
  invoke<void>("accept_device", { fingerprint });

export const olderNumbers = (name: string, number: string) =>
  invoke<string[]>("older_numbers", { name, number });
export const forgetDevice = (number: string) => invoke<void>("forget_device", { number });

export const rejectDevice = (fingerprint: string) =>
  invoke<void>("reject_device", { fingerprint });

export type Answer = "yes" | "yes_for_a_while" | "no";
export const answerAsk = (id: string, answer: Answer) => invoke<void>("answer_ask", { id, answer });

export type Person = {
  fingerprint: string;
  name: string;
  member: boolean;
  without_asking: boolean;
  blocked: boolean;
};
export type SettingsView = {
  set_up: boolean;
  person: string;
  shown_as: string;
  language: Language;
  theme: Theme;
  large_text: boolean;
  simple_mode: boolean;
  hidden: boolean;
  mobile_data: boolean;
  notices: boolean;
  keep_receiving: boolean;
  look_for_updates: boolean;
  install_updates: boolean;
  folder: string | null;
  people: Person[];
};
export type Change =
  | { kind: "set_up" }
  | { kind: "large_text"; on: boolean }
  | { kind: "person"; name: string }
  | { kind: "language"; language: Language }
  | { kind: "theme"; theme: Theme }
  | { kind: "simple_mode"; on: boolean }
  | { kind: "hidden"; on: boolean }
  | { kind: "mobile_data"; on: boolean }
  | { kind: "notices"; on: boolean }
  | { kind: "keep_receiving"; on: boolean }
  | { kind: "look_for_updates"; on: boolean }
  | { kind: "install_updates"; on: boolean }
  | { kind: "usual_folder" }
  | { kind: "without_asking"; fingerprint: string; on: boolean }
  | { kind: "blocked"; fingerprint: string; on: boolean };

export const settings = () => invoke<SettingsView>("settings");
export const changeSetting = (to: Change) => invoke<SettingsView>("change_setting", { to });

export const chooseFolder = (place: string | null) => invoke<SettingsView>("choose_folder", { place });

export type Storage = { total: number; unfinished: number };
export const storage = () => invoke<Storage>("storage");
export const clearUnfinished = () => invoke<Storage>("clear_unfinished");

export const giveUpSend = (key: string) => invoke<void>("give_up_send", { key });

export type Newer = { version: string; notes: string; installs: boolean; stage: "offered" | "downloading" | "waiting" };
export type UpdatesView = { possible: boolean; newer: Newer | null };
const updatesNow = () => invoke<UpdatesView>("updates");
export const updates = async (): Promise<UpdatesView> => (isAndroid() ? { possible: false, newer: null } : updatesNow());
export const installUpdate = () => invoke<void>("install_update");
export const updateLater = () => invoke<void>("update_later");

export const showNotice = (title: string, body: string) => invoke<void>("show_notice", { title, body });

export const onEvent = (f: (e: Event) => void) =>
  listen<Event>("pombo", (m) => f(m.payload));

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

export type AdminView = { key: string; name: string; this_one: boolean };
export type RequestView = {
  id: string;
  author: string;
  target_admin: string;
  name: string;
  cancelled: boolean;
  not_applicable: boolean;
  hours_left: number | null;
  against_me: boolean;
  asked: "removal" | "promotion" | "naming" | "taking_over";
  days: number | null;
  can_stop: boolean;
};
export type Device = {
  fingerprint: string;
  name: string;
  this_one: boolean;
  admin_of: string | null;
  suspended: { by: (string | null)[]; since: number; can_lift: boolean } | null;
  let_in_by: string | null;
};
export type LogLine = {
  when: number;
  author: string | null;
  action:
    | "appoint"
    | "enroll"
    | "revoke"
    | "validity"
    | "relay"
    | "remove"
    | "request_removal"
    | "cancel_removal"
    | "members_suspend"
    | "promote"
    | "substitute"
    | "take_over"
    | "hand_over"
    | "unknown";
  target: string;
};
export type Panel = {
  family: string;
  days_left: number | null;
  expired: boolean;
  validity: number | null;
  relay: { address: string; safety_number: string } | null;
  code_for_relay: string;
  admins: AdminView[];
  standby: AdminView[];
  requests: RequestView[];
  substitute: { name: string; days: number; this_one: boolean } | null;
  asks: { fingerprint: string; name: string }[];
  i_may_ask: boolean;
  i_may_take_over: boolean;
  expires_soon: boolean;
  members: Device[];
  members_total: number;
  revoked: Device[];
  revoked_total: number;
  unknown: boolean;
  log: LogLine[];
  log_total: number;
  i_administer: boolean;
  i_may_suspend: boolean;
  i_may_let_in: boolean;
  members_suspend: boolean;
};
export type InvitationView = {
  fingerprint: string;
  name: string;
  safety_number: string;
  admin: string | null;
  family: string;
  updated: number;
};
export type FamilyView = {
  problem: string | null;
  panel: Panel | null;
  invitations: InvitationView[];
};
export type Root =
  | { kind: "paper"; code: string }
  | { kind: "file"; password: string };

export type Code = { groups: string[]; ask: [number, number] };
export type Created = { view: FamilyView; notice: string | null };
export type Who = { name: string; safety_number: string };

export const familyView = () => invoke<FamilyView>("family_view");
export const familyRepair = () => invoke<[FamilyView, string]>("family_repair");
export const familyBegin = () =>
  invoke<Code>("family_begin");
export const familyConfirm = (typed: [string, string]) =>
  invoke<void>("family_confirm", { typed });
export const familySuggest = () => invoke<string>("family_suggest");
export const familyRatePassword = (password: string) =>
  invoke<string | null>("family_rate_password", { password });
export const familyGiveUp = () => invoke<void>("family_give_up");
export const familyCreate = (password: string | null) =>
  invoke<Created | null>("family_create", { password });
export const familyOpenFile = () => invoke<boolean>("family_open_file");
export const familyAppointThis = (root: Root) => invoke<FamilyView>("family_appoint_this", { root });
export const familyRemove = (admin: string, root: Root | null) =>
  invoke<FamilyView>("family_remove", { admin, root: root });
export const familyCancel = (targetAdmin: string | null, root: Root | null) =>
  invoke<FamilyView>("family_cancel", { targetAdmin, root });
export const familyRevoke = (fingerprint: string) =>
  invoke<FamilyView>("family_revoke", { fingerprint });
export const familyRevokeByName = (name: string) =>
  invoke<FamilyView>("family_revoke_by_name", { name });
export const familyApprove = (fingerprint: string) =>
  invoke<FamilyView>("family_approve", { fingerprint });
export const familyAsk = () => invoke<FamilyView>("family_ask");
export const familyPromote = (fingerprint: string) =>
  invoke<FamilyView>("family_promote", { fingerprint });
export const familySubstitute = (fingerprint: string | null, days: number) =>
  invoke<FamilyView>("family_substitute", { fingerprint, days });
export const familyTakeOver = () => invoke<FamilyView>("family_take_over");
export const familyHandOver = (root: Root | null) =>
  invoke<FamilyView>("family_hand_over", { root });
export const familyStop = (request: string) =>
  invoke<FamilyView>("family_stop", { request });
export const familySuspend = (fingerprint: string) =>
  invoke<FamilyView>("family_suspend", { fingerprint });
export const familyLift = (fingerprint: string, root: Root | null) =>
  invoke<FamilyView>("family_lift", { fingerprint, root });
export const familyMembersSuspend = (on: boolean) =>
  invoke<FamilyView>("family_members_suspend", { on });
export const familyLeave = () => invoke<FamilyView>("family_leave");
export const familyValidity = (days: number | null) =>
  invoke<FamilyView>("family_validity", { days });

export type GuestState = "open" | "collected" | "expired" | "too_many_tries" | "served_too_much";
export type GuestLink = {
  number: string;
  file: string;
  size: number;
  has_pin: boolean;
  whole: boolean;
  state: GuestState;
  link: string | null;
  seconds_left: number;
  opened: boolean;
};
export type Fresh = { number: string; pin: string | null };

export const guestLinks = (ask: boolean) => invoke<GuestLink[]>("guest_links", { ask });
export const guestMake = (file: string | null, withPin: boolean, onProgress: (percent: number) => void) =>
  invoke<Fresh | null>("guest_make", { file, withPin, progress: new Channel<number>(onProgress) });
export const guestStop = () => invoke<void>("guest_stop");
export const guestCancel = (number: string) => invoke<GuestLink[]>("guest_cancel", { number });

export const familyRelayWho = (address: string) => invoke<Who>("family_relay_who", { address });

export const familyRelay = (address: string | null, number: string) =>
  invoke<FamilyView>("family_relay", { address, number });
export const familyAcceptInvitation = (fingerprint: string) =>
  invoke<FamilyView>("family_accept_invitation", { fingerprint });
export const familyRejectInvitation = (fingerprint: string) =>
  invoke<FamilyView>("family_reject_invitation", { fingerprint });
export const familyWhoIs = (destination: Neighbor) =>
  invoke<Who>("family_who_is", { destination });
export const familyEnroll = (destination: Neighbor, number: string) =>
  invoke<FamilyView>("family_enroll", { destination, number });
