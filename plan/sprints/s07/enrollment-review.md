---
status: closed
---

# Enrollment review: what changes (design, 2026-12-03, branch `arrumacoes`)

Part of [S7](CONTEXT.md). (The names below are the ones of the time.)

Decided with the owner (2026-12-03), after the `inscricao` review: the
«reach» goes (back to the full D3); the invitation is now also signed by the
admin key; the list exchange also becomes periodic, on the local network; the
family is only used after the single reinstall (the list gets no version).

*No «reach».* Revocations by whoever was in office always count (D3). The
«reach» was chosen by whoever removed: a lagging copy undid a revocation, and a
`familia.json` from before lost all of them. The price goes back to the one
already accepted: a removed and stolen key also revokes devices enrolled
later, and those come back with another identity. An entry from the
`inscricao` branch with the field still reads (the field is ignored).

*An invitation signed by the admin key.* An invitation's delivered list
carries, besides A's identity signature (which gives the number to compare),
A's admin key and its signature over `"pombo-convite-admin-v1\0" ‖ N's
fingerprint ‖ A's fingerprint ‖ list`. N checks both, and that this key is **in
office** in the list that arrived. The card shows A's name, «admin <name in
the list>», the start of the family's root and A's number. An ex-member without
a key no longer puts up a card. *(The `arrumacoes` review showed that a removed
admin with an earlier copy, and a revoked admin device with the key still in
office, did; the second is closed, the first is stated and warned about: see
[the tidying review](tidying-review.md).)* An invitation without this signature
is `assinatura_invalida` (there are no apps in use that speak the old format).
The exchange stays signed only by the identity (it is between members).

*Enrolling only after the «yes» (no ghost member).* A signs the enrollment
on a **copy** of the list and sends the invitation with it; it only writes the
copy to its list on the 202. With 409 `ja_em_familia`, or without an answer,
A's list stays as it was.
- *What each side observes:* with 202, A sees «invitation delivered» and N is
  already on A's list; with 409, «that device is already in another family» and
  nothing changed; without an answer, «did not arrive» and nothing changed.
- *Pre-mortem:* if the connection dies after N receives and before A reads the
  202, N has the card and A did not write. If N accepts, N's list has the
  enrollment. *(This was false: A answered 204 to whoever it did not have as a
  member. Fixed in the `arrumacoes` review: A merges N's list if it makes A a
  member.)* If A resends before that, it signs another equal enrollment: the
  list ends up with two, and N is a member anyway.

*Periodic exchange on the local network.* The app and `pombo receber`
exchange lists with the members they see on the network: 30 s after starting
and then every 10 minutes. Each round searches mDNS (3 s), and for each
announced device fetches the identity, checks it against the announcement's
short fingerprint and, if it is a member of this device's list, exchanges (as
after a send).
- *What each side observes:* nothing in sight; the lists merge on both sides.
  A revocation arrives at home, to whoever is on, within 10 minutes (plus the
  next round of whoever received it), on a network without an adversary.
  *(With hostile announcements the round could last minutes; the `arrumacoes`
  review added a cap and a budget.)* A revoked device gets 403 from whoever
  already knows and learns nothing; whoever does not know yet learns it from the
  next informed member that sees it. Away from home it still depends on the
  transfers until S8 (relay).
- *Failures:* a device that does not answer, or does not have us as a member
  (204), is skipped until the next round; no failure stops the loop. A
  member's exchanges do not spend the per-address limit; a 204 spends one token
  per round.
- *Pre-mortem:* halfway through an exchange, each side keeps its own list or
  the complete merge, as in the exchange after a send.

*Each admin's device (P14).* Appointing now carries the fingerprint of the
device that will keep the key (optional: old entries do not have it). The panel
says which device administers whom. Revoking that device warns that the key
does not leave with it and points to «Remove» (with the root, or the 48 h
request); a revoked device that still keeps a key in office gets a notice below
the members. And a key whose device was revoked **stops renewing** the validity
(its presences do not count for renewal): a stolen and revoked admin device
does not keep the family alive.

*Family only after the single reinstall.* The list has no version; devices
with different binaries may disagree on who is revoked. No real family exists
before the single reinstall at the end of S7, and that is when the first one is
created.

*The other findings* (P6–P13, O3): the invitation is checked off the
executor (`spawn_blocking`), like the exchange; the `familia.trava` lock only
opens if it is a regular file (without following links); loading rereads and
merges under the lock before writing the seen requests; a member without a pin
pins the root at the first start-up with a list that counts (it trusts that
file, and only that one); accepting an invitation only removes the card after
writing; the panel carries at most 500 members (with the total); the exchange
after a send has 5 s and a 403 is stated; `pombo familia inscrever` checks the
announcement's fingerprint. *(It was also said that signing and merging on the
client ran off the executor; only the reading did. Done in the `arrumacoes`
review. The presence on start-up stays synchronous, once, before serving.)*

**How it ended (2026-12-03, branch `arrumacoes`).** Checked on loopback and
with the app in a debug build on one machine; the periodic exchange between
real machines stays for the validation at the end of S7.
- `core::familia`: without «reach» (back to D3; an entry with the field
  reads). Appointing gets an optional device; the list knows each key's device;
  renewing ignores the keys whose device was revoked. The family key signs and
  checks messages.
- `rede::protocolo`: the delivered list's invitation and admin part (key and
  signature); the inviter's key checks both signatures.
- `rede::troca`: checking the invitation requires a key in office and returns
  the admin's name and the start of the root; inviting signs on a copy and only
  writes on the 202; exchanging has 5 s, reads the answer off the executor and
  states the 403; exchanging on the network and periodically (30 s, then 10
  min), in the app and in `pombo receber`.
- `rede::familia`: the lock only on a regular file; loading writes merging
  under the lock; a pin at the first start-up.
- `rede::painel`: each device says what it administers, the members' total
  and at most 500 members (this device first, then by name).
- `rede::receber`: the invitation is checked in `spawn_blocking`.
- App: the invitation card with the admin and the family; accepting only
  removes the card after joining; an «administers» tag, a notice when revoking
  and below the revoked; a note about the members cut.
- CLI: `--entrar` and the invitation notice state the admin and the family;
  `familia inscrever` checks the announcement's fingerprint; `revogar` chooses
  from the whole list; the status says who administers.
- `scripts/conduzir.py`: the test windows open on workspace 1, silently.
- New tests: an invitation without the admin key, with a stranger's key and
  a removed admin's; an invitation to someone who already has a family or does
  not answer leaves the list the same; 403 on the exchange; the periodic
  exchange checks the announcement's fingerprint; a FIFO on the lock; loading
  does not delete an entry written in the meantime; a pin at the first
  start-up; a revoked device's key does not renew; a panel with 601 members.
- Left to do: trying the app as an admin enrolling a `pombo` through
  `conduzir.py` (D-I11); the presence on start-up stays synchronous on
  start-up (it runs once, before serving).
