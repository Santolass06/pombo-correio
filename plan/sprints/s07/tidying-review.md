---
status: closed
---

# Review of `arrumacoes`: what changes (design, 2026-12-04, branch `nucleo`)

Part of [S7](CONTEXT.md). (The names below are the ones of the time.)

No cryptographic break, but two major findings. Decided with the owner
(2026-12-04): the lost 202 is closed at the exchange, merging when the
deliverer becomes a member; a removed admin's old copy stays stated and warned
about.

*The lost 202 (P1).* If the 202 is lost, N joins and A does not write. Until
now, N's exchange with A gave 204, because A does not have it as a member. Now:
on an exchange from someone A has as an outsider, A checks the list that
arrived, merges it on a **copy** and sees whether the deliverer becomes a
member in A's view. If so, it writes and answers as to a member. If not, it
discards and answers 204.
- It is safe because the list is the union of signed entries, and the view is
  A's after the union. An old copy does not undo a revocation. An entry of a
  removed key, signed after the removal, does not count.
- *What each side observes:* N sees the exchange run (200) and A's list
  reaches it. A now has N as a member. Whoever does not become a member sees
  204, as before.
- *Cost:* checking a list from someone who is not a member. It spends a token
  of the per-address limit (below), and gives it back if they become a member.
- *Pre-mortem:* if the connection dies halfway, A wrote or did not. If it did
  not, N's next exchange repeats.

*An invitation from a removed admin, or from a revoked device (P2).*
- Checking the invitation now requires the deliverer to be a member of the
  list it brings. If the key's appointment names the device, it must be that
  one, and it cannot be revoked.
- That closes the revoked admin device and the key used by another identity.
- *Not closed offline:* a removed admin, with a copy from before the removal
  and their own device. N does not have the current list.
  - The card now states the date of the list's most recent entry («list of 3
    Dec»): an old date is a sign.
  - N, once in, marks the family as **unknown** when members it exchanges
    with answer 204 and none has answered 200 yet: two, or the only other member
    if there is just one. With P1 closed, a 204 means «in my current view you
    are not a member». It stays only in memory (since the app started).
  - The panel warns («no member recognizes this device: ask for a new
    invitation») and offers **leaving the family**. Leaving keeps `familia.json`
    and the pin beside them (`.saida-<instant>`), without deleting, and only on
    a device without an admin key of this family.

*The list goes encrypted to its receiver (P3).* The announcement's short
fingerprint is public and `/identidade` is not authenticated: an impostor with
a member's public identity received the list. The exchange's and the
invitation's list now go in an envelope for the recipient's key: the same
encryption as the transfers, with the domain `pombo-lista-v1`.
- On the wire: the sender, the envelope, the sealed list (in hexadecimal)
  and, in the invitation, the admin part.
- The signatures do not change: they are over the plaintext list and the
  recipient. The receiver decrypts and only then checks.
- An impostor receives bytes it cannot open. Whoever receives from an
  impostor cannot open the envelope (`nao_e_para_mim`, not for me).
- The delivery limit becomes 34 MiB: 16 MiB of list, in hexadecimal.
- *Transition:* an earlier app sends the list in the clear and the new one
  does not read it (400). *(It was 422, not 400. Since S7b the routes were
  renamed: another version gets 404, which is stated as «different version»;
  see [core-review.md](core-review.md), P9.)* No real family exists before the
  single reinstall.

*The periodic round with a budget (P4).*
- Before any request, only the announcements whose short fingerprint is a
  (not revoked) member of this device's list are considered, up to 16 per
  round.
- The identities are fetched in parallel (up to 4 at a time), with a 3 s
  timeout each and 30 s for the whole round.
- The interval counts from the start of the round, and a late round does not
  push the next.
- *What is observed:* a silent announcement costs at most 3 s, within the
  round's 30 s. Copying a member's fingerprint is still possible, but no longer
  gets the list (P3).

*The per-address limit admits at the door (P5).*
- A layer before reading the body, on the three routes, **reserves** a
  token. Without a token, it answers 503 `cheio` with `Retry-After: 6`, without
  reading the body.
- The token is given back when the request ends in accepted work: an offer
  from an accepted device, an exchange between members (or that ends up between
  members, P1).
- A burst of 64 concurrent requests lets 10 through.

*Off the executor, and without checking twice (P6).*
- The exchange client and the invitation sign and merge in `spawn_blocking`
  (the functions now take an `Arc` of the family).
- Merging returns at once, without checking anything, when the other list
  brings no new entries: the case of almost every exchange.

*Touch-ups.*
- P7: the app says, like the terminal, that nothing changed on «already in a
  family».
- P8: a final name that is a symbolic link, valid or not, moves to the next
  name.
- P9: the app also revokes by name or fingerprint, for the members the panel
  does not show.
- O3: a `familia.json` that disappears with the app open is rewritten with the
  list in memory (leaving the family is done through the app or the terminal,
  not by deleting the file).
- O4: the exchange now has 5 s without receiving anything and 60 s in total,
  instead of 5 s in total.
- O5: the revoked in the panel also stop at 500, with the total.
- Stated: O1 (an earlier appointment, without a device, renews as always) and
  O6 (no list version; an earlier binary accepts an invitation without checking
  the admin key; it only exists in testing). O2 (a FIFO or link in the lock's
  place) was already stated. O7 (`terminal.py` sometimes fails on Ctrl+C)
  predates this branch and stays for when the terminal is touched.

**How it ended (2026-12-04, branch `nucleo`).** Checked on loopback, with
`testar.sh` and with the app in a debug build on one machine (the encrypted
invitation from `pombo` to the app passes in `conduzir.py`). Between real
machines stays for the validation at the end of S7.
- `core`: merging returns without checking when there are no new entries; the
  most recent entry; sealing and opening the list (domain `pombo-lista-v1`).
- `rede::protocolo`: the encrypted list (encrypting the delivered list and
  opening it).
- `rede::troca`: invitation and exchange go encrypted; checking the
  invitation requires the deliverer to be a member and, if the appointment says
  so, the key's device; serving the exchange merges the list of whoever becomes
  a member; inviting and exchanging take an `Arc` of the family and sign,
  encrypt, decrypt and merge in `spawn_blocking`; the exchange client has 5 s
  of reading and 60 s in total; the periodic round filters by members (up to
  16), 4 at a time, 3 s per identity and 30 s per round, with an `interval`
  that skips lost rounds; the invitation knows its list's date.
- `rede::familia`: recognized, does not recognize me, unknown, leave (keeps
  the file and the pin beside them); merging keeps the list in memory if the
  file disappears with the pin there; after leaving in another process, the
  next write is refused instead of reviving the family.
- `rede::limite`: reserve (check and spend under the same lock) and give
  back.
- `rede::receber`: the per-address layer reserves before the body (503 with
  `Retry-After: 6`); an accepted offer and an exchange between members give the
  token back; a symbolic link on the final name never counts as the same file.
- `rede::painel`: revoked up to 500 (those keeping a key first) and the
  revoked total; unknown; revoking by name and choosing (moved here from the
  CLI).
- App: the list's date on the card; the unknown-family notice with «Leave the
  family» (two taps); revoking by name when the members are cut; «already in a
  family» says nothing changed; a note about the cut revoked.
- CLI: `pombo familia sair`; the list's date in the invitation notice; the
  status warns of the unknown family and of the cut revoked.
- New tests: each invitation condition isolated (removed key, another
  device's key, the deliverer not a member, the deliverer revoked); the lost 202
  closes at the exchange; a removed admin's old copy warns and lets one leave;
  the limit before the body (503 and `Retry-After`); a burst of 64 lets 10
  through; exchanges between members do not exhaust the limit; a round with 50
  silent announcements ends in under 6 s and only contacts the member; the file
  that disappears; unknown; the encrypted list only opens for its receiver; a
  valid link on the final name. Mutations on the new conditions: every one
  breaks a test.
