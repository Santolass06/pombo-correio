import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

const conf = JSON.parse(
  readFileSync(new URL("../src-tauri/tauri.conf.json", import.meta.url), "utf8"),
);
const csp: Record<string, string> = conf.app.security.csp ?? {};

test("the published app only runs what it ships with", () => {
  assert.equal(csp["default-src"], "'self'");
  assert.equal(csp["script-src"], "'self'");
  assert.equal(csp["object-src"], "'none'");
  for (const [directive, sources] of Object.entries(csp)) {
    assert.doesNotMatch(sources, /\*|unsafe-eval|https:/, directive);
  }
});

test("it only talks to the app's own bridge", () => {
  assert.equal(csp["connect-src"], "ipc: http://ipc.localhost");
});
