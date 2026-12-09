---
status: closed
---

# Admins (design, 2026-12-03, branch `administradores`)

Part of [S7](CONTEXT.md). (The names below are the ones of the time.)

Decided with the owner (2026-12-03): the 48 h are counted on each device;
the target's cancellation always counts; a removed admin leaves counting only
those of their entries that whoever removed them knew.

*New actions* (signed, in the same list; an earlier version keeps them as
unknown and passes them on):
- remove `{ admin, name, keeps }`, by the root: counts at once and forever
  (the same key does not come back; another is appointed).
- request removal `{ admin, name, keeps }`, by an admin: counts when **this
  device** has seen it for 48 h and there is no cancellation.
- cancel removal `{ request }`, by the target or by the root: annuls the
  request, **at any time**, also after the 48 h, and then the admin comes back.
  It is the only rule that gives the same result on every device without a
  common clock. To remove someone against their will, or a stolen device, the
  root is used.

«Keeps» is the list of the target's entries that keep counting: the ones the
remover had when signing. The others, including those the target signs later
with an old order, stay in the list (merging is union) but do not count: a
thief with a removed admin's key enrolls nothing.

**The exception, revocations (decided on 2026-12-03, finding D3 of the
review):** revocations by anyone who was ever in office always count, with or
without «keeps». Without this, a dishonest admin would request another's
removal with an empty «keeps» and undo their revocations: a stolen device would
become a member again if the target was not there to cancel. The price: a
stolen admin key revokes even after being removed (the order is the signer's,
and does not separate before from after); whoever was revoked that way comes
back with another identity. Revoking too much costs availability; undoing a
revocation cost security.

**A limit to the price (decided on 2026-12-03, panel review; undone in the
enrollment review, the same day, see [the enrollment review](enrollment-review.md):
the price went back to the one above):** removal entries carry a «reach», the
devices (members and revoked) the remover knew when signing. A revocation by
an already removed key only counts against those: the stolen key does not
revoke whoever enrolled after it left. Against whoever was already there it
still counts (it is unknown whether it came before or after). An earlier list
without «reach» reads as empty: the removed key stops revoking anyone, which
only undoes that key's revocations signed *after* it left; those from before
are in the remover's «reach», if they knew them.

*Who is an admin* (derives from the list and the matured requests on this
device): those appointed by the root, minus those removed by the root; then,
the matured and not cancelled requests apply in order (order, identity): a
request whose author is no longer an admin is skipped, and **one that would
leave the family without admins** (the last one never leaves, not even by the
root). At the end, the first three by order of appointment count. Validating an
entry still only asks that the author was appointed: the list merges without
depending on the clock; it is the state that changes.

*Where time is counted.* In `familia.json`, «requests seen» keeps, for each
request, the instant (of the clock that does not go back) at which this device
first saw it. A file from an earlier version, without it, counts the requests
from now (the safe side).

*On signing*, what would do nothing is refused: appointing a fourth admin,
removing the last, requesting the removal of someone who is not an admin,
cancelling a request that is not against whoever cancels.

*Terminal:* `pombo familia nomear` (with the root: appoints this device; it
is the recovery of a lost admin device), `pombo familia retirar NAME` (a
request, as an admin) or `--raiz` (at once), `pombo familia cancelar` (the
requests against this device; with `--raiz NAME`, against another), and the
status shows the requests and how long is left.

*What each side observes:*
- the requester sees «requested; counts in 48 h if nobody cancels»;
- the target, on seeing the list with the request, sees it in the status (the
  notice in the app is the panel's) and can cancel;
- the other devices count their 48 h from when they see it; until then the
  target keeps administering;
- once removed, their entries outside «keeps» stop counting on each device
  that has already served the wait.

*Failures:*
- two admins request each other's removal: they apply in order and the second
  is skipped (it cannot leave the family without admins);
- one device serves the wait before another: during that gap they disagree;
  when both have served it, they agree;
- the cancellation arrives after the request counts: the admin comes back, and
  their entries count again;
- writing fails on signing: nothing changes (it writes first).

*Pre-mortem:* if the connection dies halfway through an exchange, each device
keeps its own list or the whole merge; a request seen only by one side starts
counting on the other when it gets there.

*Left out:* getting the list to the other devices (enrollment branch); the
notice on screen (panel).

**How it ended (2026-12-03, branch `administradores`).** `core`: the remove,
request removal and cancel removal actions; the list's admins, members,
revoked, membership and validity days take the matured requests; requests,
entries by an author, why not (what signing would not do); the maximum of
admins. `rede`: «requests seen» in `familia.json`, the removal wait, signing,
matured, time left, writing the admin key. Terminal: `pombo familia {nomear,
retirar, cancelar}` and the status with the requests. Tests: the root removes
at once and what the removed signs later (even with an old order) does not
count; the removed key does not come back; the request only counts when
matured, and the target's cancellation counts even afterwards, with their
entries back; crossed requests leave nobody without admins, nor does the root
remove the last; a fourth appointed does not administer; the wait is counted on
this device, survives reopening and, for a request arriving late, starts when it
arrives; the new actions merge in both orders. `scripts/familia.sh` walks the
path with two devices on the same machine, passing the list by copying.
Checked on loopback and only on this machine; the list does not travel between
devices yet.

**Review of `administradores` (2026-12-03), fixed on the `painel` branch.**
No cryptographic break. Fixed:
- *D1 (high):* the removal request is decided with the three in office **at
  that instant**. A fourth appointed, or someone who became fourth again after
  another cancelled, neither requests nor suffers removals. Before, the view only
  cut to three at the end, and the fourth removed someone and got in; the
  terminal refused, but the signed list accepted. Tests: a fourth author, a
  request against the fourth, demotion after a cancellation; the mutation that
  removes the author check is now caught.
- *D2:* the wait of a request arriving in the file is written on opening; it
  no longer restarts on each start-up.
- *D3:* revocations always survive removal (see above).
- *D4:* the order saturates instead of erroring: an entry with the order at
  the end no longer freezes the list (not even the root could sign).
- *D5:* appointing signs the list before writing the key: a failure halfway
  no longer leaves an orphan key, nor over an old one.
- *D6:* reading with a limit only opens regular files: a FIFO at
  `familia.json` or `administracao` no longer hangs.
- *D7:* `pombo familia reparar` keeps `familia.json` as it is beside it and
  writes only the entries that count. The notice says how to get out.
