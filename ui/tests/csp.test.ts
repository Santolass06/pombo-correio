// Sem política de conteúdos, um texto injetado na janela podia correr e, pela
// ponte, ler e enviar ficheiros.

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

const conf = JSON.parse(
  readFileSync(new URL("../src-tauri/tauri.conf.json", import.meta.url), "utf8"),
);
const csp: Record<string, string> = conf.app.security.csp ?? {};

test("a app publicada só corre o que traz consigo", () => {
  assert.equal(csp["default-src"], "'self'");
  assert.equal(csp["script-src"], "'self'");
  assert.equal(csp["object-src"], "'none'");
  for (const [diretiva, fontes] of Object.entries(csp)) {
    assert.doesNotMatch(fontes, /\*|unsafe-eval|https:/, diretiva);
  }
});

test("só se fala com a ponte da própria app", () => {
  assert.equal(csp["connect-src"], "ipc: http://ipc.localhost");
});
