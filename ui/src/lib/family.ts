import type { LogLine } from "./api";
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
    case "remove":
      return t.remove(who, l.target);
    case "request_removal":
      return t.requestRemoval(who, l.target);
    case "cancel_removal":
      return t.cancelRemoval(who, l.target);
    default:
      return t.unknown(who);
  }
}

export function dateOf(seconds: number): string {
  const d = new Date(seconds * 1000);
  return Number.isNaN(d.getTime()) ? "?" : d.toISOString().slice(0, 10);
}
