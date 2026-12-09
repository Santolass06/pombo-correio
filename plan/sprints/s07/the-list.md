---
status: closed
---

# The list

Part of [S7](CONTEXT.md). (The names below are the ones of the time.)

Content: the family's identifier, the root's public key, the admins
(appointed by the root), the members (full fingerprint, name, permissions),
revocations, validity and the action log (below). Each change is signed by
whoever makes it.

- **Merged, not replaced.** Two admins can change it at the same time.
  Keeping the highest version would lose one of the changes; so lists are
  merged: grants add up, revocations add up and revocation wins over a grant of
  the same device. Merging is commutative and idempotent (a test with both
  orders).
- **Validity chosen by the admins, inside the signed list:** 30, 90 (by
  default) or 365 days, or «never». Never a per-device setting: a stolen device
  would be set to «never». «Never» shows the warning that revocation then
  depends on the other devices connecting.
- **Counted from when the device received it**, not by dates. That way
  neither the signer's clock nor a wrong time on the device counts; only a jump
  backwards would, and the device keeps the largest instant it has seen and
  never counts back (on Android there is also the time since boot).
- **Renews itself:** each contact with a member with an up-to-date list (and,
  in S8, with the relay) restarts the count. Whoever rarely opens the app does
  not need to.
- **On expiring:** members who were only accepted through the list stop
  being so; local acceptance stays; revocations stay. There is no choice
  between closing and degrading: it degrades by design.
- **Action log:** who enrolled, revoked, appointed or removed whom, and when
  (by the signer's clock, only to show). Visible to every admin; it makes a
  dishonest admin visible.

**Design of the list (2026-12-02, branch `lista-assinada`).**

*Shape.* The list **is** the action log: a set of signed entries. Each entry
carries a body (JSON: family, order, when, action) and an author (Ed25519
public key), and the signature covers `"pombo-familia-v1\0" ‖ body` exactly as
it travels: no canonical serialization is needed, because the signed bytes are
the ones kept. The family is identified by the root's public key; the body
repeats it, so an entry of one family does not serve in another. An entry's
identity is the BLAKE3 of author and body. Actions:

- appoint (admin), signed by the root. Removing is the admins' branch.
- enroll and revoke (the device's full fingerprint, and a name to show),
  signed by an appointed admin.
- validity (30, 90, 365 days or never; another value invalidates the entry),
  signed by an admin.

*Merge.* Set union: commutative, associative and idempotent by construction.
The state derives from the entries: member = enrolled and not revoked
(revocation wins); validity = the one of the entry with the highest order, tied
by the entry's identity. The order is a Lamport clock (1 + the highest the
author saw); «when» is the signer's time, only to show.

*Validation.* An entry counts if the signature checks (`verify_strict`), if
it is of this family and if the author may take that action (the root
appoints; the appointed do the rest). A list that **arrives** with a single
invalid entry is refused whole and ours stays as it was. When **reading from
disk** what counts is kept, so a touched file does not take all the
revocations with it.

*Validity, counted on the device.* When the list was received or renewed is
kept, by the device's clock, and the largest instant ever seen; «now» is the
larger of the two, so a clock running late does not stretch the validity
(running early, it shortens it: the safe side). By default, 90 days. Expired,
the enrolled stop being accepted through it; revocations stay. Renewing is
called by the list exchange (enrollment branch) and by the relay (S8), and only
counts with a peer that is a member of this list, up to date; joining (follow)
only without a family and with a list that has an admin; merging never renews.
The time since Android's boot is left to do.

*Revocations forever.* No entry is deleted: merging only adds. Revocation
overrides local acceptance in both directions: the receiver refuses with the
`revogado` (revoked) code; the sender does not encrypt for a revoked
destination, even one confirmed by hand. A member within validity passes
without comparison in both directions: the admin compared when enrolling.

*What each side observes:*
- receiving from a revoked device: nothing on screen, only the refusal by
  code; the revoked device sees «this device was revoked by the family»;
- sending to a revoked device: the send fails before opening a transfer, with
  the same text on the sender's side;
- receiving from a member: received without a question, as from an accepted
  one;
- expired list: members become unknown again, asked as such.

*Failures:*
- writing fails when merging: memory stays as it was (it writes first);
- a list of another family: refused;
- an unreadable file: no family (local acceptance stays; revocations only come
  back when a member brings them): it is written, not hidden;
- two admins change the validity at the same time: both sides pick the same,
  by the rule above;
- enrolling and revoking the same device at the same time: it stays revoked.

*Pre-mortem:* if the connection dies halfway through an exchange, each side
keeps its own list or the whole merge: merging is a single step, in memory and
on disk.

**How it ended.** `core/src/familia.rs` (entries, the list, merge,
validation, who may do what) and `rede/src/familia.rs` (`familia.json`,
validity, a clock that does not go back). The trusted and destination
registries listen to the list; the CLI and the app load it. A new code on the
wire: `revogado` (403). Tests: merge in both orders and repeated, revocation
against simultaneous enrollment, entries from someone who may not, a damaged
entry refuses the list (and on reading from disk the rest stays), an entry of
another family, an action of a newer version, expiry with a clock going back
and on reopening, and on the network: a member without a question, a revoked
device refused even if accepted, a revoked destination without an offer.
Checked on loopback; the list does not reach any device yet (there is no way to
create the family), so none of this was seen between machines.

*Not in this branch:* creating the family and keeping the root (root
branch), removing admins and the limit of three (admins branch), the list
exchange and enrollment (last branch). The list is read from `familia.json`, in
the data folder.
