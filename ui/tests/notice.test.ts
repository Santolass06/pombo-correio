import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import type { About } from "../src/lib/api.ts";
import { noticeText } from "../src/lib/notice.ts";
import { portuguese } from "../src/lib/portuguese.ts";
import { english } from "../src/lib/texts.ts";

const said = (about: About, t: typeof english.notice) => noticeText({ kind: "notice", about, from: "Ana", file: "photo.jpg" }, t);

test("a notice names who wants to send, what arrived, and who may lead", () => {
  assert.deepEqual(said("wants_to_send", english.notice), ["«Ana» wants to send you a file", "photo.jpg"]);
  assert.deepEqual(said("arrived", english.notice), ["A file arrived", "photo.jpg"]);
  assert.deepEqual(said("family", english.notice), [english.notice.mayLead("Ana"), english.notice.mayLeadBody]);
});

test("Android and the desktop say the same in a notice", () => {
  for (const [folder, t] of [["values", english.notice], ["values-pt", portuguese.notice]] as const) {
    const xml = readFileSync(new URL(`../src-tauri/gen/android/app/src/main/res/${folder}/strings.xml`, import.meta.url), "utf8");
    const android = (name: string) => xml.match(new RegExp(`name="${name}">([^<]*)<`))?.[1].replace("%1$s", "Ana");
    assert.deepEqual(
      ["arrived", "wants_to_send", "may_lead", "may_lead_text"].map(android),
      [t.arrived, t.wantsToSend("Ana"), t.mayLead("Ana"), t.mayLeadBody],
    );
  }
});
