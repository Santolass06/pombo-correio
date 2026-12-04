// The family log as sentences. Outside the component so it has a test.

import type { LogLine } from "./api";
import type { texts } from "./texts";

/** The sentence of a log line, with the texts of language `t`. */
export function sentence(l: LogLine, t: typeof texts.family.log): string {
  const who = l.autor ?? t.root;
  switch (l.acao) {
    case "nomear":
      return t.appoint(who, l.alvo);
    case "inscrever":
      return t.enroll(who, l.alvo);
    case "revogar":
      return t.revoke(who, l.alvo);
    case "validade":
      return l.alvo === "nunca" ? t.neverExpires(who) : t.validity(who, l.alvo);
    case "retirar":
      return t.remove(who, l.alvo);
    case "pedir_retirada":
      return t.requestRemoval(who, l.alvo);
    case "cancelar_retirada":
      return t.cancelRemoval(who, l.alvo);
    default:
      return t.unknown(who);
  }
}

/** The date (UTC) of an instant in seconds, YYYY-MM-DD; "?" if it is not a
 * date that can be shown (the instant comes signed by another device). */
export function dateOf(seconds: number): string {
  const d = new Date(seconds * 1000);
  return Number.isNaN(d.getTime()) ? "?" : d.toISOString().slice(0, 10);
}
