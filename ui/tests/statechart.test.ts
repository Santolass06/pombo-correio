import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { merge, type Reception } from "../src/lib/reception.ts";
import { apply, type Transfer, type TransferEvent } from "../src/lib/transfers.ts";
import { familyScreen, type FamilyStep } from "../src/lib/family.ts";
import type { FamilyView, Panel } from "../src/lib/api.ts";

const plan = readFileSync(new URL("../../plan/statechart.md", import.meta.url), "utf8");

function diagram(heading: string): [string, string, string][] {
  const section = plan.split(/^## /m).find((s) => s.startsWith(heading));
  assert.ok(section, `no section «${heading}» in plan/statechart.md`);
  const body = section.split("```mermaid")[1].split("```")[0];
  return [...body.matchAll(/^\s*(\S+) --> (\S+)(?:: (\S+))?\s*$/gm)].map((m) => [m[1], m[2], m[3] ?? ""]);
}

const transferEvents: Record<string, TransferEvent> = {
  offer: { kind: "offer", key: "k", id: "f", outgoing: false, from: "Laptop", safety_number: "1", file: "f.bin", size: 10, previous_name: null, resume: 0, total: 4 },
  progress: { kind: "progress", key: "k", done: 2, total: 4, bytes: 5, bytes_per_sec: 1 },
  received: { kind: "received", key: "k", path: "/x", can_open: false },
  sent: { kind: "sent", key: "k" },
  kept: { kind: "kept", key: "k" },
  waiting: { kind: "waiting", key: "k", file: "f.bin" },
  awaiting_answer: { kind: "awaiting_answer", key: "k", file: "f.bin" },
  part_kept: { kind: "part_kept", key: "k", part: 1, parts: 2, done: 2, total: 4 },
  cancelled: { kind: "cancelled", key: "k" },
  failed: { kind: "failed", key: "k", error: "dropped" },
};

function card(status: Transfer["status"]): Transfer[] {
  return [{ key: "k", id: "f", outgoing: false, file: "f.bin", size: 10, done: 0, total: 4, status, speed: 0 }];
}

test("the transfer card does what the drawing says, and nothing more", () => {
  const edges = diagram("A transfer card");
  assert.ok(edges.length > 5);
  for (const [from, to, event] of edges) {
    const before = from === "[*]" ? [] : card(from as Transfer["status"]);
    const after = apply(before, transferEvents[event]).transfers.find((t) => t.key === "k");
    assert.equal(after?.status, to, `${from} --${event}--> ${to}`);
  }
  const states = new Set(edges.flatMap(([a, b]) => [a, b]).filter((s) => s !== "[*]"));
  for (const state of states) {
    for (const event of Object.keys(transferEvents)) {
      if (edges.some(([a, , e]) => a === state && e === event)) continue;
      const after = apply(card(state as Transfer["status"]), transferEvents[event]).transfers[0];
      assert.equal(after.status, state, `${state} --${event}--> changed, and the drawing has no arrow`);
    }
  }
});

const receptions: Record<string, Reception> = {
  starting: { state: "starting" },
  listening: { state: "listening", port: 53318, announced: true },
  failed: { state: "failed", error: "port in use" },
};

test("reception does what the drawing says, and nothing more", () => {
  const edges = diagram("Reception");
  for (const [from, to, event] of edges) {
    if (from === "[*]") continue;
    assert.equal(merge(receptions[from], receptions[event]).state, to, `${from} --${event}--> ${to}`);
  }
  for (const from of Object.keys(receptions)) {
    for (const event of Object.keys(receptions)) {
      if (edges.some(([a, , e]) => a === from && e === event)) continue;
      assert.equal(merge(receptions[from], receptions[event]).state, from, `${from} --${event}--> changed, and the drawing has no arrow`);
    }
  }
});

type FamilyInputs = { view: FamilyView | null; step: FamilyStep };
const panel = (unknown: boolean) => ({ unknown }) as unknown as Panel;
const withPanel = (unknown: boolean): FamilyView => ({ problem: null, panel: panel(unknown), invitations: [] });
const empty: FamilyView = { problem: null, panel: null, invitations: [] };

const familyStarts: Record<string, FamilyInputs> = {
  no_family: { view: empty, step: "start" },
  root_code: { view: empty, step: "code" },
  confirm_paper: { view: empty, step: "confirm" },
  password: { view: empty, step: "file" },
  panel: { view: withPanel(false), step: "start" },
  unknown: { view: withPanel(true), step: "start" },
  problem: { view: { problem: "family.json", panel: null, invitations: [] }, step: "start" },
};

const familyEvents: Record<string, (i: FamilyInputs) => FamilyInputs> = {
  create: (i) => ({ ...i, step: "code" }),
  written: (i) => ({ ...i, step: "confirm" }),
  confirmed: (i) => ({ ...i, step: "file" }),
  created: () => ({ view: withPanel(false), step: "start" }),
  joined: () => ({ view: withPanel(false), step: "start" }),
  changed: (i) => ({ ...i, view: withPanel(false) }),
  unrecognised: (i) => ({ ...i, view: withPanel(true) }),
  left: () => ({ view: empty, step: "start" }),
  unreadable: (i) => ({ ...i, view: { problem: "family.json", panel: null, invitations: [] } }),
};

test("the family tab shows what the drawing says", () => {
  const edges = diagram("The family page");
  assert.ok(edges.length >= 9);
  for (const [from, to, event] of edges) {
    if (from === "[*]") {
      assert.equal(familyScreen(null, "start"), to);
      continue;
    }
    const start = familyStarts[from];
    assert.ok(start, `no starting inputs for ${from}`);
    assert.equal(familyScreen(start.view, start.step), from, `${from} is not what its inputs show`);
    const move = familyEvents[event];
    assert.ok(move, `no event ${event}`);
    const after = move(start);
    assert.equal(familyScreen(after.view, after.step), to, `${from} --${event}--> ${to}`);
  }
});
