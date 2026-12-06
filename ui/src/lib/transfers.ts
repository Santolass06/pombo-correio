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
          ? "Retomada — o progresso anterior foi mantido"
          : e.previous_name
            ? `Este aparelho chamava-se «${e.previous_name}»`
            : undefined,
    };
    // Repeating replaces the already finished card of the same content and
    // direction; a running one is another transfer, and stays.
    const repeatedItem = (t: Transfer) =>
      t.key === e.key || (t.id === e.id && t.outgoing === e.outgoing && t.status !== "running");
    return { transfers: [fresh, ...list.filter((t) => !repeatedItem(t))] };
  }

  const transfers = list.map((t): Transfer => {
    if (t.key !== e.key) return t;
    switch (e.kind) {
      case "progress":
        return { ...t, done: e.done, speed: e.bytes_per_sec };
      case "received":
        return { ...t, status: "done", done: t.total, detail: e.path };
      case "sent":
        return { ...t, status: "done", done: t.total };
      case "cancelled":
        return { ...t, status: "cancelled", detail: "Cancelado — o que já passou fica guardado" };
      case "failed":
        return { ...t, status: "failed", detail: e.error };
    }
  });

  // A failure before any transfer exists (an unreachable destination, for
  // instance) has nothing to attach to, and is shown separately.
  if (e.kind === "failed" && !list.some((t) => t.key === e.key)) {
    return { transfers, notice: e.error };
  }
  return { transfers };
}
