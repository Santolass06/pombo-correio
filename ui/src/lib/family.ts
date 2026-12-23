import type { FamilyView, LogLine, RequestView } from "./api";
import type { texts } from "./texts";

export function sentence(l: LogLine, t: typeof texts.family.log): string {
  const who = l.author ?? t.root;
  switch (l.action) {
    case "appoint":
      return t.appoint(who, l.target);
    case "enroll":
      return t.enroll(who, l.target);
    case "revoke":
      return t.revoke(who, l.target);
    case "validity":
      return l.target === "never" ? t.neverExpires(who) : t.validity(who, l.target);
    case "relay":
      return l.target === "none" ? t.noRelay(who) : t.relay(who, l.target);
    case "remove":
      return t.remove(who, l.target);
    case "request_removal":
      return t.requestRemoval(who, l.target);
    case "cancel_removal":
      return t.cancelRemoval(who, l.target);
    case "members_suspend":
      return l.target === "on" ? t.membersSuspend(who) : t.onlyAdminsSuspend(who);
    case "promote":
      return t.promote(who, l.target);
    case "substitute":
      return l.target === "none" ? t.noSubstitute(who) : t.substitute(who, l.target);
    case "take_over":
      return t.takeOver(l.target);
    case "hand_over":
      return t.handOver(who, l.target);
    default:
      return t.unknown(who);
  }
}

export function planned(x: RequestView, t: typeof texts.family): string {
  switch (x.asked) {
    case "promotion":
      return t.promotion(x.author, x.name);
    case "naming":
      return t.naming(x.author, x.name, x.days ?? 0);
    case "taking_over":
      return t.takingOver(x.name);
    default:
      return t.request(x.author, x.name);
  }
}

export function news(view: FamilyView, t: typeof texts.family): string[] {
  const p = view.panel;
  if (!p) return [];
  const plans = p.requests.filter((x) => x.asked !== "removal").map((x) => `${planned(x, t)}: ${t.hoursLeft(x.hours_left ?? 0)}.`);
  const asks = p.i_administer ? p.asks.map((a) => t.asksToLead(a.name)) : [];
  return [...plans, ...asks, ...(p.expires_soon ? [t.validity.soon(p.days_left ?? 0)] : [])];
}

export function dateOf(seconds: number): string {
  const d = new Date(seconds * 1000);
  return Number.isNaN(d.getTime()) ? "?" : d.toISOString().slice(0, 10);
}

export type FamilyStep = "start" | "code" | "confirm" | "file";
export type FamilyScreen = "no_family" | "root_code" | "confirm_paper" | "password" | "panel" | "unknown" | "problem";

const creating: Record<FamilyStep, FamilyScreen> = {
  start: "no_family",
  code: "root_code",
  confirm: "confirm_paper",
  file: "password",
};

export function familyScreen(view: FamilyView | null, step: FamilyStep): FamilyScreen {
  if (view?.panel) return view.panel.unknown ? "unknown" : "panel";
  if (view?.problem) return "problem";
  return creating[step];
}
