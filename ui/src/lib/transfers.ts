import type { Event } from "./api";
import { texts } from "./texts.ts";

export const open = (t: Transfer) => t.status === "running" || t.status === "waiting";

export type Transfer = {
  key: string;
  id: string;
  outgoing: boolean;
  file: string;
  size: number;
  done: number;
  total: number;
  status: "running" | "waiting" | "kept" | "done" | "cancelled" | "failed";
  detail?: string;
  canOpen?: boolean;
  speed: number;
};

export const percentage = (t: Transfer) => Math.round((t.done / Math.max(t.total, 1)) * 100);

export const secondsLeft = (t: Transfer) =>
  t.status === "running" && t.speed > 0 ? (t.size * (1 - t.done / Math.max(t.total, 1))) / t.speed : null;

export type TransferEvent = Exclude<
  Event,
  | { kind: "reception" }
  | { kind: "destination" }
  | { kind: "alert" }
  | { kind: "to_confirm" }
  | { kind: "awaiting_acceptance" }
  | { kind: "request" }
  | { kind: "invitation" }
  | { kind: "family" }
  | { kind: "notice" }
  | { kind: "update" }
  | { kind: "through_relay" }
  | { kind: "asked" }
  | { kind: "on_mobile_data" }
  | { kind: "ask_ended" }
>;

const waitingFor = (kind: "waiting" | "awaiting_answer") =>
  kind === "waiting" ? texts.transfer.waiting : texts.transfer.awaitingAnswer;

export function apply(
  list: Transfer[],
  e: TransferEvent,
): { transfers: Transfer[]; notice?: string } {
  if (e.kind === "offer") {
    const fresh: Transfer = {
      key: e.key,
      id: e.id,
      outgoing: e.outgoing,
      file: e.file,
      size: e.size,
      done: e.resume,
      total: e.total,
      status: "running",
      speed: 0,
      detail:
        e.resume > 0
          ? texts.transfer.resumed
          : e.previous_name
            ? texts.transfer.renamed(e.previous_name)
            : undefined,
    };
    const repeatedItem = (t: Transfer) =>
      t.key === e.key || (t.id === e.id && t.outgoing === e.outgoing && !open(t));
    return { transfers: [fresh, ...list.filter((t) => !repeatedItem(t))] };
  }

  if ((e.kind === "waiting" || e.kind === "awaiting_answer") && !list.some((t) => t.key === e.key)) {
    const fresh: Transfer = {
      key: e.key, id: "", outgoing: true, file: e.file, size: 0, done: 0, total: 0,
      status: "waiting", speed: 0, detail: waitingFor(e.kind),
    };
    return { transfers: [fresh, ...list] };
  }

  const transfers = list.map((t): Transfer => {
    if (t.key !== e.key) return t;
    const arrived = e.kind === "received" || e.kind === "sent";
    const undone = t.status === "kept" && (e.kind === "waiting" || e.kind === "awaiting_answer" || e.kind === "failed");
    if (t.status === "done" || (!open(t) && !arrived && !undone)) return t;
    switch (e.kind) {
      case "progress":
        return {
          ...t, status: "running", done: e.done, speed: e.bytes_per_sec,
          detail: t.status === "waiting" ? undefined : t.detail,
        };
      case "waiting":
      case "awaiting_answer":
        return { ...t, status: "waiting", speed: 0, detail: waitingFor(e.kind) };
      case "part_kept":
        return { ...t, status: "running", done: e.done, total: e.total, speed: 0, detail: texts.transfer.partKept(e.part, e.parts) };
      case "received":
        return { ...t, status: "done", done: t.total, detail: e.path, canOpen: e.can_open };
      case "sent":
        return { ...t, status: "done", done: t.total, detail: t.status === "kept" ? texts.transfer.collected : t.detail };
      case "kept":
        return { ...t, status: "kept", done: t.total, detail: texts.transfer.kept };
      case "cancelled":
        return { ...t, status: "cancelled", detail: texts.transfer.cancelled };
      case "failed":
        return { ...t, status: "failed", detail: e.error };
    }
  });

  if (e.kind === "failed" && !list.some((t) => t.key === e.key)) {
    return { transfers, notice: e.error };
  }
  return { transfers };
}
