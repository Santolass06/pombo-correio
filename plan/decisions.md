# Decisions and their evidence

Every standing decision, with what proves it is the best known choice, or
**not proven**, with what would prove it. Started in S7e (2026-12-10). Kinds
of evidence, strongest first: **proof** (Lean, TLA+), **test** (fails if the
choice is undone), **measured** (numbers on the real devices, where), **source**
(a standard or a primary document), **argued** (reasoning only), **owner**
(the owner's call, not a technical claim).

A decision moves up this scale when it changes; one marked *not proven* is
not wrong, it only lacks the evidence named.

## Transport and speed

| Decision | Evidence | Kind |
|---|---|---|
| One streamed `PUT` per transfer, chunks only as the unit of checking and resuming ([architecture](architecture.md)) | Pombo moved 9.7 MB/s over the home Wi-Fi where raw TCP moved 9.9–11.1 MB/s on the same link (2026-12-10, laptop to the A10); 60 MB in 8 s over 40 ms, 1% loss (`scripts/simulated-network.sh`) | measured |
| HTTP, not QUIC | the same: on the LAN, HTTP is at the link's ceiling, so QUIC has nothing to win there. **Not proven** over the internet with loss: S8 must measure the relay path against the link | measured on the LAN; not proven over the internet |
| Encryption and hashing are never the bottleneck | hashing 3.9 GB/s, sealing 1.1 GB/s, opening and verifying 1.2 GB/s on one laptop core (`core/examples/pipeline.rs`), against a synced disk of 580 MB/s and a link of ~10 MB/s | measured |
| XChaCha20-Poly1305, not AES-GCM | both far above the disk and the link (above); the tie-breaker, WASM with no AES instructions on the iPhone, is **not proven**: S9 measures both in Safari | argued; measured in part |
| The receiver syncs the file before it shows it (AUD-P19) | a kill or a power cut cannot leave a shown file half written (the durability tests in `core/src/regular.rs`); its cost is the disk's synced write, measured with `dd` | test; cost measured |
| "I already have it" decided before the transfer, by content | `a_file_already_here_does_not_cross_again_and_an_iteration_of_it_does`; 400 MiB: 0.27–0.41 s, 3.3–5× against 1.35 s, because the receiver reads and verifies the chunks | test; measured |
| Sending by name stops when the destination answers with its identity, at least 250 ms after its name | RFC 6762 §6 bounds a responder's delay at 120 ms; 3.03 s to 0.44 s to the A10 over Wi-Fi | source; measured between machines |
| The destination's address is the one whose `/identity` answers with the wanted fingerprint | `of_every_announced_address_the_one_with_the_wanted_identity_is_chosen`, `an_address_counts_only_if_it_answers_with_the_wanted_identity` | test |
| A cancelled send waits only for the notice to go out | 2 s guaranteed by `NOTICE_DEADLINE`; 156 ms measured when the destination answers; `the_notice_reaches_the_right_send` asserts <3 s | test; measured |
| Bytes never cross the Tauri IPC | the `bytes_over_ipc` guard in `scripts/guards.py` | test |
| No fixed waits in tests; one shared patience | the `fixed_sleeps_in_tests` and `freed_ports_in_tests` guards | test |

## Cryptography and identity

| Decision | Evidence | Kind |
|---|---|---|
| X-Wing (ML-KEM-768 + X25519) for the envelope | the draft's vectors (`core/src/xwing.rs`); the ML-KEM half against libcrux's formally verified ML-KEM (`xwing::tests::against_libcrux`); harvest-now-decrypt-later is the threat a hybrid answers (S7c) | source; test |
| `x-wing =0.1.1` and `ml-kem` 0.3.7 although unaudited | no audited X-Wing exists in Rust (the scheme is an Internet-Draft; RustCrypto's `ml-kem` states it was never audited; libcrux is pre-release); compensated by the tests above and the X25519 half | source; **not proven** safe, only the best available |
| Composite ML-DSA-65 + Ed25519 signatures (RFC 10073) | the RFC's Appendix E vectors and the hybrid tests in `core/src/hybrid.rs` | source; test |
| ML-DSA-65, not 44 | signing 0.53 ms and verifying 0.06 ms on the laptop, 1.34 / 0.15 on the A10 (S7d's table): category 3 costs well under a millisecond where it is used | measured |
| Hedged signing, so nothing keys on signature bytes | FIPS 204's recommendation; the `signature_as_identifier` guard and `one_message_has_many_valid_signatures_so_nothing_may_key_on_signature_bytes` | source; test |
| Separate signing and encrypting keys per device | key separation is standard practice; costs microseconds | argued |
| A random key per transfer, wrapped for the recipient | the envelope tests in `core/src/crypto.rs` | test |
| Forward secrecy by daily keys kept eight days after the next, files only; first piece of S8, before the relay | the threat needs both a recording and a later seed theft; the relay is what makes recording cheap ([ideas.md](ideas.md)); eight days covers an offer that waits over a holiday | proven on loopback: `an_envelope_opens_while_its_key_is_held_and_never_after`, `a_key_that_was_the_newest_is_held_for_eight_days_after` |
| No migration of identities across S7c and S7d: one reinstall | the formats were frozen with nobody using the app; the set-aside tests in `net/src/data_dir.rs` | test; owner |
| The paper root with Reed-Solomon over GF(32), 18 parity letters | `a_smudged_group_is_put_back_and_more_is_refused_not_guessed` and the property tests in `core/src/rs32.rs`: up to two wrong letters per word corrected, three or four refused | test |

## Family and membership

| Decision | Evidence | Kind |
|---|---|---|
| Two trust layers: local acceptance, and a family list signed by admins | the acceptance and family-rule tests (`net/tests/acceptance.rs`, `net/tests/family_rules.rs`) | test |
| The list merge keeps the smaller signature and the newest presence per author | commutative, associative, idempotent, compaction free to run first, no act but a presence ever lost: proved for every list in [proofs/](../proofs/README.md), tied to the code by `the_merge_agrees_with_the_lean_model` | proof |
| No election when the admin is gone: a substitute named beforehand (owner, 2026-12-14) | every order of the lists, the days and a stolen admin device walked by the model `TakeOver` in [tla/](tla/README.md); `the_substitute_takes_over_after_the_chosen_days_and_an_admin_stops_it` | owner; proof (bounded model); test |
| At most 3000 acts per list, 100 of them kept for the root | a full list verified in 893 ms on the A10, 213 ms on the laptop (`core/examples/full_list.rs`) | measured |
| A keyed seal on the stored list, so a good copy is not re-verified | the seal tests (a flipped byte caught, a foreign seal re-verifies everything) | test |
| The admin key keeps its previous generation beside it | the admin-key tests | test |
| Cancellation and acceptance races | the TLA+ model in [tla/](tla/README.md), checked by TLC in `scripts/test.sh` | proof (bounded model) |

## Product and platforms

| Decision | Evidence | Kind |
|---|---|---|
| Rust + Tauri v2 + one web interface | the iPhone needs the web interface anyway, so one interface serves four targets; **not measured** against Flutter or native, and not worth measuring now: the cost of a second interface is certain | argued |
| No Apple developer account; the iPhone through a web app | the owner's call (cost, distribution) | owner |
| A feature closes only on every platform, or with the impossibility written | rule 11 in [rules.md](rules.md) | owner |
| A relay on a self-owned server; Tailscale only for administration | the owner's call; S8 builds and measures it | owner; **not proven** |
| Active-active relay nodes without replicating files | files in transit are resendable; **not proven** until S8 runs two nodes | argued |
| Everything in the repository in English | the owner's call; the `portuguese` and `portuguese_commit` guards | owner; test |

## Checks

| Decision | Evidence | Kind |
|---|---|---|
| Our heavy crates at `opt-level = 1` in tests | the `cargo test` step went from 66 s to 25 s, 6 s more per rebuild (2026-12-10); it is 15 s on 12 cores and 16 s on 6 cores now, and the full `test.sh` is ~3 min | measured |
| A Lean proof where the claim is algebraic and the code is pure | the merge proof above; the decoder of the paper code left to property tests because its proof would cost far more than the tests | argued |
| Mutation testing on what a branch changes | `scripts/test.sh --mutation`; the final diff `b18860b..8c64de2` gave 57 caught, 20 unviable and 0 missed (3 timeouts all failed on a rerun) | test; measured |
