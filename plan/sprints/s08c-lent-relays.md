---
description: lending a relay to the public and using the ones others lend
status: planned
---

# S8c: lent relays

Scope decided on 2026-12-13 and 2026-12-14 ([record](../grill-s8-relay.md));
the design waits for its own detail session.

- Using public relays and lending one are both opt-in, and using requires
  lending. What one may use is what one lends times the reliability each
  partner measured for itself, with a minimum for weak connections.
- Surprise proofs that a partner still holds what it was given.
- A file split over several relays, so that none holds all of it, with enough
  spare pieces for one that disappears (owner, 2026-12-14).
- On a metered connection a relay serves only its family, unless its owner
  sets a monthly limit.
- Statistics counted by each family's relay once a day, with no collector.

- Two relays picked at random, the less busy one used. Credit earned by
  helping is spent with anyone, with no central ledger: needs a simulation and
  a proof first.

**Before opening it to the public:** terms of use and a privacy policy
(owner, 2026-12-14). The owner preferred them to a closed trial and a legal
opinion. They do not exempt anyone by themselves: in the EU, whoever hosts for
others is protected only while they do not know of something illegal and act
once they do ([article 6](https://www.springlex.eu/en/packages/dsa/dsa-regulation/article-6/)
of the Digital Services Act). The owner decided
against a way to report a deposit, since a relay cannot know what it keeps
(2026-12-14). The policy says what a relay does see: addresses,
sizes and times.
