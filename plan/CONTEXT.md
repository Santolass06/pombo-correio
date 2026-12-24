# The plan: where to start

**Now:** S9, the browser and the iPhone, taken before S10 by the owner on
2026-12-24: its detail session comes first
([s09-browser-and-iphone.md](sprints/s09-browser-and-iphone.md)).

S8 is merged on `main` since 2026-12-24: the relay, updates and notices on
the desktop, the family without its admin, the settings and the redesign, with
the CI green on every system and the runs on a real Android tablet. Still owed,
unticked in [s08-relay.md](sprints/s08-relay.md): one update on a real Windows
and a real Mac, the Android store account, the loss drill with people (its
last case is ready from 2026-12-26), the battery night with the relay, and the
relay on the A10 with a phone from outside (at home it passed on 2026-12-24).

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
