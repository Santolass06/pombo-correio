---
description: {one line: what the sprint delivers}
status: planned
---

# S{N}: {name}

## Design

{The happy path and the failure paths. What does each side observe, and
when? A one-line pre-mortem if it touches the protocol: if the connection dies
now, what does each side conclude? (rules 8 and 9)}

## Pieces

- [ ] {piece, with the test that fails if it breaks}

## Closing

- [ ] Every check passes, then the CI and the tag.
- [ ] `scripts/clean.sh`: old builds and test leftovers deleted.

## How it ended

{What was done and where it was proven: loopback or between machines, and
which (rule 10). One line per platform: validated, or impossible and why
(rule 11).}
