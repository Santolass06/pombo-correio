import type { Event } from "./api";
import type { english } from "./texts";

export function noticeText(e: Extract<Event, { kind: "notice" }>, t: typeof english.notice): [string, string] {
  if (e.about === "family") return [t.mayLead(e.from), t.mayLeadBody];
  return [e.about === "arrived" ? t.arrived : t.wantsToSend(e.from), e.file];
}
