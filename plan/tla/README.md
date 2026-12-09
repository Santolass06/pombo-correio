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
