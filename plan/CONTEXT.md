# The plan: where to start

**Now:** S7 (membership and administration) and S7b (code in English) are on
`main` since 2026-12-06. The code of S7c (the post-quantum hybrid envelope)
and S7d (hybrid signatures and the fixed vectors) is done, on the `s7e`
branch, not yet on `main`. The code of S7e, quality with proof, is done on top
of it; only the measurements on Android and the CI are missing
([s07e-proof-of-quality.md](sprints/s07e-proof-of-quality.md)). Waiting for
the devices: the single reinstall and the validation between machines
([s07d-post-quantum-signatures.md](sprints/s07d-post-quantum-signatures.md)).
Next is S8 ([roadmap.md](roadmap.md)).

| For | Open |
|---|---|
| the order of the sprints and what depends on what | [roadmap.md](roadmap.md) |
| the status of each sprint | [sprints/_index.md](sprints/_index.md) |
| the design of a sprint | `sprints/sNN-….md` (S7 is a folder: [sprints/s07/CONTEXT.md](sprints/s07/CONTEXT.md)) |
| how the work is done, with the reasoning | [rules.md](rules.md) |
| what already cost dearly | [pitfalls.md](pitfalls.md) |
| features, how a person reaches them and what proves them | [features.md](features.md) |
| requirements, architecture, risks | [architecture.md](architecture.md) |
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
