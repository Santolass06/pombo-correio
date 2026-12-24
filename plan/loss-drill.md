# The loss drill

Four losses, each practised from beginning to end by somebody who is not
technical and did not build this. One person reads the case aloud and only
watches: every question asked and every wrong button is written down, and is a
defect of the screen, not of the person.

**Before:** three devices in a family made for the drill (never the real one),
the root on paper, one substitute named more than 48 h ago with 2 days to wait.
Cases 3 and 4 take days: start them together, on a copy of the family each.

The family of case 4 was made on 2026-12-24: its substitute counts from
2026-12-26, 13:21, and the wait after asking to take over is 2 days.

## Which path recovers what

| Lost | Still there | Path | Takes | Proven without people by |
|---|---|---|---|---|
| 1. a member's phone | an admin | suspend it at once, revoke it, enrol the new phone | minutes | `suspended` in `scripts/drive.py`, `scripts/family.sh` |
| 2. the only admin device | the root on paper, one member | the member lets the new phone in, the new phone appoints itself with the root, the root removes the old one | minutes | `scripts/family.sh` (admins) |
| 3. one admin's device | another admin | suspend it, then the other admin revokes it and asks to remove it (or the root does, at once) | minutes, 48 h to remove | `scripts/family.sh` (admins) |
| 4. every admin, and the paper | the substitute | the substitute asks to take over, and waits the days | 2 to 30 days | `the_substitute_takes_over_when_no_admin_shows_up_and_does_not_when_one_does` |

The substitute is only for case 4. While the paper exists it is faster, and it
is the only one that removes a stolen admin at once and for good. With no
paper, no other admin and no substitute, nothing recovers the family: a new one
is made, and every device enters it again. The files already received stay.

## The cases, as read to the person

1. «Your phone was left on a bus. Stop it from receiving anything, and put this
   new phone in its place.»
2. «The computer that ran the family has died. You have this paper. Make this
   new computer run it.»
3. «Somebody stole the other admin's phone. Make sure it can no longer change
   the family.»
4. «Whoever ran the family is not coming back, and nobody finds the paper. Your
   phone was named the substitute.» On another day, the same with the admin
   back from a holiday: «Somebody asked to run your family. Stop it.»

## Passed when

- each case ends without help, and the person can say what changed;
- in case 4 the notice was seen on the other devices without opening the
  «My family» page, in Settings;
- in case 3 the person knew the stolen phone may still be an admin for 48 h
  without the root, and that suspended it can do nothing meanwhile.

## Runs

| Date | Case | Devices | Ended without help | What confused |
|---|---|---|---|---|
