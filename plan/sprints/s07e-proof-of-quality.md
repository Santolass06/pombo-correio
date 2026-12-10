---
description: the product and its checks measured against their physical limits; every remaining wait, warning and class of bug either removed or proved unavoidable, and every decision tied to its evidence
status: in progress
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
| Sending by name | 3.03 s | a local mDNS answer, milliseconds | **yes**: a fixed 3 s window; ending it at the answer is 100 times faster |
| Resending a file the destination already holds | 1.35 s on one machine, the whole file again over a network | one round trip | **yes**: the comparison happens after the transfer instead of before |
| Cancelling a send to a destination that stopped answering | 10 s | the moment the person presses Cancel | **yes**: a deadline reused, not chosen |
| The app on screen | 0.72 s | | to be measured on Android, where it matters |
| The receiver ready | 0.00 s | | already at the floor |
| A full family list (3000 acts) | 213 ms laptop, 893 ms A10 | 3000 signature checks at 0.06 ms (laptop) | close to the floor: the checks themselves are 180 ms |
| The test suite | 25 s (from 67 s) | | measured per test; the slowest that remain wait on product timers they exist to test |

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
choice itself is the proof.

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
- [x] Sending by name ends 250 ms after the name answers (twice the 120 ms
  RFC 6762 §6 lets a responder delay), not at 3 s: 3.03 s to 0.3–1.3 s in the
  terminal; the rest is mDNS itself, whose first answer sometimes only comes
  on the library's second query, at 1 s. In the app, a device already on the
  list is reached through its listed address, checked by identity, with no
  search. **Found on the way:** the address was the first private one by text
  order, a Docker bridge (`172.18.0.1`) on machines that run Docker; now every
  announced address is a candidate and the one whose `/identity` answers with
  the wanted fingerprint wins
  (`of_every_announced_address_the_one_with_the_wanted_identity_is_chosen`).
  Moved here from S8's R0c.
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
- [ ] The lints: `pedantic` and `nursery` measured lint by lint, the useful
  ones denied and fixed, the rest allowed with their reason.
- [ ] `unsafe` forbidden in `core`, `net` and `cli`.
- [ ] Mutation testing on `core` and `net`: every survivor killed by a test
  or explained.
- [ ] Fuzzing longer, every target, with its corpus kept.
- [ ] The threat model: each attack, the check that defeats it, and what is
  not defended.
- [ ] [decisions.md](../decisions.md): every decision of every sprint with its
  evidence.

## How it ended

{What was done and where it was proven.}
