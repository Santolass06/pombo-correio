import { readFileSync } from "node:fs";

const SPOKEN = [
  "net/src/texts.rs",
  "net/src/family.rs",
  "net/src/guests.rs",
  "net/src/settings.rs",
  "net/src/data_dir.rs",
  "core/src/root.rs",
  "core/src/family.rs",
  "core/src/chunk.rs",
  "ui/src-tauri/src/lib.rs",
  "ui/src-tauri/src/family.rs",
  "ui/src-tauri/src/guests.rs",
  "ui/src-tauri/src/settings.rs",
  "ui/src-tauri/src/downloads.rs",
  "ui/src-tauri/src/updates.rs",
];
const NOT_FOR_A_PERSON = [/^import type/, /^\\n/, /^pombo[- ]/, /base64url/, /^unreadable body/, /^only on Android$/, /^the application did not start$/];

export function rustSentences(): string[] {
  const found = new Set<string>();
  for (const file of SPOKEN) {
    const whole = readFileSync(new URL(`../../${file}`, import.meta.url), "utf8");
    const code = whole
      .split("#[cfg(test)]\nmod ")[0]
      .replace(/(reason\s*=|\.expect\()\s*"[^"]*"/g, "")
      .replace(/\b(?:eprintln|println|assert\w*|panic|unreachable)!\([^;]*;/g, "");
    for (const [, literal] of code.matchAll(/"((?:[^"\\]|\\[\s\S])*)"/g)) {
      const sentence = literal.replace(/\\\n\s*/g, "").replace(/\\"/g, '"').replace(/\{[^{}]*\}/g, "{}");
      if (/[a-z]{2,} [a-z«{0-9]/.test(sentence) && !NOT_FOR_A_PERSON.some((n) => n.test(sentence))) found.add(sentence);
    }
  }
  return [...found];
}
