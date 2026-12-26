import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { portuguese, sentences } from "../src/lib/portuguese.ts";
import { english, said, speak, texts } from "../src/lib/texts.ts";
import { rustSentences } from "./sentences.ts";

type Leaf = [string, unknown];
const leaves = (o: object, at = ""): Leaf[] =>
  Object.entries(o).flatMap(([k, v]) => (typeof v === "object" && v !== null ? leaves(v, `${at}${k}.`) : [[at + k, v] as Leaf]));

test("the system's language is followed, and a choice wins over it", () => {
  assert.equal(speak("system", "pt-BR"), "pt-PT");
  assert.equal(texts.asked.yes, portuguese.asked.yes);
  assert.equal(speak("english", "pt-PT"), "en");
  assert.equal(texts.asked.yes, english.asked.yes);
  assert.equal(speak("portuguese", "en-US"), "pt-PT");
  assert.equal(speak("system", "de-DE"), "en");
});

test("every sentence Rust says to a person has its translation", () => {
  const known = rustSentences();
  assert.ok(known.length > 150, `only ${known.length} sentences were found in Rust`);
  assert.deepEqual(known.filter((s) => !(s in sentences)), []);
});

test("a translation keeps every blank of the sentence", () => {
  const blanks = (s: string) => s.split("{}").length;
  assert.deepEqual(Object.entries(sentences).filter(([en, pt]) => blanks(en) !== blanks(pt)), []);
});

test("both catalogues have the same texts, and none is left out", () => {
  const [en, pt] = [leaves(english), leaves(portuguese)];
  assert.deepEqual(pt.map(([k]) => k).sort(), en.map(([k]) => k).sort());
  const same = new Set(en.filter(([k, v]) => typeof v === "string" && pt.some(([q, w]) => q === k && w === v)).map(([k]) => k));
  assert.deepEqual([...same], ["family.relay.title"]);
});

test("an error is translated with its context and what it names, and what is unknown stays", () => {
  speak("portuguese", "");
  assert.equal(said("could not save the settings: disk full"), `${sentences["could not save the settings"]}: disk full`);
  assert.equal(
    said("not enough space for «a: b {}.jpg»: free 12 MB more and ask for it again"),
    sentences["not enough space for «{}»: free {} MB more and ask for it again"].replace("{}", () => "a: b {}.jpg").replace(/\{\}(?= MB)/, "12"),
  );
  assert.equal(said("this device left the family; it is not written over"), sentences["{}; it is not written over"].replace("{}", sentences["this device left the family"]));
  assert.equal(said("/home/ana/Photos/x.jpg"), "/home/ana/Photos/x.jpg");
  speak("english", "");
  assert.equal(said("cancelled"), "cancelled");
});

test("the components hold no text of their own", () => {
  for (const file of ["App.svelte", "lib/Family.svelte", "lib/Guests.svelte", "lib/Settings.svelte"]) {
    const markup = readFileSync(new URL(`../src/${file}`, import.meta.url), "utf8")
      .replace(/<script[\s\S]*?<\/script>|<style[\s\S]*?<\/style>/g, "")
      .replace(/=>/g, "");
    const loose = [...markup.matchAll(/>([^<>{}]*[A-Za-z]{3,}[^<>{}]*)</g)].map((m) => m[1].trim());
    const quoted = [...markup.matchAll(/["`]([A-Z][a-z]+[^"`]*)["`]/g)].map((m) => m[1]);
    assert.deepEqual([...loose, ...quoted].filter((s) => s !== "Pombo-Correio" && !s.startsWith("pombo-relay")), [], file);
  }
});
