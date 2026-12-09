---
status: closed
---

# Review of `nucleo`: what changes (design, 2026-12-06, branch `s7b-review`)

Part of [S7](CONTEXT.md). The external review of 2026-12-04 left twelve
findings (P1–P12) that were not handled when moving on to S7b; the S7b review
confirmed they remain. P1–P5 blocked the merge and went first; P6–P12 came
after.

## P1: a revoked admin device still enrolls through the exchange

**What happens.** The exchange accepts an outsider if the list it brings,
merged with A's, makes it a member. An `Enroll` is signed by a key in office
and does not say which device the key is on. If the root revoked device B but
has not yet removed the key K that was there, whoever has B's copy signs
`Enroll X` with K and delivers it through the exchange; A accepts. Through the
invitation, the same list is refused (the deliverer must be the key's device).

**Decision.** At the exchange, an outsider only gets in if an `Enroll` that
admits it, among those that count in the merged list, is the root's or a key's
whose device (if the appointment says so) is not revoked. It is the same rule
`renews` already uses: a revoked admin device does not renew the list, and now
also does not admit through the exchange.

**Considered and set aside.** Accepting only the enrollments A itself signed
(the review's suggestion). It closes the case, but opens another: if N was
invited by C and the enrollment has not reached A yet, A's refusal counts
towards «no member recognizes me», and N would see that notice for no reason.

**What each side observes.** X (with K's `Enroll`) gets P3's signed refusal
and does not get in; A writes nothing. An N enrolled by a good key gets in as
before.

**The limit that stays.** A key appointed without a device cannot be tied to
a revoked device: if it is stolen, only the root removing it closes it (the
panel already says so).

## P2: the exchange answers 200 when A does not write

**Decision.** For an outsider, the exchange only answers with the list after
A writes the enrollment; if writing fails, it is `500 internal`. N counts that
neither as recognized nor as a refusal, and tries again at the next exchange.
For someone already a member, A answers as before: N is a member in A's view,
whether A writes or not.

## P3: an unsigned 204 marks the family as unknown

**What happens.** «You are not a member in my view» went as a 204, without a
body and without a signature. A device on the LAN posing as two members (mDNS
and `/identity` are public) answers 204 and N starts seeing «no member
recognizes this device» and the button to leave.

**Decision.** The refusal becomes `403` with the body
`{"code": "not_member", "signature": …}`. The signature is the refuser's
identity's, over `pombo-exchange-refusal-v1\0 ‖ N's fingerprint ‖ sealed`,
where `sealed` is the one of the encrypted list N just sent (Ed25519 signs
messages of any length; no digest or new dependency is needed). As the
envelope carries a new ephemeral key on each send, `sealed` never repeats and
an old refusal cannot be reused. N only counts the refusal if the signature
verifies with the destination's identity.

**Pre-mortem: if the connection dies now, what does each side conclude?**
Before the answer, A may or may not have written (P2), and N counts nothing:
neither recognized nor a refusal. At worst a true notice arrives later, and a
false one is no longer possible.

**Compatibility.** The wire is S7b's v3, not yet installed for real (the
vectors are only fixed after S7c), so the version does not go up.

## P4: the card's date counts entries that do not count

**Decision.** `List::latest` now only looks at the entries that count in the
list's own view. A `Presence` from a removed key no longer refreshes the date.
The date stays a hint, not a proof.

## P5: a removed admin cannot leave

**Decision.** `leave` only refuses if this device's key is in office. A
device with a removed key leaves like any member; the key file stays,
harmless.

## How it ended (P1–P5)

Each has a test in `net/tests/family_rules.rs`, with real servers on
loopback, and fails if the fix is undone (all five mutations were caught).
Proven only on loopback, on one machine.

## P6: an outsider's exchange checked the list three times

**Decision.** `List::merge` stops checking again. Both lists were already
checked when they were built (`import`, `sign`), and an entry valid in one
stays valid in the union: who may sign what depends only on the root's
appointments, and a union only adds them (`may`). The arriving list is checked
once, on reading. And whoever is revoked is refused (403 `revoked`) before the
list is read: who they are comes from the signature, not from the list.

## P7: the periodic round does not cut work off the executor

**Decision.** Accept it and say so. The 30 s timeout is the network's: an
aborted exchange does not start another step, but a step already in a
`spawn_blocking` (opening and checking the list once, merging, writing) runs to
the end. There are at most four at a time, each bounded by the 16 MiB list,
and with P6 the most expensive step is a single check. The next round is ten
minutes later.

## P8: the offer gave the token back before the reservation

**Decision.** The token only comes back after `Standby::for_offer` reserves
the identifier. An offer that gives «busy» or «full» spends it, and repeating
it runs into the per-address limit (503 with `Retry-After`).

## P9: another version: 422, not 400

**Already closed by S7b.** The routes were renamed, another version gets
404, and whoever sends or invites reads «different version»
(`another_version_404_says_so`). The old design's 400 was fixed
([tidying-review.md](tidying-review.md)).

## P10: the size guard had no test of its own

**Decision.** A test with `size = 2³² × CHUNK_SIZE`, without chunks and with
the empty root: the count wraps to zero and only `fits` stops it.

## P11: an old identity in a folder without write access

**Decision.** If rewriting in the new format (or with the new name) fails,
`load_or_create` uses the identity it read and tries again at the next
start-up. The atomic write leaves the old file whole. The file rename already
did the same (S7b review, `open_identity`).

## P12: deleting `family.json` and the pin takes the family

**Decision.** Document it, without a backup. If only `family.json`
disappears with the program running, the list in memory is written again;
deleting both is leaving, and coming back asks for a new invitation. A periodic
copy would be one more file with the family's list, and the problem is rare and
repairable. Written in `RUNNING`.

## How it ended (P6–P12)

Each code fix has a test that fails when the fix is undone (P6, P8, P10 and
P11, all confirmed by mutation). P7 and P12 stay written, and P9 was already
closed. Proven only on loopback, on one machine.
