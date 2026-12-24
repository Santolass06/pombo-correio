# States as seen by whoever uses the app

What the window shows and what makes it change. All three diagrams are read by
`ui/tests/statechart.test.ts`: each arrow is checked against the code
(`transfers.ts`, `reception.ts`, `family.ts`), and in the first two an event
without an arrow must leave the state as it is. Changing the behaviour forces
a change to the drawing, and the other way round.

## A transfer card

A new send of the same file replaces the card that finished. A finished card
does not go back with a late event (the network can send two endings in a
race between cancelling and finishing): what arrived stays arrived, and
cancelled or failed only give way to «arrived», because the file is there.
«Kept» means the relay holds every chunk and the sender may switch off; it
moves on when the other device collected it («sent»), when it was not collected
in time («failed»), or when that device lost what it had and the app sends
again («waiting»). «Waiting» means neither
the device nor the relay answers: the app tries again by itself, and only the
person cancels it. It also stands for the other person not having said yet
whether they want the file. Both survive closing the app. The
race that explains it is in the TLA+ model ([tla/README.md](tla/README.md)).

```mermaid
stateDiagram-v2
  [*] --> running: offer
  [*] --> waiting: waiting
  [*] --> waiting: awaiting_answer
  running --> running: progress
  running --> running: part_kept
  running --> waiting: waiting
  running --> waiting: awaiting_answer
  waiting --> waiting: waiting
  waiting --> waiting: awaiting_answer
  waiting --> running: offer
  waiting --> running: progress
  waiting --> running: part_kept
  waiting --> done: received
  waiting --> done: sent
  waiting --> kept: kept
  waiting --> cancelled: cancelled
  waiting --> failed: failed
  running --> done: received
  running --> done: sent
  running --> kept: kept
  kept --> done: sent
  kept --> done: received
  kept --> running: offer
  kept --> waiting: waiting
  kept --> waiting: awaiting_answer
  kept --> failed: failed
  kept --> cancelled: cancelled
  running --> cancelled: cancelled
  running --> failed: failed
  done --> running: offer
  cancelled --> running: offer
  failed --> running: offer
  cancelled --> done: received
  cancelled --> done: sent
  failed --> done: received
  failed --> done: sent
```

## Reception (Settings → Reception)

A late answer never goes back to «starting».

```mermaid
stateDiagram-v2
  [*] --> starting
  starting --> listening: listening
  starting --> failed: failed
  listening --> listening: listening
  listening --> failed: failed
  failed --> listening: listening
  failed --> failed: failed
```

## The family page

Read by `ui/tests/statechart.test.ts` against `familyScreen` in
`ui/src/lib/family.ts`, which the component uses to pick its screen; the path
through the real app is `family_run` in [scripts/drive.py](../scripts/drive.py).

```mermaid
stateDiagram-v2
  [*] --> no_family
  no_family --> root_code: create
  root_code --> confirm_paper: written
  confirm_paper --> password: confirmed
  password --> panel: created
  no_family --> panel: joined
  panel --> panel: changed
  panel --> unknown: unrecognised
  unknown --> no_family: left
  panel --> problem: unreadable
  problem --> no_family: left
```
