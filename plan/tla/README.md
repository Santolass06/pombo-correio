# TLA+ models

TLC walks through every possible order of a protocol's steps, which a test
with timers never covers. `scripts/tla.sh` runs them (also in
`scripts/test.sh`, when `java` and `tla2tools.jar` are there).

## Cancel.tla: cancelling a transfer

The sender and the receiver, a person who can cancel from either side at any
moment, signed notices that can get lost, the connection being cut and the
receiver's final answer. It models `net/src/send.rs` (cancellation is checked
before the answer) and `net/src/receive.rs` (the end of the body,
`End::Cancelled`).

| Property | Says | Result |
|---|---|---|
| `SentMeansReceived` | the sender only says «sent» if the file was published | holds |
| `ReceivedMeansWhole` | only a whole file is published | holds |
| `BothSidesEnd` | both sides always end, even with lost notices | holds |
| `FinalStaysFinal` | a final state does not change | holds |
| `SidesAgree` | never «cancelled» on one side and «arrived» on the other | **does not hold**, on purpose |

The counterexample to `SidesAgree` is the race the state diagram also found
([statechart.md](../statechart.md)): the receiver publishes, and the person
cancels on the sender's side before the answer arrives. The sender says
«cancelled» and the receiver has the file. It is acceptable: the file is whole
and checked, and each side tells the truth of what it saw. `scripts/tla.sh`
requires TLC to keep finding it; if it stops finding it, the model stopped
describing the code.

## Relay.tla: deposit, collect, confirm, cancel and deadline

The sender deposits chunks at the relay, the relay syncs them to disk and may
lose power (a bounded number of times) before it syncs, the receiver collects
only what is on disk and publishes when it has every chunk, and its
confirmation can be lost; a receiver that sees the deposit again with the file
whole here confirms again without asking. The sender may cancel and the
deadline may pass at any moment. It models the design in
[s08-relay.md](../sprints/s08-relay.md), written before `relay/`.

| Property | Says | Result |
|---|---|---|
| `KeptMeansOnDisk` | «kept» only once every chunk is synced at the relay | holds |
| `ReceivedMeansWhole` | only a whole file is published | holds |
| `DeliveredMeansReceived`, `SenderDeliveredMeansReceived` | «delivered» at the relay or the sender only after the receiver published | holds |
| `DeletedOnlyWithCause` | the relay deletes what was not delivered only on a cancel or the deadline | holds |
| `CollectsOnlyWhatIsOnDisk` | the receiver never reads a chunk the relay has not synced | holds |
| `KeptEndsDeliveredOrWithCause`, `SenderAlwaysLearns` | with a relay that ends up staying on, a kept file is delivered unless cancelled or past the deadline, and the sender always learns the end | holds |

Checked to fail when broken (2026-12-16): answering the sender before the
sync breaks `KeptMeansOnDisk`, and serving unsynced chunks breaks
`CollectsOnlyWhatIsOnDisk`. With power lost without bound, nothing can end:
TLC found it, hence the bound.
