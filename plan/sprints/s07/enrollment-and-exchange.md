---
status: closed
---

# Enrollment, list exchange and renewal (design, 2026-12-03, branch `inscricao`)

Part of [S7](CONTEXT.md). (The names below are the ones of the time.)

Decided with the owner: enrollment in person by the **safety number** (the
QR stays for the remote invitation, in S9); lists are exchanged **at every
transfer**; validity renews with **an admin's presence**.

*Enrolling (happy path).* The new device N is on, without a family. On an
admin's device A: «Enroll a device» lists those on the network (the ones on
the devices screen); N is chosen. A fetches N's identity (`/identidade`,
checked against the announcement's fingerprint) and shows N's number; it is
compared with the one N shows in Settings. «They match»: A signs the enroll
entry (with the admin key) and sends N an **invitation**,
`POST /familia/convite`, with the list, A's identity and A's (identity)
signature over `"pombo-convite-v1\0" ‖ sha256(list) ‖ N's fingerprint` (since
the enrollment review, also A's admin key's, which must be in office). N checks
the signature, that the list has an enrollment of N that counts, and that N is
not in another family; it shows «A invites this device to the family <start of
the root>» with **A's number**, to compare, and answers 202. N accepts: it
follows the list and **pins the root** (`familia-raiz`, beside it). In the
terminal, `pombo receber` refuses invitations and shows the number;
`--entrar "<A's number>"` accepts that device's invitation.

*What each side observes:* A sees «invitation delivered; accept on the other
device» (202), and N is already on A's list. N sees the invitation card; after
accepting, the Family tab with the list. If N refuses, or never answers, it
stays enrolled on A's list without having joined: A sees it as a member and can
revoke it. For N, a refused invitation leaves nothing.

*Invitation failures:*
- N does not answer, or the connection drops before the 202: A says the
  invitation did not arrive; the enrollment stays on A's list (repeating does
  not sign again, «why not» sees it; the invitation is resent).
- N is already in a family: 409 `ja_em_familia` (already in a family); A says
  so.
- A signature that does not check, a list without a valid enrollment of N, or
  a list without admins: 403 `assinatura_invalida` (no separate code was
  created); N shows nothing.
- A repeated invitation: N's card is one per inviting device (it replaces).
- N accepts after A revoked N in another copy: N follows the list it has; the
  revocation arrives at the next exchange and cuts.

*Pinning the root (closes L7).* On joining (accepting the invitation) or on
creating, `familia-raiz` is written with the root's public key. On opening, a
`familia.json` of another root is not followed and gives the usual problem (as
it already does with the admin key). Exchanges and invitations of another root
are ignored.

*Exchanging lists.* After a send that ended well, the sender makes
`POST /familia/troca` to the destination with its list; the destination merges
it if it is of the same root and answers with its own; the sender merges the
answer. Merging is a union of signed entries, checked one by one: it does not
need to know who is in charge. Whoever has no family, or is of another, answers
204 and merges nothing. *Privacy:* the list is given to whoever presents a list
of the same root: any device that was ever in the family. It is written down.

*Renewing (closes L1).* Validity restarts when a **new entry that counts**,
signed by the root or by an admin in office, comes in, through an exchange or
one's own signature. Contact with a member, alone, no longer renews. Admin
devices sign a presence entry when their last one is more than 7 days old (by
the signer's clock; on start-up and before each exchange). A quiet family
renews like this as long as an admin turns the device on; a device revoked
elsewhere renews nobody.

*Pre-mortem (if the connection dies now):* halfway through the exchange,
each side keeps its own list or the complete merge (applied in one go); the
exchange is after the transfer, which already ended and does not change.
Halfway through the invitation: N shows nothing or shows the card; A does not
know and says it did not arrive; it is repeated.

*Left out:* the QR and the remote invitation (S9); exchanging without a
transfer (periodic, with whoever is seen on the network); the «revoked; N of M
devices already know» notice needs to know what the others have, and stays for
S8 (relay).

**How it ended (2026-12-03, branch `inscricao`).**
- `core`: a presence entry (only from appointed admins; the root does not need
  it), which does not change the state and does not show in the panel's log.
  The list says whether any new entry counts and is the root's or an admin's in
  office; the last presence; the ids.
- `rede::familia`: merging and signing renew only through that; renewing by
  contact went (L1 closed). Presence signs when the last one is 7 days old or
  more. Following writes `familia-raiz` before the list, and loading checks it
  as it already checked the admin key (L7 closed for whoever joins by
  invitation; whoever already followed a list without a pin only got it pinned
  from the next review on, at the first start-up).
- The delivered list on the wire: the list, the deliverer's identity and the
  signature over a domain (`pombo-convite-v1\0` or `pombo-troca-v1\0`) ‖
  receiver's fingerprint ‖ list. An invitation does not serve as an exchange,
  nor for another device. A new refusal `ja_em_familia` (409).
- `rede::troca`: checking the invitation, serving the exchange, inviting,
  exchanging, accepting, the identity at an address. **Tighter than the
  design:** the exchange is signed too, and it only answers and merges when the
  requester is a member of the answerer's list; a revoked device gets 403
  `revogado`, an outsider 204. That way an ex-member does not pull fresh lists.
- Server: `POST /familia/convite` (202, and an invitation event) and
  `POST /familia/troca` (200 with the list or 204).
- CLI: `pombo familia inscrever <destination> [--confirmar N]` (without a
  number it shows it and exits with 3; already in a family, 5);
  `pombo receber --entrar "<number>"`; an exchange after each successful send;
  presence on starting `receber`.
- App: the invitation card in the Family tab (accept/refuse; in memory, one
  per inviter, up to 8), «Enroll a device» with the devices in sight and the
  number to compare; an exchange at the end of each batch of sends; presence
  on start-up.
- Tests: `core` (renewing only with admin entries; a removed admin's presence
  does not renew), `rede::familia` (weekly presence, renewing whoever receives
  it, pin), `rede::troca` and `rede/tests/convite.rs` (two servers on loopback:
  invitation, accepting, repeated invitation, exchange in both directions, a
  revoked device without an exchange), `scripts/familia.sh` (two `pombo` on
  loopback) and `scripts/conduzir.py` (an admin `pombo` invites the app, which
  accepts through the card).
- **Where it is proven:** only on loopback, on this machine, with the app in
  debug. Between machines stays for validation.
- **To do, known:** suggesting to revoke the old identity when a reinstalled
  device joins again; the list-expiring notice to admins; the app's invitations
  are lost on closing it. In the terminal, running `pombo familia …` with a
  `pombo receber` open on the same data folder leaves the receiver with the old
  list in memory, and its next exchange writes it over: close the receiver first
  (it goes to the tidying).

#### What each side observes

- **The sender** to an unknown device opens no transfer: it sees the number
  to compare.
- **The receiver** from an unknown device sees «accept this device?» with the
  number; from a member, receives without a question; from a revoked device,
  always refuses.
- **The revoked device** gets a refusal by code («revoked»), which it shows as
  text in its language.
- **The admin** sees «revoked; N of M devices already know».
- **Whoever joins** sees the request, the number and a button; the texts of
  these screens are written before the code.
- **A list about to expire:** a notice to the admins 30 days before.

#### Pre-mortem

- The revoked device is off: it does not matter, the others are the ones who
  refuse it.
- Two members only on the local network, without the new list: they accept
  the revoked device until the revocation reaches them through any member who
  has it. Validity limits the grant; local acceptance made before the revocation
  also falls when it arrives.
- The connection drops halfway through the list exchange: each side keeps its
  own or the complete merge, never halfway (the merge applies in one go).
- An admin and the root are lost together: the family is recreated and the
  devices pair again. Whoever steals the paper is the root: keep it like a
  passport. The stolen file only counts with the password.
- The device's clock very wrong: it does not affect validity (counted by
  duration); only the log shows wrong times.

**What revocation does not do.** It does not delete files already received.
The «delete the identity» order is only carried out if the device still runs
the real app; on a compromised device there is no guarantee. The real
protection is the others refusing.
