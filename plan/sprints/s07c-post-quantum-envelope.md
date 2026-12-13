---
description: the envelope moves to X-Wing (X25519 + ML-KEM-768), the offer signs everything it carries, and each device starts again with a new identity
status: closed
---

# S7c: post-quantum hybrid envelope

The why is in the [roadmap](../roadmap.md) («Post-quantum encryption»).
Decided in the detail session of 2026-12-06/07, with an external review of the
construction and the integration (outside the repository) that ran the
draft's vectors, tried to break X-Wing and proved each hardening below in a
prototype.

## Decisions

| Decision | Choice | Consequence |
|---|---|---|
| Construction | X-Wing, draft-connolly-cfrg-xwing-kem-11, no combiner of our own | protects against a break of X25519 or of the classical analysis of ML-KEM; not against a break of ML-KEM |
| Library | `x-wing =0.1.1` (RustCrypto), features `getrandom` and `zeroize`; `ml-kem >= 0.3.4` in the lockfile | the README says «draft 06», but the three draft-11 vectors match; the exact version has no audit (the pre-release ones had) |
| Draft, not RFC | go ahead; update when versions come out, look for an alternative if there is a vulnerability | the envelope and the offer carry a version and the KEM identifier, to change without improvising |
| Old identities and families | no migration: a new identity, families and accepted devices start again | the cleanest; nobody uses the app day to day yet |
| Envelope v1 | refused, with no reading path | a single version in the code |
| Offer | signed in full (below) | locks downgrades and replays, in the same cut |
| Forward secrecy | outside S7c, written in [ideas.md](../ideas.md) | whoever one day steals a device's seed opens what they recorded before |
| Level | ML-KEM-768, X-Wing's | moving to 1024 or another family is a new envelope version |
| ML-DSA signatures | its own sprint (S7d), before fixing the vectors and the first real use | two cuts in a row, with nobody using the app |
| The S7/S7b review | fixed on top of `s7c`, merged together with S7c (2026-12-09) | the findings S7c removes (old migration, old `trusted`/`destinations`) are not fixed twice |
| Language | everything in the repository in English (2026-12-09) | a guard keeps Portuguese from coming back |

## Design

**Identity v4.** The file keeps 32 bytes of Ed25519 and 32 of the X-Wing seed
(a new seed, never the old X25519), with the checksum `pombo-identity-v4`.
`PublicIdentity` carries the X-Wing key (1216 bytes, in hexadecimal, with the
length checked on reading). The fingerprint and the safety number cover all of
it. The receiver's public key is validated once, when reading the identity:
the X25519 half must be canonical (below p, bit 255 zero) and not of low
order. It is kept already validated, and the envelope only accepts the
validated key (a type, not a convention). `shared_key` and the static DH go.

**Start-up with old data.** A v3 identity, a family, the accepted devices and
the confirmations are set aside (`*.pre-s7c`), and a v4 identity is created.
The window and the terminal say so, as in S7b. Reading v2 and v3 no longer
exists in the code.

**Envelope v2.**
- `seal`: encapsulates against the validated key; the secret comes wrapped in
  a type that is wiped when it goes out of use and whose `Debug` does not show
  it.
- The wrapping key derives with BLAKE3 `derive_key("pombo-envelope-v2")` from
  secret ‖ hash of the receiver's key ‖ context (`file` or `list`).
- The ciphertext has exactly 1120 bytes, guaranteed by the type.
- The XChaCha20-Poly1305 AAD is version ‖ KEM identifier ‖ hash of the
  receiver's key ‖ context.
- `open`: always the strict variant, which refuses a low-order X25519. Any
  failure gives the same error, `not_for_me`, like an envelope for another
  device.
- The expanded ML-KEM key is kept with the identity, so each opening does not
  expand it again.

**Offer v2.** The offer carries in the clear the hash of the receiver's key
(`to`): an offer for another device gives `not_for_me` with no further work.
The signature covers `"pombo-offer-v2\0" ‖ version ‖ sender's fingerprint ‖
envelope version ‖ "XWING-MLKEM768" ‖ hash of the receiver's key ‖ context ‖
ciphertext ‖ nonce ‖ wrapped key ‖ reply port ‖ sealed manifest`, with the
variable-length fields preceded by their length, and it is checked before
opening the envelope. The Merkle root does not go in separately: it is inside
the sealed manifest, which the receiver only sees after opening, and the seal
already covers it. The family list (`EncryptedList`) carries a second
signature, `envelope_signature`, over `"pombo-list-v2\0" ‖ fingerprint ‖ the
same envelope record ‖ sealed list`, checked before opening.

**What each side observes.** The same as today. A device with the earlier
version gets `different_version` (426); the window says to update the older
one.

**Failures.**
- Damaged ciphertext, or one for another device: ML-KEM returns a wrong key
  (implicit rejection), the AEAD fails, and the answer is `not_for_me`.
- A low-order X25519 in the ciphertext: refused by the strict variant. In a
  destination's key: refused when reading the identity, and nothing is sent.
- A key or ciphertext with the wrong length: refused when reading the JSON.
- An offer with the version, KEM, envelope or port swapped: the signature does
  not match (`invalid_signature`), and the envelope is not even opened.
- Many offers to burn CPU: the per-address limit already stops them before
  opening; with the expanded key kept, each opening costs as much as ML-KEM.

**Pre-mortem:** if the connection dies halfway through the offer, nothing
changes. The envelope travels whole in the offer, and resuming reopens it as
today.

## Pieces

- [x] dependencies pinned (`x-wing =0.1.1`, `ml-kem` 0.3.7 in the lockfile); test: the 3 draft-11 vectors in `core` (`xwing::tests`). `getrandom`'s `wasm_js` waits for S9, when `core` builds for WASM
- [x] types `XWingPublic` (validated), `XWingSecret` (strict, expanded, wiped), `XWingCiphertext` and `Secret` in `core/src/xwing.rs`; tests: low order and non-canonical refused, redacted `Debug`, implicit rejection
- [x] hexadecimal serde with checked length for 1216 and 1120 bytes; tests: round trip, wrong length refused
- [x] identity v4 and the start-up that sets the old data aside (`DataDir::open`); tests: an earlier identity set aside with what depended on it and a notice, a damaged current identity stops the start-up without being set aside; `scripts/drive.py` confirms the notice and the explanation in the window
- [x] envelope v2 with the context and the AAD; tests: round trip, another recipient, swapped context, each field changed, old version refused
- [x] offer v2 and the list signed in full; tests: each changed field refuses, an offer for another device seen before opening, the list's envelope swapped or forged refused
- [x] ML-KEM checked against another implementation: X-Wing rebuilt from `libcrux-ml-kem` and `libcrux-sha3` (dev-dependencies) gives the same public key and opens both ways (`xwing::tests::against_libcrux`); the review also matched the ML-KEM half against OpenSSL 4.1.1
- [x] `cargo audit` and `cargo deny` in `scripts/test.sh` and in the CI (`deny.toml`; the unmaintained `chrono` comes through Tauri, accepted warning)
- [x] compatibility vectors: moved to S7d, which changes the identity, the offer and the list again and fixes every format once
- [x] `scripts/metrics.py` before and after, the pre-S7c binary against the current one, interleaved, on the A10 (7 pairs, 200 MiB): receiver ready 0.00–0.01 s, a small file by address 0.05 s, by name ~3.1 s in both; large file and resend are bimodal in **both** versions (~32 or ~74 MB/s; ~3 or ~7.3 s), so S7c changes nothing a person feels. On the laptop the throughput swings from 9 to 325 MB/s between runs of the same binary, too noisy to compare. The two fixed levels of the resend are an open finding (below)
- [ ] proposals to `x-wing`, checked in the 0.1.1 source: `encapsulate_deterministic` public without `hazmat` (and hidden from the docs even with it), `sha3`/`shake` states and seed buffers not wiped (the `zeroize` feature does not forward to them), the README on draft 06 while its vectors are draft-11, `getrandom`'s `wasm_js` on WASM; the text waits for approval before it is published
- [x] the S7/S7b review findings that survive S7c (AUD-P1 to P4, P7, P9 to P14, P16, P18 to P22): atomic writes through `core::regular`, `set_aside` that never replaces a copy, `open_with` that refuses a FIFO, the start-up failure shown in the window, `Trusted`/`Destinations` merged with the file, timers in `timing.ts`, the layer and comment guards, the family drawing read by a test
- [x] everything in the repository in English (AUD-P23): code, texts a person reads, tests, scripts, `plan/`; the `portuguese` guard

## Open findings

- The resend of a file that already arrived takes ~3 s or ~7.3 s, and the large-file throughput ~32 or ~74 MB/s, with the same binary on the same machine, before and after S7c. Two fixed levels point to a waiting interval, not to the work; to look into in S7d's metrics piece.

## The review and what it changed

The external review of `703e240` (outside the repository, 2026-12-10) found
no break in the envelope and two data losses in the migration. Each finding
below is fixed on this branch with a test that fails without the fix.

| Finding | Fix | Test |
|---|---|---|
| S7C-P0: an `identidade` left beside a current v4 set the v4, the family and the accepted devices aside | only the files with pre-S7b names are set aside | `an_old_name_left_beside_the_current_identity_never_costs_the_current_one` |
| S7C-P1: a v4 with one byte changed in its header passed for an older identity and was replaced | an older format is recognised by its own layout and checksum; anything else is damaged and stops the start | `a_current_identity_damaged_in_its_header_is_damaged_never_older` |
| S7C-P2 (AUD-P14): v3 and v4 answered `/identity` with shapes the other could not parse | the route is `/v4/identity`: both sides see a 404 and say «update» | `another_version_404_says_so` |
| S7C-P3: the same signed offer was taken twice | the receiver remembers the last 4096 offers (Ed25519 gives one signature per offer) | `the_same_signed_offer_is_taken_once` |
| S7C-P4 (AUD-P23): Portuguese the guard did not know | the words join the guard with a self-test; every string found is in English | `scripts/guards.py --self-test` |
| S7C-P5: the `offer` fuzz target did not build | it follows `Envelope::open` with its `Context` | `scripts/test.sh --fuzz` |
| S7C-P6: the `Acceptance` was not authenticated | the destination signs it over the offer; the sender refuses another signer or another offer | `an_acceptance_that_does_not_match_the_offer_or_its_signer_is_rejected` |
| S7C-P7: an all-zero ML-KEM vector was accepted | refused | `an_all_zero_ml_kem_half_is_refused` |
| S7C-P9: answers read without a limit | `body_within`/`json_within`, and clippy refuses the unbounded reads | `an_endless_answer_is_cut_at_the_limit` |
| AUD-P8: comments in the Gradle script | they became names; a guard reads our `.kts` | `gradle_comments` |

What was left open, decided on 2026-12-10 (the owner asked for the best
choice on what is known):

- **`x-wing =0.1.1` and `ml-kem` 0.3.7 stay.** No audited X-Wing exists in
  Rust: the scheme is still an Internet-Draft, not an RFC; RustCrypto's
  `ml-kem` states it was never independently audited; libcrux proves its
  ML-KEM functionally correct (hax and F\*) but is pre-release and unaudited
  too, and its own X-Wing follows an older draft. What holds the choice
  instead: exact versions, `cargo audit` and `cargo deny`, the draft's
  vectors, `xwing::tests::against_libcrux` against the proven ML-KEM, and the
  X25519 half, which a flaw in ML-KEM alone does not open. Revisit when X-Wing
  becomes an RFC or one of the two gets an audit.
- **Forward secrecy is the first piece of S8**, before the relay: it adds a
  rotating key beside the identity and changes nothing frozen here, so it
  needs no second reinstall ([ideas.md](../ideas.md)).
- **The history stays as it was written.** Every commit before 2026-12-09 is
  in Portuguese, not only those two; rewording them would rewrite what the
  reviews cite. `portuguese_commit` in `scripts/guards.py` refuses Portuguese
  in every commit message from the merge into `s7d` on.
- **AUD-P18 fixed in S7d:** `scripts/processes.sh` lets the receiver pick a
  free port and reads it from its log.

## How it ended

The envelope, identity v4, the offer and the list signed in full, and the
review's findings, on `s7c`. Proven on this Linux machine: `scripts/test.sh`
whole (tests, clippy at zero, audit and deny, guards, links, TLA+, real
processes with discovery on the LAN, family, terminal, the app through
WebDriver, the simulated network) and `scripts/test.sh --fuzz`. Between
machines, the metrics ran on the A10 against the pre-S7c binary. There was no
reinstall between machines on this branch: S7d changes the identity again,
and the single reinstall happens there (rule 10). Closed on 2026-12-13 with
[S7d](s07d-post-quantum-signatures.md). The proposals to `x-wing` stay open:
they change nothing here and wait for the owner to approve their text.
