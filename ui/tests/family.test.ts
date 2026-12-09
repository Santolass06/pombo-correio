import assert from "node:assert/strict";
import { test } from "node:test";
import { dateOf, sentence as sentenceIn } from "../src/lib/family.ts";
import { texts } from "../src/lib/texts.ts";

const sentence = (l: Parameters<typeof sentenceIn>[0]) => sentenceIn(l, texts.family.log);

const line = (action: string, target: string, author: string | null = "Laptop") =>
  ({ when: 0, author: author, action: action, target: target }) as Parameters<typeof sentenceIn>[0];

test("each act in the log has its sentence", () => {
  assert.equal(sentence(line("appoint", "Tablet", null)), "the root appointed Tablet as admin");
  assert.equal(sentence(line("validity", "365")), "Laptop changed the validity to 365 days");
  assert.equal(sentence(line("validity", "never")), "Laptop made the list never expire");
  assert.equal(sentence(line("cancel_removal", "Tablet")), "Laptop cancelled the request against Tablet");
  assert.match(sentence(line("something_new", "")), /does not know/);
});

test("dates in UTC", () => {
  assert.equal(dateOf(0), "1970-01-01");
  assert.equal(dateOf(951_782_400), "2000-02-29");
});

test("an absurd instant, signed by another, does not break the date", () => {
  assert.equal(dateOf(18446744073709551615), "?");
  assert.equal(dateOf(253_402_300_799), "9999-12-31");
});
