---
description: one device in several families, and families inside families with their own admins
status: planned
---

# S8b: several families

Scope decided on 2026-12-13 and 2026-12-14 ([record](../grill-s8-relay.md));
the design waits for its own detail session.

Narrowed on 2026-12-18 after an outside review: several flat families come
first; families inside families and the company type wait for a real case
that asks for them. Taken from S8.2 because they presume several families:
settings general and per family, with the choice of where a change applies
and undo, and the admin's rules (a stricter one applies by itself, a looser
one asks, except in the simple mode and in a company).

- One device in several families, each with its own list, settings and folder.
  The family's name is always in sight, so nothing goes to the wrong one.
- Families inside families: a company and its departments. The admin of the
  inner family is what a company calls a sub-admin: the outer family's rules
  win over the inner one's, and those over the person's, in a company.
- Leaving a family takes away that one and those inside it.
- More than three admins ([admins](s07/admins.md) fixes three today, and the
  rules for removing one count on it).
- Lending the relay by an invitation read once, instead of typing the other
  family's code (moved from S8 by the owner, 2026-12-22).
- Any always-on device as a relay, ranked by how suitable it is; a phone only
  as a last resort ([ideas.md](../ideas.md)).

To measure: what each extra family costs in battery and memory.
