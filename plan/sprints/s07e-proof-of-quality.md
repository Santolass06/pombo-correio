---
description: the product and its checks measured against their physical limits; every remaining wait, warning and class of bug either removed or proved unavoidable, and every decision tied to its evidence
status: closed
---

# S7e: quality with proof

The owner asked (2026-12-10) for the product and its tests to be 100 times
safer, more efficient and faster, with no bugs, errors or warnings, a perfect
architecture and the best decision in every sprint, each decision with proof
that it is the best, and proof wherever a goal cannot be met. This sprint
turns that into goals that can be measured, meets them where they can be met,
and proves the limit where they cannot.

## What can be measured, and the proof where 100 times is not possible

Measured on 2026-12-10 on this laptop (i5-1335U), the A10 server and the
home Wi-Fi, before any change:

| What | Now | The limit, measured | Why 100 times is or is not possible |
|---|---|---|---|
| A large file on one machine | 367 MB/s | the disk's synced write, 580 MB/s (`dd conv=fsync`) | at most 1.6 times: the receiver must sync the file before it shows it (AUD-P19), and the disk is the ceiling |
| A large file between machines | 9.7 MB/s | raw TCP on the same link, 9.9–11.1 MB/s | at most 1.1 times: the link is the ceiling |
| The CPU per byte | hashing 3.9 GB/s, sealing 1.1 GB/s, opening and verifying 1.2 GB/s, one core (`core/examples/pipeline.rs`) | | the pipeline runs 2 to 100 times faster than any disk or link above, so it is not what limits a transfer |
| Sending by name | 3.03 s | a local mDNS answer, milliseconds | **only with a known address and a small file**: 3.03→0.44 s (6.9×) on the first announcement; 3.03→0.018–0.026 s (116–168×) to a known address. The 250 ms grace makes 30 ms impossible |
| Resending a file the destination already holds | 1.35 s on one machine, the whole file again over a network | one round trip | **3.3–5×, not 100×**: 1.35→0.27–0.41 s for 400 MiB; the receiver reads and verifies the file, and the hash alone is 143 ms |
| Cancelling a send to a destination that stopped answering | 10 s | the moment the person presses Cancel | **5× guaranteed**: 10→2 s; 156 ms measured when the destination answers (64×). 0.1 s is not a guarantee |
| The app on screen | 0.72 s | | 0.72 s laptop; 208 ms cold start on the Android 16 tablet (S7d), so not "to be measured" |
| The receiver ready | 0.00 s | | already at the floor |
| A full family list (3000 acts) | 213 ms laptop, 893 ms A10 | 3000 signature checks at 0.06 ms (laptop) | close to the floor: the checks themselves are 180 ms |
| The test suite | 25 s (from 67 s), the `cargo test` step | | 15 s on 12 cores and 16 s on 6 cores now (4.2–4.5×); the full `test.sh` is about 3 minutes, and the slowest tests wait on product timers they exist to test |

**No bugs, no errors.** A program's freedom from every bug cannot be proved
in general (Rice's theorem: no procedure decides a non-trivial property of
what every program does). What can be proved is the absence of whole classes,
and that is what this sprint does: memory safety by the compiler
(`unsafe` forbidden outside one line of `main.rs`), panics on hostile input by
fuzzing, the merge and the paper code by proof and property tests, unwatched
code by mutation testing, the protocol's races by TLA+. Each class gets its
evidence in the table of pieces; what stays unproven is listed by name.

**No warnings.** Already true for the lints the project chose (clippy at
zero). With `pedantic` and `nursery` on, clippy gives 784 findings: each lint
is either turned on and fixed, or left off with the measured reason, so the
choice itself is the proof. Scoped: this is clippy. `cargo audit` still lists
two unmaintained crates (neither with a known vulnerability), the Android
Gradle/Kotlin build was not run here, and `cargo fmt --check` is not a gate.

**100 times safer** has no unit. The measurable form: every attack the
threat model names has a test or a proof that it fails, and the list of what
is not defended is written down.

**The best decision in every sprint.** Each decision gets its evidence (a
measurement, a test, a source) in [decisions.md](../decisions.md), or is
marked as not proven, with what would prove it.

## Pieces

- [x] Baseline and limits (the table above): `scripts/metrics.py --app`,
  `core/examples/pipeline.rs`, `core/examples/full_list.rs`, `dd`, raw TCP
  between this laptop and the A10.
- [x] Sending by name ends when the destination answers with its identity,
  not at 3 s: 3.03 s to 0.44 s whole (0.35 s to find it) from the laptop to
  the A10 over the home Wi-Fi, ten sends spaced out (2026-12-10). The search
  waits 250 ms after the name (twice the 120 ms RFC 6762 §6 lets a responder
  delay) for a second device of the same name, and meanwhile asks every
  announced address for `/identity`; it ends at the first that answers with
  the wanted fingerprint. In the app, a device already on the list is reached
  through its listed address, checked by identity, with no search.
  **Found on the way, both between machines:** the address was the first
  private one by text order, a Docker bridge (`172.18.0.1`) on machines that
  run Docker; and the first version of the early stop sent to the A10's
  global IPv6 address, which its firewall drops, whenever that was the only
  one heard in the 250 ms: 1 send in 15 failed after 7 s. Both locked by
  `of_every_announced_address_the_one_with_the_wanted_identity_is_chosen`
  (fails if the search ends before an address answers). Moved here from S8's
  R0c.
- [x] Cancel ends a stuck send once the destination is told, at most one
  notice attempt (2 s), instead of the whole `reply` deadline (10 s): the wait
  existed so the notice would not be aborted, so it now waits for the notice
  itself (`the_notice_reaches_the_right_send` fails at 10 s without it).
  Moved here from S8's R0c.
- [x] "I already have it" before the transfer, by content: with no partial,
  the receiver compares the files with the offered name and its `(n)`
  variants, size first, then every chunk against the signed offer, and answers
  that it has everything (`a_file_already_here_does_not_cross_again_and_an_iteration_of_it_does`:
  the same content does not cross, an iteration with the same name and size
  arrives as `(1)`, and is itself recognised next time). Moved here from S8's
  R0b.
- [x] The lints: 25 lints from `pedantic` and `nursery` that catch a class of
  bug (casts that truncate, time subtraction that panics, clones and copies
  in a loop, locks held through a whole `if let`) are on for the whole
  workspace in `Cargo.toml`, and `-D warnings` keeps them at zero. They found
  152 places; the ones in product code were fixed with a checked conversion,
  and a manifest with chunks of zero bytes, which divided by zero, now
  saturates and is refused
  (`a_manifest_with_chunks_of_no_bytes_is_refused_without_dividing_by_zero`).
  Eight places are `#[expect]` with their reason: serde and Tauri signatures,
  two comparisons of different fields by design, and one `collect` the lint
  wanted removed, which would have joined each thread before spawning the
  next and hung the barrier. Left off, with the measurement:
  `significant_drop_tightening` (16 places, none a real contention, and its
  suggestion in `follow_at` drops the guard before its last use),
  `items_after_statements` and `format_push_string` (style, no bug class).
  The rest of `pedantic` (about 600 places, mostly documentation and naming)
  is style and stays off. Zero warnings also on the Android target.
- [x] `unsafe` forbidden in `core`, `net` and `cli` (`#![forbid(unsafe_code)]`)
  and denied in the app, whose one `unsafe` (an environment variable set
  before any thread on Linux ARM) is the only exception.
- [x] Mutation testing on `core` and `net`: every survivor killed by a test
  or explained. `core` done (2026-12-10, on the Raspberry Pi and this
  laptop): of 966 mutants, every survivor now fails a test or is excluded in
  `.cargo/mutants.toml` with the reason no test can tell it apart (a
  filesystem without locks or hard links, a power cut, memory wiped on drop,
  arithmetic that cannot differ). The survivors found two real gaps, both
  now locked: a forged appointment let its admin's acts into a family list
  (`an_appointment_with_a_forged_signature_lets_nothing_its_admin_signed_through`),
  and nothing proved that saving refuses a link in the previous generation's
  place (`saving_never_writes_through_a_link_in_place_of_the_previous_generation`).
  They also showed code that did nothing, now removed: a second Reed-Solomon
  check Forney's correction makes redundant, an X-Wing key check the decoder
  already makes, the search's `answered` field and a branch after it that
  could not be reached, and a first read in `Trusted::load` that every miss
  repeats. `net` done (2026-12-11, its 914 mutants split between the
  Raspberry Pi and this laptop overnight, every survivor rechecked): each
  survivor fails a new test or is excluded with why (multicast on a real
  network, a period only waiting shows). What the survivors showed in `net`: a test that removed a field by
  its pre-S7b Portuguese name, `pedidos_vistos`, so it removed nothing and
  never asked opening to save (now locked by the guard
  `unchecked_key_removal`); nothing proved that a list envelope's signature
  covers its whole sealed content, that a save from a stale state keeps what
  another process wrote since, or that a short pause in the middle of a chunk
  is waited out; and three more redundancies, now gone (a condition in the
  name cut, and the speed and the reply check written inline twice, now one
  tested function each). A last run (2026-12-12, on both
  machines) first counted false catches: a machine overloaded by the run
  itself made network tests run out of their 10 s. The tests now wait with the
  shared patience, and every mutant not caught by an exact unit test, 274 of
  1837, ran again with fewer at a time. Eleven had survived unseen: six now
  fail a test, three were code that did not need to exist and is gone, and two
  are excluded with why. They showed that nothing proved that a file refused
  at the end is not told as sent, that a cancellation midway reaches the
  sender at its reply port, that the family exchange gives up on a device that
  never answers, or that dropping an announcement stops it; and that sending
  and receiving each had their own copy of the progress speed, now one tested
  type (`Pace`). What changed after that ran again: no survivor left in
  `core` or `net`. Twelve of those 274 never end and the time limit stops
  them, which is how an endless loop shows.
- [x] Fuzzing longer, every target: six targets (`offer`, `manifest`,
  `family_list`, `paper`, `acceptance`, `root_file`; the last four new) ran
  45 minutes each on the Raspberry Pi (2026-12-10), 3.5 to 90 million runs
  each, no crash. The first run of `family_list` found the forged
  appointment above. The final code (`8c64de2`) had a 60 s smoke per target on
  2026-12-13, no crash; the 45 min campaign was before that commit. The corpus
  stays on the machine that grew it, out of git; `scripts/test.sh` seeds every
  target from the test fixtures.
- [x] [The threat model](../threat-model.md): 38 attacks, each with the
  check that defeats it (a test, a guard or the fuzz targets), and nine not
  defended with why. A guard fails if a cited test disappears.
- [x] [decisions.md](../decisions.md): every decision of every sprint with its
  evidence, or what would prove it; a guard keeps every cited test real.

## How it ended

The code is done and proven on `s7e`; the sprint is closed with the
exceptions below.

On this Linux laptop (2026-12-12), `scripts/test.sh` whole, with nothing
skipped: tests, clippy at zero, audit and deny, guards, links, TLA+, the Lean
proofs tied to the code, real processes with discovery on the LAN, family,
terminal, the app through WebDriver and the simulated network. Between
machines, `scripts/processes.sh --remote` to the A10 over the home Wi-Fi:
`kill -9` on each side and resume, a corrupted partial, simultaneous sends and
the send by name, every file identical. On Linux arm64 (a Raspberry Pi 5),
every check that needs no window, and a file each way with this laptop. The
CI is green on Linux x64 and arm64, Windows, macOS and Android (`5393d93`, with
the S7d review in); the final HEAD `8c64de2` was not through the CI; a real
Windows ran `windows.sh` (below), macOS remains owed.
The mutation testing and the fuzzing are in the pieces above.

The first CI run (2026-12-12) found what no Linux machine could: in a test
build, `pombo` overflowed the 1 MB main stack of Windows at once, even for
`--help`, and the release build fitted with less than half of it to spare.
Every `Identity` carried its expanded ML-DSA key inline, 35 KB copied at each
move. The key is now boxed, which also stops each move from leaving a copy of
it on the stack: the test build went from needing up to 2 MB to under 384 KB,
the release from up to 1 MB to under 256 KB, and a Linux test runs every command
in 512 KB.

The second run found another, also only on Windows: a destination that refuses
(cancelled, out of space, a damaged chunk) answered and closed with the file
still arriving, and Windows then discards the answer, so the sender read "the
connection dropped" instead of the reason. The destination now goes on reading
for up to 2 s after a refusal.

`cargo audit` still lists two unmaintained crates, neither with a known
vulnerability nor in what ships: `chrono` is only in the lock file, built for
no target, and `proc-macro-error2` comes through the test-only
`libcrux-ml-dsa`.

Closed on 2026-12-13 by the owner's decision, with the exceptions below. The app's start on Android and
the validation between Linux and Android are in
[S7d](s07d-post-quantum-signatures.md). On 2026-12-14
`windows.sh` passed whole between this PC and a real Windows 11 over the home
Wi-Fi (CI build of `5393d93`: both ways, 25 and 26 MB/s, refused names, cuts
on both sides, a damaged partial, the resume); the window itself was not
driven there. Still owed: macOS, the window on Windows, one CI run over
the final HEAD, and one literal mutation run over the whole of `core` and
`net` on the final code. The external audit (2026-12-13) ran the diff
`b18860b..8c64de2` in half the cores: 57 caught, 20 unviable, 0 missed; the
earlier full runs covered the rest. It also found that the folder moved from
`recebidos` kept its old mode (P12), now tightened to 0700 and tested.
