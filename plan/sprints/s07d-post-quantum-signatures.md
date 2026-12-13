---
description: every signature becomes hybrid ML-DSA-65 + Ed25519 (RFC 10073), the family list stays small and fast, the paper root corrects its own typos, and every device reinstalls once
status: closed
---

# S7d: post-quantum hybrid signatures

The why is in the [roadmap](../roadmap.md) («Post-quantum encryption»):
signatures cannot be harvested now and broken later, but the paper root and the
identities other devices confirmed live for years, and changing them after the
first real use would make everyone print the paper and confirm every device
again. Decided in the detail session of 2026-12-10.

## Decisions

| Decision | Choice | Consequence |
|---|---|---|
| Hybrid or ML-DSA alone | hybrid: both signatures must verify | a forgery needs ML-DSA and Ed25519 broken at once; the cost is size, not time (measured below) |
| Construction | Composite ML-DSA, [RFC 10073](https://www.rfc-editor.org/rfc/rfc10073), `id-MLDSA65-Ed25519-SHA512`, followed to the letter and checked with its Appendix E vectors | no combiner of our own; weak non-separability for both halves |
| Level | ML-DSA-65 | the same category as the ML-KEM-768 of S7c; the combination the RFC defines with Ed25519; ~30% larger than ML-DSA-44 |
| Signing | hedged (fresh randomness), as FIPS 204 recommends; deterministic only in the vector tests | a fault or a bad RNG does not leak the key the way a repeated nonce would |
| Library | `ml-dsa =0.1.3` (RustCrypto); `ed25519-dalek` 3 as today | both published advisories are fixed in this version; no independent audit, so the RFC vectors and a differential test against a second implementation are pieces of the sprint |
| Keys from one seed | each hybrid key is born from one 32-byte seed, expanded with BLAKE3 `derive_key` into an ML-DSA seed and an Ed25519 seed (RFC 10073 §3.1.1 allows it) | the paper root stays at 32 bytes; the identity file holds one master seed for its three keys |
| Authors in the list | an entry names its author by a 32-byte hash of the composite public key; the full key appears once, in the act that appoints it | an entry carries ~3.4 KB of signature instead of ~5.4 KB of signature and key |
| Encoding | binary fields in base64url instead of hexadecimal | about a third smaller than today on every key and signature |
| Presences | only the newest presence of each admin is kept | the list stops growing with time; the merge stays a join (property test) |
| Verifying the stored list | the list and the local wait/validity fields carry a seal (keyed BLAKE3, the key kept in `family-seal` beside the list and set aside with the identity); a good seal skips verification, a bad one verifies everything and starts the local wait again | opening the app does not verify thousands of signatures; a changed act, wait or validity is caught at once |
| Limits | at most 3000 acts per list; the delivery and list byte limits follow from it | the A10 verifies a full list from outside in under a second |
| Redundancy | the family list needs none (every member holds a copy, every act detects its own damage); the identity and the admin key keep the previous generation beside them; the paper root gets Reed-Solomon | a damaged file is restored, a few misread letters on paper correct themselves |
| Old identities and families | no migration, as in S7c: identity v4 is set aside, families start again | the single reinstall at the end of the sprint |
| Fixed vectors and the single reinstall | in this sprint, after the code | the formats are frozen once, with nobody using the app yet |

## Measured

Optimized build, 200 runs each, hedged signing, 600-byte message
(milliseconds, sign / verify):

| | laptop (i5-1335U) | A10 server | Android tablet (arm64) |
|---|---|---|---|
| ML-DSA-44 | 0.26 / 0.03 | 0.81 / 0.11 | 0.30–0.46 / 0.03–0.04 |
| ML-DSA-65 | 0.53 / 0.06 | 1.34 / 0.15 | 0.45–0.49 / 0.04–0.05 |
| Ed25519 | 0.04 / 0.07 | 0.05 / 0.13 | 0.02 / 0.04–0.05 |

Sizes (RFC 10073 Appendix A): composite public key 1984 B, composite
signature 3373 B (ML-DSA-65 3309 ‖ Ed25519 64).

## Design

**One signing type.** `core` gets one hybrid key type, used by the identity,
the root and the admin keys; nothing else in the code calls ML-DSA or Ed25519
directly (a `clippy.toml` `disallowed-methods` entry says where to go
instead). It signs `M' = Prefix ‖ Label ‖ len(ctx) ‖ ctx ‖ SHA-512(M)` with
ML-DSA (context = Label) and Ed25519, and returns `mldsaSig ‖ ed25519Sig`.
Our domains (`pombo-offer-v3`, `pombo-entry-v2`, …) go in `ctx`, so every
signature stays bound to what it is for. Verification checks lengths first,
then both halves, and only returns true if both pass. A public key whose
ML-DSA half has no high bits is refused: a key no KeyGen makes would let the
challenge cancel and the half be forged.

**Identity v5.** The file holds one 32-byte master seed and its checksum
(`pombo-identity-v5`). The Ed25519 seed, the ML-DSA seed and the X-Wing seed
come from it with three BLAKE3 contexts. `PublicIdentity` carries the
composite verifying key (1984 B) and the X-Wing key (1216 B); the fingerprint
and the safety number cover both. Discovery still announces only the short
fingerprint and fetches `/identity` over HTTP, so the larger key does not touch
the multicast packet. Saving keeps the previous file as `identity.prev` only when the
current reads; loading falls back to it when the checksum fails, and says so. A
missing current beside a `.prev` stops the start instead of creating another
identity, and a `.prev` of another identity is set aside.

**Root on paper v2.** Still 32 bytes, still Crockford base32. The check
letters become Reed-Solomon over GF(32), interleaved in three codewords of at
most 31 letters, so a smudged group spreads over the three. Each codeword
carries six parity letters (52 key letters + 18 = 70, the same length as
before), corrects up to two wrong letters and refuses up to four: the decoder
stops at two, below the code's capacity of three, so a word with three or four
errors is still at least three letters away from any other and is refused,
never «corrected» into another one. A whole smudged group, or any six letters
in a row, comes back. Where the device already
knows the family, the root public key derived from the code must match it.

**The family list.**

- `Entry { body, author: [u8; 32] hash, signature }`; `author` is resolved
  through the appointing acts already in the list, and the root's hash is known
  from the pin. An act whose author is unknown is refused before any signature
  is checked.
- Cheap checks run first (sizes, root, known authors, count), then signatures;
  the first bad signature stops the import.
- A presence older than another presence by the same author is dropped on
  merge. Nothing may refer to a presence (a test), so dropping one cannot leave
  a dangling reference. `merge(A, B) = compact(A ∪ B)` stays commutative,
  associative and idempotent (property test).
- The file on disk is the list, the local wait/validity fields and the seal.
  The seal covers all of them. A good seal loads without verifying; a bad or
  missing seal (copied from a backup, a new identity, a damaged file) verifies
  every act once, resets the local wait and validity, and writes a new seal, or
  falls into the existing «acts that do not apply» path.
- A damaged or missing `family-root` is not a reason to trust a file from
  another family: a damaged pin is reported and the repair writes it from the
  verified list; a missing pin is pinned only on the first join.

**Nothing depends on the bytes of a signature.** Composite ML-DSA is not
strongly unforgeable (RFC 10073 §9.2.2): from two signatures of the same
message, a third valid one can be built by mixing halves. Today the reception
session id is cut from the offer's signature; it moves to a random nonce the
sender puts inside the signed offer. A guard refuses new uses of
`signature[..]` as an identifier. The nonces of the offers already taken are
kept in `seen-offers` beside `received`, so a restart does not take an old
offer again.

**Failure paths and pre-mortem.**

- *Mixed versions:* an S7c binary meets an S7d one. The protocol version goes
  to 5; each side refuses the other with the existing «different version»
  message, never a half-understood signature.
- *A list from outside full of junk:* refused at the cheap checks, or at the
  first bad signature; at most 3000 verifications, under the existing rate
  limit.
- *The seal key changes* (`family-seal` is set aside with the identity): one
  full verification, then a new seal.
- *The identity file is damaged:* `identity.prev` is used only if it belongs to
  the same identity, and the app says so; if the current is missing beside a
  `.prev`, the start stops instead of creating another identity; a `.prev` of
  another identity is set aside. If both are damaged, the existing «set aside
  and start again» path.
- *Paper code with too many errors:* refused, asking to check it letter by
  letter (the parity no longer points at one group); never a wrong root
  accepted.
- *The connection dies mid-exchange:* nothing changes from S7c; a list is
  applied whole or not at all.
- *A future break of ML-DSA:* the Ed25519 half still holds against classical
  attackers; the signature carries the algorithm in its label, so a new
  combination is a new version, not an improvisation.

## Pieces

- [x] The hybrid key type in `core`, checked against the RFC 10073 Appendix E
  vectors for `id-MLDSA65-Ed25519-SHA512` (verify the given signature, sign and
  verify again with the given key); a test that a signature with either half
  swapped, cut or zeroed fails.
- [x] A differential test: ML-DSA-65 (and ML-KEM-768, left over from S7c)
  against a second implementation, on the same seeds and messages.
- [x] The lint that sends every signing call through the hybrid type.
- [x] Identity v5 from one master seed, with `identity.prev`; tests for the
  fallback, the checksum, the set-aside of v4, a missing current beside a
  `.prev`, a `.prev` of another identity and a FIFO at `.prev`.
- [x] Every signing domain moved to the hybrid type, versioned (`-v2`/`-v3`),
  protocol version 5; a test per message that a signature for one domain does
  not verify in another.
- [x] The session id from a signed nonce; the guard against signature bytes as
  identifiers.
- [x] The family list: authors by hash, base64url, compacted presences,
  cheap checks first, 3000 acts; property tests for the merge, a test that a
  dangling author is refused before any signature is checked.
- [x] The seal on the list and the wait/validity fields; tests that a flipped
  byte or a changed wait is caught, that a good seal skips verification, that a
  foreign or missing seal verifies everything and starts the wait again.
- [x] The admin key with its previous generation beside it.
- [x] Paper root v2 with interleaved Reed-Solomon; tests that a smudged group
  and scattered errors up to the limit are corrected, and that more are refused
  rather than miscorrected.
- [x] The S7 gate in Lean: the family merge proved commutative, associative
  and idempotent, compaction proved free to run on either side first, and no
  act other than a presence ever lost; tied to `List::merge` by
  `the_merge_agrees_with_the_lean_model` on 300 deterministic lists
  ([proofs/](../../proofs/README.md)). The gate fails without `lake` and on a
  `sorry` anywhere in the build; the CI installs Lean.
- [x] Metrics: app start with a full list, a full exchange, signing an offer,
  on the A10 and on Android, compared with S7c. **A10 done** (2026-12-10):
  `scripts/metrics.py`, the S7c binary against S7d's, 7 interleaved pairs,
  200 MiB, medians: receiver ready 0.00 / 0.01 s, a small file by address
  0.06 / 0.07 s, by name 3.06 / 3.07 s, large file 72.5 / 72.3 MB/s; the
  resend lies between 2.9 and 8.9 s in both. A full list of 3000 acts
  (`core/examples/full_list.rs`): 14 MiB on the wire, every signature checked
  in 893 ms on the A10 (213 ms on the laptop), merged in 13 ms; signing one act
  1.75 ms. The resend's two levels are the disk: the receiver waits in
  `fsync`, the CPU time does not change, and a synced `dd` alone swings the
  same way. The resend also carries the whole file again, since the receiver
  only notices at the end that it already has it. **Android done**
  (2026-12-13, an arm64 tablet with Android 16): 200 MiB received over Wi-Fi at
  30 MB/s; cold start 208 ms, the same as the S7b build beside it (medians of
  11 interleaved starts, both compiled the same way by Android; right after an
  install a start takes about 45 ms more); every signature of a full list
  checked in 397 ms, signing one act 0.8 ms. Not measured: the app's start
  with a full list in place, and an S7c build on Android.
- [x] Fixed compatibility vectors for every format (identity, offer, envelope,
  list, paper code), checked in a test.
- [x] The single reinstall and the validation between machines, on Linux and
  Android. Windows and macOS move to the next sprint, by the owner's decision
  (2026-12-13).

## How it ended

Closed on 2026-12-13 by the owner's decision, with Windows and macOS proven
only by the CI: their validation on real devices is still owed. The A10 needs
no reinstall (it keeps no identity; the scripts use temporary folders) and the
laptop has no installed app.

Between machines on 2026-12-13, a Linux x64 laptop and an Android 16 tablet
over Wi-Fi, with the S7d review in: `scripts/android.sh` (acceptance,
discovery, 200 MiB, screen off, the app killed and the Wi-Fi cut halfway, both
resumed) and `scripts/android-send.sh` (a photo and a video with location, by
the picker and by the share sheet), ALL GOOD.

Between machines on 2026-12-10, Linux x64 to Linux x64 over the home LAN:
`scripts/processes.sh --remote` to the A10 (kills, resumes, simultaneous
sends, discovery and send by name), ALL GOOD, before and after AUD-P18; the
metrics above.

The S7d review (2026-12-12) found, on `21a72ce`, an old `identity.prev` that
could come back after a new identity, a FIFO at `identity.prev` that blocked
the save, an all-zero ML-DSA half accepted and forged, an offer replayed
after a restart, a seal that did not cover the local wait, a damaged
`family-root` that trusted a foreign file, a Lean gate that could be skipped,
and Portuguese left in tests. The fixes went in with three corrections: the
Lean gate builds with `--wfail`, because it looked for the `sorry` warning with
the wrong quotes; the seen offers are saved off the async threads; and only
folders the app creates get an owner-only mode. Mutation testing on what the
review changed: 70 mutants, 52 caught, 18 that do not compile, none survived.
The report is outside the repository.

Proven so far on this machine (Linux x64), on loopback and through the
simulated network: `scripts/test.sh` whole, the Lean gate
(`scripts/lean.sh`), and the fuzz targets for 30 s each. Linux arm64 was proven
between machines in [S7e](s07e-proof-of-quality.md). The iPhone waits for S9.
