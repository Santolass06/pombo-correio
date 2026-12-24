import assert from "node:assert/strict";
import { test } from "node:test";
import {
  apply,
  percentage,
  secondsLeft,
  type TransferEvent,
  type Transfer,
} from "../src/lib/transfers.ts";

const offer = (id: string, resume = 0, key = id, outgoing = false): TransferEvent => ({
  kind: "offer", key: key, id, outgoing: outgoing, from: "Laptop", safety_number: "1 2 3", file: `${id}.bin`,
  size: 10, previous_name: null, resume: resume, total: 4,
});
const progress = (key: string): TransferEvent =>
  ({ kind: "progress", key: key, done: 2, total: 4, bytes: 5, bytes_per_sec: 100 });
const finals: ((id: string) => TransferEvent)[] = [
  (key) => ({ kind: "received", key: key, path: "/x", can_open: false }),
  (key) => ({ kind: "sent", key: key }),
  (key) => ({ kind: "cancelled", key: key }),
  (key) => ({ kind: "failed", key: key, error: "dropped" }),
  (key) => ({ kind: "kept", key: key }),
];

const run = (events: TransferEvent[]) => {
  let list: Transfer[] = [];
  const notices: string[] = [];
  for (const e of events) {
    const r = apply(list, e);
    list = r.transfers;
    if (r.notice) notices.push(r.notice);
  }
  return { list, notices };
};

test("each final event closes the card, with or without progress before", () => {
  for (const end of finals) {
    for (const middle of [[], [progress("a")]]) {
      const { list } = run([offer("a"), ...middle, end("a")]);
      assert.notEqual(list[0].status, "running", end("a").kind);
    }
  }
});

test("only a file the device can open gets the button", () => {
  const ended = (can_open: boolean) =>
    run([offer("a"), { kind: "received", key: "a", path: "Downloads/a.bin", can_open }]).list[0];
  assert.equal(ended(true).canOpen, true);
  assert.equal(ended(false).canOpen, false);
  assert.equal(run([offer("a"), finals[1]("a")]).list[0].canOpen, undefined);
});

test("late progress does not reopen a closed card", () => {
  for (const end of finals) {
    const { list } = run([offer("a"), end("a"), progress("a")]);
    assert.notEqual(list[0].status, "running", end("a").kind);
  }
});

test("repeating the offer replaces the card instead of duplicating it", () => {
  const { list } = run([offer("a"), finals[3]("a"), offer("a", 2)]);
  assert.equal(list.length, 1);
  assert.equal(list[0].status, "running");
  assert.equal(list[0].done, 2);
  assert.match(list[0].detail ?? "", /Resumed/);
});

test("the same content going to two destinations is two cards", () => {
  const { list } = run([
    offer("a", 0, "send-1", true),
    offer("a", 0, "send-2", true),
    progress("send-1"),
    finals[2]("send-2"),
  ]);
  assert.deepEqual(
    list.map((t) => [t.key, t.status, t.done]),
    [["send-2", "cancelled", 0], ["send-1", "running", 2]],
  );
});

test("sending and receiving the same content do not replace each other", () => {
  const { list } = run([offer("a", 0, "reception-a"), finals[0]("reception-a"), offer("a", 0, "send-1", true)]);
  assert.equal(list.length, 2);
});

test("repeating a send replaces the finished card, and only that one", () => {
  const { list } = run([
    offer("a", 0, "send-1", true),
    offer("a", 0, "send-2", true),
    finals[3]("send-1"),
    offer("a", 0, "send-3", true),
  ]);
  assert.deepEqual(list.map((t) => t.key), ["send-3", "send-2"]);
});

test("a failure without a transfer goes to the notice and leaves cards alone", () => {
  const { list, notices } = run([offer("a"), { kind: "failed", key: "send-9", error: "no destination" }]);
  assert.deepEqual(notices, ["no destination"]);
  assert.equal(list[0].status, "running");
});

test("in random sequences, no card stays open after its end", () => {
  let seed = 7;
  const random = (n: number) => (seed = (seed * 48271) % 2147483647) % n;
  for (let round = 0; round < 2000; round++) {
    const events: TransferEvent[] = [];
    const open = new Map<string, boolean>();
    for (let i = 0; i < 12; i++) {
      const id = "abc"[random(3)];
      const kind = random(3);
      if (kind === 0) {
        events.push(offer(id));
        open.set(id, true);
      } else if (kind === 1) {
        events.push(progress(id));
      } else {
        events.push(finals[random(finals.length)](id));
        if (open.has(id)) open.set(id, false);
      }
    }
    const { list } = run(events);
    assert.equal(list.length, open.size);
    for (const t of list) {
      assert.equal(t.status === "running", open.get(t.id), JSON.stringify(events));
    }
  }
});

test("a send with nobody to reach shows a card that waits, and the offer takes its place", () => {
  const waiting: TransferEvent = { kind: "waiting", key: "s1", file: "film.mkv" };
  const alone = run([waiting, waiting]);
  assert.deepEqual(alone.list.map((t) => [t.status, t.file, t.outgoing]), [["waiting", "film.mkv", true]]);
  const reached = run([waiting, offer("a", 0, "s1", true)]);
  assert.deepEqual(reached.list.map((t) => [t.status, t.total]), [["running", 4]]);
  const dropped = run([offer("a", 0, "s1", true), progress("s1"), waiting]);
  assert.deepEqual([dropped.list[0].status, dropped.list[0].done], ["waiting", 2]);
  const again = run([offer("a", 0, "s1", true), waiting, progress("s1")]);
  assert.deepEqual([again.list[0].status, again.list[0].detail], ["running", undefined]);
});

test("between parts the card says to keep this device on", () => {
  const { list } = run([offer("a"), { kind: "part_kept", key: "a", part: 1, parts: 2, done: 2, total: 4 }]);
  assert.match(list[0].detail ?? "", /Part 1 of 2.*keep this device on/);
});

test("a kept file says it was collected, or why it was not", () => {
  const kept = [offer("a"), finals[4]("a")];
  const collected = run([...kept, finals[1]("a")]).list[0];
  assert.deepEqual([collected.status, collected.detail], ["done", "The other device collected it from the relay"]);
  const lost = run([...kept, finals[3]("a")]).list[0];
  assert.deepEqual([lost.status, lost.detail], ["failed", "dropped"]);
});

test("the time left comes from what is missing and the speed, and is not invented without one", () => {
  const moving = { size: 900_000_000, done: 50, total: 100, status: "running", speed: 5_000_000 } as Transfer;
  assert.equal(secondsLeft(moving), 90);
  assert.equal(secondsLeft({ ...moving, speed: 0 }), null);
  assert.equal(secondsLeft({ ...moving, status: "waiting" }), null);
  assert.equal(percentage({ ...moving, done: 0, total: 0 }), 0);
});
