---
status: closed
---

# Tidying (design, 2026-12-03, branch `arrumacoes`)

Part of [S7](CONTEXT.md). (The names below are the ones of the time.)

The audit's small findings ([the audit findings](audit-findings.md)), plus
what was left to do in acceptance: the per-address limit.

**Per-address limit.** A request from someone not accepted costs the
receiver work before the refusal (checking the signature, opening the envelope,
decrypting and validating the manifest, so the card shows the file) and a card
in the window. The cap of 32 cards limits memory, not that work; a stranger's
invitation and an exchange from a non-member are the same.

- One bucket per connecting address (on IPv6, per /64: changing address
  within the same network is free): **10 requests, refilled at 1 every 6 s**.
- A request that ends **without accepted work** spends one: at the offer, the
  refusals before reserving (signature, envelope, manifest, not yet accepted,
  revoked); an invitation, always (the inviter is nobody to this device yet);
  an exchange that does not exchange (204) or is refused. An offer from an
  accepted device, and an exchange between members, do not spend.
- An empty bucket: refusal `cheio` (full, 503) **at the door, before any
  cryptography**. *(Before the cryptography, but not before the body nor a
  concurrent burst; it reserves at the door from the `arrumacoes` review on.)*
  There is no new code: an earlier app already understands `cheio`, and the
  text now says «busy — try again shortly».
- *What each side observes.* The sender: «the destination is busy», as with
  too many transfers; it tries again later and gets through. The receiver:
  nothing: no card or event beyond those the bucket let through. The price: an
  accepted device behind the same address as the attacker (guest NAT) also gets
  `cheio` while the bucket is empty.
- *If the connection dies halfway:* the bucket has charged, or not; neither
  side keeps anything else, and the sender concludes «failed», as before.
- Memory: at most 1024 addresses; when full, the buckets already full are
  forgotten first (they keep nothing), then the oldest. A monotonic clock.

**The others:**
- *descoberta-3, infra-docs-6:* `rede` stops writing to the terminal (the
  search by name printed «Looking for…»); the terminal says it itself. A test
  fails if a `println!` comes back.
- *descoberta-16:* the device name is cut at 63 bytes (without breaking
  characters) at the source and in the announcement: the mDNS library panics
  with 64 or more, and the device stopped being discovered without a warning.
- *enviar-8, descoberta-13, infra-docs-5:* a single port constant, in the
  terminal and the app. The test scripts keep their own (they test the port,
  they do not define it).
- *enviar-7:* the terminal's bar also closes when the transfer fails or is
  cancelled, and leaves the map.
- *android-4:* the FileProvider from Tauri's template goes (all external
  storage and the cache, unused). A test stops it from coming back with whole
  folders.
- *descoberta-11:* metrics with the folder `0700` and the file `0600` (also
  an earlier one), and rotation at 5 MiB (one earlier file stays). Names and
  addresses stay: they are the owner's, and that is what they are for.
- *descoberta-14, enviar-9:* the name on macOS already came from `scutil`
  (shared by the terminal and the app); the macOS paths are already in
  RUNNING.
- *receber-7:* anything with the final name (also a broken symbolic link) is
  a taken name: it moves to the next one, instead of failing forever.
- *receber-8:* publishing by hard link (atomic, without an empty marker);
  where there are none (Android, FAT), as before. Then the folder is synced.
- The receiver with the old list in memory (enrollment, «To do») was solved
  in the panel review (P1).

**How it ended (2026-12-03, branch `arrumacoes`).** Everything above, with
tests: `rede`'s contract without writing to the terminal, the cut name, the
dropped bar, the Android template without whole folders, the metrics'
permissions and rotation, the broken link on the final name, and the
per-address limit (unit and end to end: ten refusals, the 11th gets `cheio`
without reaching the window, and accepted offers do not spend).
- *On the way, `conduzir.py` stopped failing at random* (about 1 in 5).
  Three causes: `tauri-driver` reuses the connection to `WebKitWebDriver` and,
  if that one closed it, the request drops on being sent (it is repeated: it did
  not reach the app); the session requested before `WebKitWebDriver` was
  listening (its port is awaited); and typing into «Group 1» caught the «Group
  1x» field (exact label). Clicks and typing now go through the DOM. 12 of 12.
- *Where it is proven:* Linux, on one machine, on loopback. Publishing by
  hard link and the path without it (Android, FAT) were only tried on the
  first; Windows (where the metrics have no Unix mode) stays for the continuous
  integration at the end of the sprint. Clippy for Android arm64 passes.
