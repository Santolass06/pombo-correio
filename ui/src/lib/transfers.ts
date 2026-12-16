import type { Event } from "./api";

export type Transfer = {
  key: string;
  id: string;
  outgoing: boolean;
  file: string;
  size: number;
  done: number;
  total: number;
  status: "running" | "kept" | "done" | "cancelled" | "failed";
  detail?: string;
  canOpen?: boolean;
  speed: number;
};

export type TransferEvent = Exclude<
  Event,
  | { kind: "reception" }
  | { kind: "destination" }
  | { kind: "alert" }
  | { kind: "to_confirm" }
  | { kind: "awaiting_acceptance" }
  | { kind: "request" }
  | { kind: "invitation" }
>;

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
          ? "Resumed: the earlier progress was kept"
          : e.previous_name
            ? `This device used to be called «${e.previous_name}»`
            : undefined,
    };
    const repeatedItem = (t: Transfer) =>
      t.key === e.key || (t.id === e.id && t.outgoing === e.outgoing && t.status !== "running");
    return { transfers: [fresh, ...list.filter((t) => !repeatedItem(t))] };
  }

  const transfers = list.map((t): Transfer => {
    if (t.key !== e.key) return t;
    const arrived = e.kind === "received" || e.kind === "sent";
    if (t.status === "done" || (t.status !== "running" && !arrived)) return t;
    switch (e.kind) {
      case "progress":
        return { ...t, done: e.done, speed: e.bytes_per_sec };
      case "received":
        return { ...t, status: "done", done: t.total, detail: e.path, canOpen: e.can_open };
      case "sent":
        return { ...t, status: "done", done: t.total };
      case "kept":
        return t.status === "running"
          ? { ...t, status: "kept", done: t.total, detail: "Kept at the relay: this device may be switched off" }
          : t;
      case "cancelled":
        return { ...t, status: "cancelled", detail: "Cancelled: what already arrived is kept" };
      case "failed":
        return { ...t, status: "failed", detail: e.error };
    }
  });

  if (e.kind === "failed" && !list.some((t) => t.key === e.key)) {
    return { transfers, notice: e.error };
  }
  return { transfers };
}
