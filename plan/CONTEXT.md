# The plan: where to start

**Now:** S7's code is merged on `main` since 2026-12-13: membership and
administration, the code in English, the post-quantum envelope and signatures
(S7c, S7d) and quality with proof (S7e), validated on Linux and Android, and in the terminal on a real
Windows. Still owed: macOS, the window on Windows, one CI run on the final
HEAD, and one literal mutation run over the whole of
`core` and `net` ([s07e-proof-of-quality.md](sprints/s07e-proof-of-quality.md);
the audit ran the incremental diff, 57 caught and 0 missed). S8 is under way: its plan is
[s08-relay.md](sprints/s08-relay.md). On 2026-12-18 an outside review was
folded into the plan: S8 now has four blocks (updates on every platform
before the family without its admin), S10 comes right after S8, and S8c, S14
and S15 left the order, each with its condition to reopen
([roadmap.md](roadmap.md)). Decided the same day: the relay checks a list of
fingerprints with no names, the link is encrypted with the relay's own pinned
certificate, and a relay runs at home by default.
On 2026-12-23, S8.1, S8.2 and S8.4 are written and proven on Linux and, up to
S8.1, on the Android emulator. What is left of S8 is listed unticked in its
file: the store, the loss drill, the owner's key for the updates (the updates
and the notices on the desktop are written and proven on Linux), and the
validation between real machines.

| For | Open |
|---|---|
| the order of the sprints and what depends on what | [roadmap.md](roadmap.md) |
| the status of each sprint | [sprints/_index.md](sprints/_index.md) |
| the design of a sprint | `sprints/sNN-….md` (S7 is a folder: [sprints/s07/CONTEXT.md](sprints/s07/CONTEXT.md)) |
| how the work is done, with the reasoning | [rules.md](rules.md) |
| what already cost dearly | [pitfalls.md](pitfalls.md) |
| features, how a person reaches them and what proves them | [features.md](features.md) |
| requirements, architecture, risks | [architecture.md](architecture.md) |
| what to do when a device, an admin or the paper is lost, and the drill | [loss-drill.md](loss-drill.md) |
| the states the window shows, read by a test | [statechart.md](statechart.md) |
| every standing decision and the evidence that holds it | [decisions.md](decisions.md) |
| what is defended, by which check, and what is not | [threat-model.md](threat-model.md) |
| ideas without a sprint yet | [ideas.md](ideas.md) |
| November's direction and December's audit | [audit-2026-12-01.md](audit-2026-12-01.md) |
| what was found and solved along the way | [history.md](history.md) |

A new sprint is a copy of [_templates/sprint.md](_templates/sprint.md). The
sprint index is generated, not edited: `python3 -I plan/_tools/index.py plan/sprints`.
`python3 -I plan/_tools/links.py . --skip target` checks that every link
resolves (it runs in `scripts/test.sh`). The code does not quote the plan: it
has no comments ([rules.md](rules.md), rule 14).

Until 2026-12-06 all of this was a single `PLANO.md`, in git history.
