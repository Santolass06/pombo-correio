---
status: closed
---

# The audit findings: where they go (reviewed on 2026-12-02)

Part of [S7](CONTEXT.md). Checked against the `main` code (`a1247f0`). The
details stay in the report, outside the repository. (The finding identifiers
are the report's.)

- **Already solved by Phase A:** UI-TAURI-1 (each card has its own key);
  exploits-1 and 5 (cancelling requires the transfer's session and, since the
  `cancelamento-assinado` branch, the other side's signature).
- **Solved by S7's design:** exploits-3 (acceptance on reception); receber-3
  and 4 (the pending offer waiting for the decision must close well, by code);
  descoberta-9, UI-TAURI-12 and 15 (the «already seen this device» becomes local
  trust, recorded only after acceptance); enviar-3 (validating the acceptance:
  the root, the chunk count and the session are already checked; missing is the
  signed receipt that tells «I already have everything» from a lie); enviar-11
  (the terminal's e2e covers the rejections by code); android-10 (clear text
  and cancellation: signed cancellation in S7, TLS in S8).
- **Before the vectors are fixed (end of S7):** CORE-5 (validate the identity
  on reading), CORE-7 (refuse low-order X25519 keys), CORE-11
  (`verify_strict`), CORE-9 (manifest limits in `core`), CORE-12 (vectors with
  more than one chunk), CORE-10 (wiping secrets from memory; it weighs more
  now, with the root key and the admin ones).
- **Writing to disk, together with the new local trust:** descoberta-7 and 8
  **done** on 2026-12-02 (`conhecidos.json` gave way to `destinos.json` and
  `aceites.json`, written like the identity: in one go, `0600`, without
  following symbolic links, read with a 1 MiB limit); receber-7 and 8 done in
  «Tidying» (publishing by hard link, and a broken link on the name moves to the
  next name).
- **Small tidying, on a separate branch in S7:** descoberta-3 and
  infra-docs-6 (`rede/` still writes to the terminal); descoberta-16 (limit the
  name's length); enviar-8, descoberta-13 and infra-docs-5 (a single port
  constant); enviar-7 (the terminal's bar); android-4 (remove the FileProvider,
  which is not used); descoberta-11 (metrics `0600`); descoberta-14 (name and
  folder on macOS: check whether enviar-9 already covered it).
- **At the end of S7, with the continuous integration:** infra-docs-2
  (format, `shellcheck`, dependency audit), 3 (actions pinned by commit), 4
  (minimum Rust version), 16 (Gradle checksum); android-9 (lint per API level).
- **S10 (everyday):** UI-TAURI-6, 7, 8, 9, 10, 13, 14, 16, 17; enviar-2 (its
  severity goes up when there is a queue and several destinations), 5, 10;
  receber-9 and 10; descoberta-10; android-6 (asking for notifications).
- **S16:** UI-TAURI-11 (accessibility and language).
- **Validation debt:** android-8 (to try on Android before 16).
- **Accepted:** android-7 (an S6 decision); CORE-13 (without a random
  generator, stopping is right); descoberta-5, 6 (link-local IPv6 and a repeated
  name, rare at home; reviewed if they show up); infra-docs-7, 8, 10, 11, 15
  (test scripts: fixed when touched). Already done: infra-docs-12, 13; 14 and 9
  are checked when touching the plan and Android.
- **The glib alert** (Dependabot): only on Linux, through Tauri's GTK 3,
  without a fix while Tauri does not move to GTK 4; our code does not use the
  affected part. It stays open and is reviewed every sprint.
