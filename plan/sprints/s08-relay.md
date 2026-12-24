---
description: sending to a device that is off or away through the family's own relay; then settings, and a family that copes without its admin
status: planned
---

# S8: the relay

Rewritten on 2026-12-14 from the detail session
([record](../grill-s8-relay.md), which keeps the reason for each decision).
**Approved by the owner on 2026-12-14.**

Four blocks, each ending in something that runs:
**S8.1** the relay and sending, **S8.2** settings, **S8.3** updates on every
platform, **S8.4** the family without its admin (S8.3 split out on
2026-12-18). A family with no relay keeps working as today, on its local
network.

## S8.1: the relay and sending

### Design

**What the relay is.** A program on an always-on computer, the first one at
the owner's home. It keeps sealed bytes under a random identifier and hands
them back. It has no key, so it knows neither the name nor the type nor the
content. The receiver still opens and checks every chunk, as on the local
network.

| The relay knows | The relay does not know |
|---|---|
| which device collects, by its fingerprint | who deposits, only that it is of the family |
| sizes, times and the addresses that connect | names of people, devices and files |

**Happy path.**

1. The sender tries the receiver directly. With no answer, it goes to the
   family's relay.
2. The relay proves its identity with the key the family has pinned; the
   sender proves it knows the family's secret.
3. The sender deposits the sealed offer and the chunks. The relay answers
   "kept" only once they are on disk, or "delivered" once the receiver
   confirmed them. Only then does the app say it may be switched off.
4. The receiver holds one idle connection to the relay and learns that
   something waits. It proves who it is, asks the person (S8.2's simple mode
   aside), collects, checks and confirms. The relay deletes.

**Finding the relay.** The last address that worked, then the family's domain
if it has one, then a record on the public DHT, encrypted for the family and
renewed each hour. The record is only a hint: our signature does not fit in
its 1000 bytes, so what counts is the relay proving its key on connecting.

How finding it works (`net/src/beacon.rs`, `relay/src/announce.rs`, decided
2026-12-22 with the crate `mainline`, owner):

- The relay keeps a random `beacon` in its folder: an Ed25519 seed, since the
  list takes no other signature, and a secret that encrypts the record. They
  do not come from its fingerprint, or anyone who once reached the relay could
  follow the home's address or cover the record with a newer one.
- The record holds up to four addresses, padded to one size: the one the
  list's nodes see from outside, with the relay's port (or `--public`), and
  the one on the home network. Renewed every half hour and when the home
  network's address changes; a change only outside waits for that half hour.
- A member asks the relay for the beacon, proving itself as when it collects,
  and keeps it beside the family's list with the last address that worked.
  Only the public half of the signing key is handed out, so a member reads the
  record and cannot write one.
- A device looks only when the relay answers at no address it knows: at once,
  then after 1, 2, 4 minutes and so on up to every 30, for a minute at most.
  It tries every address found, and one counts only after the relay proves its
  pinned key there. A send that waits follows the address found.

Pre-mortem: a device that never reached the relay has no beacon and must do it
once at home; with the router closed or behind CGNAT the address is found and
does not answer, and the file waits; a computer whose clock went back publishes
a record older than the last, ignored until the clock is right; a relay whose
folder was lost has another identity too, and the admin chooses it again.
Proven on loopback with a list of ten nodes, and on the real one from the
home network (2026-12-22, `scripts/relay-remote.sh`): the relay on the
Raspberry Pi moved to another port with nobody told, and two devices on the
laptop found it in 2 and 3 s. Not yet from a phone on mobile data.
The family's own domain is optional: the admin writes `relay.example.org:53912`
instead of an address, and the signed list carries the name beside the address
it had then. Every device looks the name up each time, together with the
addresses it knows, and the first where the relay proves its key wins; so a
device that never was at home finds the relay too. Whoever answers for the
name can only make it fail.

**Keys.** Each device publishes a new encryption key every day and deletes the
old one 8 days after publishing the next. A file waits at most 7 days, so the
key it was sealed to still exists. Each part of a large file wraps
the transfer key again to the receiver's newest key, so no key has to live
longer because of it.

How the daily keys work (decided 2026-12-16, written before the code):

- Each device keeps its keys in `keys`, beside `identity` (owner-only). A key
  is an X-Wing seed with its number and the time it was published.
- At start and whenever it is asked, the device publishes a new key if the
  newest is a day old, or claims a time more than a day ahead (a clock that
  jumped back). It deletes a key 8 days after the next one was published.
  Proved by a property test: a key that was the newest at a moment stays held
  for at least 8 days after it.
- `/v6/key` answers with the newest key, its number and time, signed by the
  identity (`Domain::RotatingKey`). The sender checks the signature against
  the identity it already confirmed and seals the transfer key to that key.
- The receiver tries the keys it holds, newest first, and refuses an envelope
  sealed to the identity's own key: a file is only ever sealed to a key that
  will be deleted. The family list and invitations stay on the identity's key.
- What each side sees: the sender cannot get a valid key, so nothing is sent
  ("the destination did not prove its key"); an offer that waited past the
  deletion is refused as not for this device, and sending again fetches the
  new key. If this connection dies between the key and the offer, nothing was
  sent and the next attempt fetches the key again.

How deposit and collect work (decided 2026-12-16, written before the code):

- The relay is its own program, `relay/`, with its own protocol version
  (`/r1/...`) so it can change without a new device protocol.
- **The key of a device that is off.** Each device puts its newest signed key
  at the relay whenever it changes (`PUT /r1/key`). The relay keeps, per
  fingerprint, the one with the highest number whose signature checks; it
  cannot make one. The sender checks the signature against the identity it
  confirmed, exactly as with `/v6/key`. A key published more than 7 days ago
  is refused by the sender ("the destination has been away for over a week"),
  since the file would outlive the key.
- **Deposit.** `POST /r1/deposits/{fingerprint}` takes the same signed offer
  as the local network and answers a random identifier; `PUT
  /r1/deposits/{id}/chunks?from=n` appends sealed chunks and answers how many
  are on disk after `sync`. "Kept" is that number reaching the total.
  `GET /r1/deposits/{id}` tells the sender kept, delivered or gone.
- **Collect.** The receiver holds `GET /r1/waiting/{fingerprint}` open (it
  answers at once if something waits, else after a minute with nothing). For
  each deposit it runs the offer through the same checks as a local offer,
  then reads `GET /r1/deposits/{id}/chunks?from=have` into the same chunk
  reception as a local send: the same verification, resume and publication.
  Then it signs `POST /r1/deposits/{id}/delivered` and the relay deletes the
  chunks, keeping a small record 7 days for the sender.
- **A repeated offer** stays refused on the local network. At the relay, an
  offer already seen is collected again only while its file is half here (a
  collection cut midway resumes); otherwise it is confirmed without being
  received, so a lost confirmation or a replayed deposit never brings a file
  back.
- **Since "who may use it" landed** (2026-12-22), the relay listens on every
  network of its computer, or on the address `--listen` gives; one address
  holds at most 64 connections open, so it cannot shut the family out.

Who may use the relay (decided 2026-12-16, written before the code), in four
steps, each with its own commit:

1. **The relay's own key** (done 2026-12-16: `Signed` in `net/src/relayed.rs`,
   proven by `kept_is_believed_only_signed_by_the_confirmed_relay` and
   `a_relay_other_than_the_one_confirmed_gets_nothing`, and by hand with the
   binaries). `pombo-relay` makes an identity in its folder on
   the first start and shows its safety number. A device confirms it once,
   like another device, and keeps it pinned (`relays.json`); later the family
   list carries it. The relay signs «deposited» and every «kept» answer over
   a random number the device sent with the request, so a machine posing as
   the relay cannot make the sender believe a file is kept. What the
   collector reads needs no signature: the chunks are checked end to end, and
   a posing relay can only withhold.
2. **The collector's proof** (done 2026-12-16: `Proof` in
   `net/src/relayed.rs`, proven by
   `only_the_device_a_deposit_is_for_sees_it_or_reads_it`, and by hand: a
   stranger asking for the list gets 403). Within the five minutes, someone
   who watched a request on the network can repeat it and get sealed bytes,
   which they cannot open; encrypting the link closes this. Each request for a device's waiting list,
   chunks or confirmation carries that device's signature over the relay's
   fingerprint, the route and the time (within five minutes either way),
   under its own domain. The relay checks it against the identity the device
   published with its key. Others get nothing, not even whether something
   waits.
3. **The family's secret.** Depositing and publishing a key need a proof made
   with a key derived from the family's secret, over the request and the
   time. The relay holds that derived key for each family it serves, never
   the secret itself. At each revocation the secret changes, so a revoked
   device is refused at the relay too.
   **Open, for the owner (2026-12-16):** the list today names members by
   fingerprint and holds no shared secret, so this needs a new act in the
   list (the secret sealed to each member, new at each revocation and
   enrolment), and the relay needs to learn each new access key from someone
   it trusts. Who: (a) the admins, whose keys the relay is given at setup and
   which they keep up to date; the relay learns the admins' keys and nothing
   about the members; a lost admin replaced with the root must set the relay
   up again; or (b) the whole signed list, checked from the root as the
   devices check it; nothing to keep up to date by hand, but the relay learns
   every member's name and fingerprint. The access key is a signing key
   derived from the secret and the relay's fingerprint, so the relay holds
   only its public half, cannot forge a deposit, and one relay's key opens no
   other. Or (c), proposed by an outside review on 2026-12-18: the admins
   sign a list of the members' fingerprints only, with no names, which the
   relay checks from the family's public root; nothing to keep up to date by
   hand and no names at the relay, though it still learns how many members
   there are and their fingerprints. **Decided by the owner on 2026-12-18:
   (c).** Done 2026-12-19 as «the family at the relay» below, gating on the
   destination since the relay never learns the sender.
4. **The sender inside the envelope** (protocol 7; done 2026-12-16, proven
   by `the_receiver_learns_the_sender_and_the_manifest_only_on_opening`,
   `every_field_of_the_offer_is_signed` and
   `only_the_holder_of_the_token_withdraws_and_that_ends_the_collection`, and
   by hand: nothing the relay keeps for a deposit names the sender). The
   sender, its signature and the manifest are sealed together: a signature in
   the clear could be tried against the public keys the relay collects. The offer's sender, today
   in the clear, moves into the sealed part, on the local network too: the
   relay and anyone watching stop learning who sends. The receiver opens the
   envelope, then checks the signature. Cancelling at the relay then uses a
   random token chosen by the sender, of which the relay keeps only the hash.

Pre-mortem: if the connection dies after the relay kept a chunk but before the
signed answer arrives, the sender asks again and gets a signed «kept» for what
is there; a sender never counts as kept what it did not see signed.

**The family's secret** changes by itself at each revocation. A device that was
off is refused with the old one, proves its identity, and receives the new list
and secret sealed to it. A revoked device gets neither.

**Space.** 20 GB per family by default. One file takes at most half of it; a
larger one passes in parts, each deleted once confirmed. New files are refused
when the disk has less than 20 GB free. What arrives stays in memory while the
machine uses less than 80% of it, and goes to disk above that or when the
receiver is not there.

**Chunks.** 256 KiB up to 256 MiB, 1 MiB up to 16 GiB, 4 MiB above. Both ends
work it out from the file's size and refuse any other.

**Parts** (designed 2026-12-16, before the code). A file larger than the
relay's largest deposit (half the family's space, 10 GiB by default) is left
in parts of whole chunks. Every part carries the same signed offer, so the
same file, key and session; a part adds only where it starts (`first`, a
chunk number) and its own sealed length. Part `k` holds chunks
`[k·P, min((k+1)·P, total))`, with `P` the most whole chunks under the
largest deposit.

- *Sender:* deposits part 0 and waits for it to be confirmed, then part 1,
  and so on; only after the last part is kept may the device be switched
  off, and the card says so («part 2 of 3 at the relay: keep this device on»).
  A part that fails resumes like a deposit today.
- *Receiver:* the first part opens the offer and starts the partial file as
  a local send does; each later part is the same offer seen again with its
  partial file here, which the replay rule already collects. It takes a part
  only when `first` is where its partial file ends, and confirms it with
  `have = first + the part's chunks`; the last confirmation is the whole
  file's, after its root checks.
- *Relay:* a part is a deposit with `first`; it deletes a part on its
  confirmation, as today. The total it checks a confirmation against is
  `first + the part's chunks`.

Pre-mortem: if the connection dies between parts, the receiver keeps what it
checked and the sender deposits the next part only after it saw the last one
confirmed, so a part is never sent twice nor skipped; if the receiver lost its
partial file meanwhile, it refuses a part that does not start where it ends
and the sender starts over from part 0, told so. Found while writing the code:
the receiver has seen the offer's nonce already, so part 0 again would be
taken as a replay and confirmed unread, and part 1 refused again, forever. A
receiver that declines a part forgets the offer's nonce, and the sender starts
over at most three times. Done 2026-12-18, on loopback:
`a_file_larger_than_the_relay_takes_goes_in_parts_and_arrives_whole` and
`a_receiver_that_lost_its_partial_file_between_parts_gets_the_file_from_the_start`
in `relay/tests/collecting.rs`. Lean proves that the parts
cover every chunk exactly once and that the confirmations add up to the total,
tied to the code by a differential test.

**The file's root stays home** (designed 2026-12-18, before the code; found
by an outside review). Until now the transfer's id on the wire was the
Merkle root of the file's plain bytes: in the LAN's URLs, in the signed
acceptance, and so in every confirmation the relay reads. Anyone holding the
same file could tell it was being sent. On the wire the offer's session (its
random nonce) takes its place: `/transfer/{session}/chunks`,
`/cancel/{session}`; the acceptance signs the nonce, `have` and the session,
and a cancellation signs the session. Inside each device the root still names
the partial file, so resuming and refusing the same file twice work as
before; the receiver finds the root by the session of the offer it accepted.
Pre-mortem: chunks or a cancellation for a session nobody accepted get the
same answers an unknown id got; two offers of the same file have two sessions
and still meet at one partial file, as today; a session is 128 random bits,
so two never meet by chance. Protocol 7 is not released yet, so its vectors
are rewritten instead of a new version.

**The encrypted link** (designed 2026-12-19, before the code). The relay
makes its own TLS key and self-signed certificate once and keeps them beside
its identity, both in one owner-only file (`tls`). It speaks only TLS
1.3 with X25519MLKEM768 (rustls on aws-lc-rs, the owner's choice of
2026-12-19). No certificate authority vouches for it; instead the relay's
identity, which every device already pins by its fingerprint, signs the
certificate's hash (`GET /r1/certificate?nonce=`, a signed answer like the
others). A device first opens a probe connection that accepts any
certificate and only records its hash, checks the identity's fingerprint and
the signed hash against what it recorded, and from then on its client
accepts that one certificate and no other. One function in `net` makes every
client that talks to a relay, so no code path can reach it in clear.
Pre-mortem: someone in the middle shows their own certificate and cannot
sign its hash with the relay's identity, so the device gets nothing and says
the relay did not prove itself; the relay loses its certificate file and
makes a new one, which the device proves again the same way, with no new
confirmation by the person; a slow client that never finishes its handshake
holds only its own task, since handshakes run beside the accepting loop and
give up after ten seconds; the local network stays plain HTTP, since its
content is sealed and there is no name to pin.

**The family at the relay** (designed 2026-12-19, option (c)). An admin's
device hands the relay the family's root public key at setup, then keeps it
up to date with a roster: the members' fingerprints, a number that only
grows, and the time, signed by an admin, sent with the root's appointment
acts that make that key an admin. The relay checks the appointments from the
root, as the devices do, and keeps the roster with the highest number. Only
fingerprints in it may deposit and publish a key; collecting already needs
the collector's own proof. The relay learns the admins' names from the
appointments (accepted by the owner on 2026-12-19) and no member's name.
Pre-mortem: a revoked device is out at the next roster, which its admin's
device sends on revoking; an admin removed by the root still holds its key,
so the relay also takes the root's removal acts and refuses a roster from a
removed admin; two admins sending at once both raise the number and the
higher one wins, and since each is built from the whole list they agree; a
relay that never got a roster refuses every deposit, which the sender is
told as "the relay does not know this family".
**Decided by the owner on 2026-12-19, while building it:** the relay does
not know who deposits, since the sender is sealed inside the envelope, so it
takes a deposit only for a destination on the roster, and a key only from a
member; the sender stays hidden from the relay. The relay's owner admits a
family once by its code (`pombo-relay --family`, shown by `pombo family
status`). Built 2026-12-19, proven on loopback, on the Raspberry Pi.
**Corrected on 2026-12-22:** the relay checked only the root's acts that came
with each roster, so a removed admin could leave its removal out. It now
keeps the root's acts and merges them. The roster also carries the revoked
fingerprints, which add up and are never taken back, so an admin behind the
times cannot let a revoked device in; what waits for a revoked device is
deleted with its key.

**Limits** (2026-12-22). Each family has 20 GiB of its own, one address (one
/64 on IPv6) may hold half of that, and a deposit counts for at least 1 MiB,
so many tiny ones do not get past. The address of a deposit is kept in memory
only, never on disk. Refused requests are not counted by address: one refused
device would silence the admin behind the same address, and a refusal is
cheap.

**Which relay the family uses** (designed 2026-12-22, before the code). The
family list carries it: an act signed by an admin with the relay's
fingerprint and address, or with none to stop using it. The newest one from
an admin in office counts, as with the validity. So the number is compared
once, by the admin, and every member follows the relay without a question.
Each device publishes its key there, collects from it, and leaves there what
a member that does not answer should receive. A member is found by the name
the list gives it, even if this device never met it.

- The device follows a change at once: a change in the list ends the wait it
  holds open at the relay, so a revocation is also handed over at once
  instead of within the minute the wait lasts.
- The relay still serves only a family its owner admitted (`--family`). The
  two halves stay apart: whoever runs the relay admits the family, and an
  admin points the family at the relay.

Pre-mortem: an address that no longer answers leaves the family on its local
network, as without a relay, and the admin signs the new one (the DHT record
comes later); another machine at that address cannot prove the fingerprint
and gets nothing; a removed admin's act stops counting with its author, and
the one before it applies again; two admins choosing at once end with the
same relay everywhere, since the order of the acts is the same everywhere; an
address nobody can read is ignored, never an unreadable list; a dishonest
admin can point the family at a relay of their own, which would see sizes,
times and addresses and no content, and the act is in the log for all to see.
Done 2026-12-22 in the terminal (`pombo family relay`), on loopback:
`a_member_follows_the_relay_the_family_chooses_and_moves_with_it`, and with
the real programs in `scripts/family.sh`. In the app since the same day.

### What each side sees when it fails

| What happens | Sender | Receiver | Relay |
|---|---|---|---|
| the connection dies while depositing | "waiting for the network", resumes by itself | nothing yet | keeps what is whole, deletes it after 7 days |
| the connection dies while collecting | "kept at the relay" | resumes from what it has | keeps it until confirmed |
| the confirmation is lost | "kept" until the next contact | has the file; confirms again without asking | hands the confirmation on, then deletes |
| the power fails before "kept" | was never told it could switch off; sends again | nothing | loses what was in memory |
| 7 days go by | "not collected", may send again | nothing | deletes |
| the sender cancels | "cancelled" | the notice disappears | deletes |
| the relay is full | refused before sending, with the reason | nothing | refuses |
| the receiver lacks the space | refused before sending, when the receiver is there; otherwise told later | told how much is missing | keeps it until the 7 days |
| the relay's address changed | finds the new one and resumes | the same | publishes the new one within half an hour |
| somebody poses as the relay | refuses, without sending | the same | does not apply |
| the receiver is revoked meanwhile | told it was not delivered | refused | deletes what waits for it |

**Pre-mortem:** if this connection dies now, the sender assumes nothing was
kept beyond what the relay acknowledged, the receiver keeps every chunk it
checked, and the relay deletes only on a confirmation, a cancellation or the
deadline.

### Pieces

First, what could sink the design, before building on it:

- [x] **The DHT** finds the relay from the home and from a mobile network. If
      it does not, a domain becomes the default and the owner decides again.
      From the home network (2026-12-14, a throwaway script): a signed record
      of 900 random bytes kept by 12 of 12 nodes, found 3 times in 3 within a
      minute, in about 14 s each. From a phone's mobile data: the
      record published at home found 2 times in 2, and a new one kept by 12 of
      12 and found. The relay and the devices do it by themselves since 2026-12-22, proven from the home network.
      A record published once and never renewed, looked for every 15 minutes
      from the home network (2026-12-23): found 18 times in 19, in 0.1 to
      0.4 s, still there after 4 h 30, when the measuring was stopped; the one
      miss was at 75 minutes. The relay renews every 30 minutes.
      With the real programs (2026-12-24): the relay on a Raspberry Pi at
      home, port 53912 forwarded by the router, and the tablet on a phone's
      mobile data. It learned the way at home, and 66 s after it changed
      network it had found the relay by the public list. 5 MB each way arrived
      byte for byte, the one towards home in 11 s, and a file reached the app
      swiped away, with its notice within 5 s.
- [ ] **The idle connection:** its battery cost over a whole night on Android,
      asleep, and whether the notice still arrives.
      The night of 2026-12-23 on the tablet (Android 17, 9 h 19 off the
      charger, receiving with the app closed, asleep 99 % of the time)
      measured the listening alone, since the app had no family and so no
      relay: the tablet went from 63 % to 59 %, and Android puts 8 mAh of its
      9230 on the app, about 0.1 %. The service ran the whole night, and in
      the morning, awake on the cable, the app answered on the network.
      Missing: the same night with a relay, and a notice sent while it sleeps.

Then, in order:

- [x] **Received files on Android** go to the downloads folder, with an "Open"
      button. Proven on the tablet over Wi-Fi (Android 16, 2026-12-14,
      `scripts/android.sh`): what could not be handed over stays in the app and
      goes on the next start. While it is handed over it takes twice its size. Sending the same file again
      does not duplicate it, unless the one in Downloads changed: proven on
      loopback, still to run on the tablet. Android 8 and 9 ask for a permission: not tried.
      With the app swiped away there is no window, and Android's plugins do
      not answer without one: the notice comes, and the file waits inside the
      app. It used to wait until the app started anew; since 2026-12-24 it
      goes the moment the app is opened (`scripts/android-relay.sh`, which now
      waits for the window to be gone before it sends).
- [x] **A file received with the app swiped away goes to Downloads at once,**
      without opening the app: the service has to do the copy itself, since it
      is what stays alive. Design (2026-12-24): with no window, the app leaves
      a request in `copies/`, as it already does with the notices, and the
      service copies through its own context and leaves the answer beside it.
      Whoever deletes the request owns it, so a file is never copied by both:
      a request nobody took in 30 s is withdrawn and the file waits for the
      app to be opened; one that was taken is waited for, however large the
      file. The deliveries stay under one lock, so opening the app during the
      copy waits for it. If the copy fails, the unfinished entry is removed
      and the file waits as before. If the process dies during it, Android
      drops the unfinished entry later and the next start delivers the file.
      Only from Android 11, where an entry can be hidden until it is whole;
      older ones wait for the app to be opened.
      Proven on the tablet (Android 17, 2026-12-24, over the cable): with no
      window, a picture kept its date from 2020 and is in the gallery's index,
      1.2 GB were in Downloads 45 s after the send began, and the same file
      sent again is not there twice. Left out: with a folder chosen by the
      person and no window, the copy goes there but was not tried on a device,
      and a file sent again is kept twice.
- [x] **Chunk ranges** (protocol 6): 256 KiB up to 256 MiB, 1 MiB up to
      16 GiB, 4 MiB up to 128 GiB; a manifest with any other size is refused,
      and a file that changes size while it is hashed is refused before the
      offer. At most 32 768 chunks, a quarter of before, so the largest offer
      shrank too. On this laptop, a 256 MiB file costs the same CPU with 256 KiB
      as with 1 MiB chunks; the disk's sync varies from 0.8 to 4 s in both.
      The 4 MiB range with cuts (2026-12-22, simulated network, this laptop): a
      16.5 GiB file cut seven times arrived byte for byte; a cut costs at most
      the chunk on its way (at 10 Mbit/s, 6 s of sending kept 4 MiB), and each
      new try reads the whole file again first, about 10 s for this one.
      Sending the whole list of hashes again on a resume was weighed and stays:
      about 60 bytes for each chunk, so at most 2 MB, less than the chunk a cut
      already costs in such a file.
- [x] **The file's date** travels sealed in the manifest and is set on
      arrival (to the second); the permission to run is not carried. Proven on
      loopback with the real program; on Android it is set on the copy in
      Downloads, not yet seen on the tablet.
- [x] **Space** at the receiver checked before starting: the file's missing
      bytes, plus its copy on the way to Downloads on Android, plus 64 MiB kept
      free. The sender is told nothing was sent; the receiver, how many MB to
      free. When the space cannot be read, nothing is blocked. Proven on
      loopback; the Windows call (`GetDiskFreeSpaceExW`, the one `unsafe` in
      `net`) is checked only by the CI at the end of the sprint.
- [x] **Daily keys**, with a test that an old key no longer opens anything
      (`core/src/keyring.rs`, `net/src/keys.rs`, route `/v6/key`). Proven on
      loopback and by a property test; the fixed v6 vectors still seal to an
      identity key, which is a format vector and not what a v6 receiver takes.
- [x] **Deposit and collect** (`relay/`), resumable both ways, with the
      deadline, the memory and disk rule and the limits per address and family.
      The relay's side is done (2026-12-16, `relay/tests/relay.rs`, loopback
      only): kept after the sync, resumed only from what it kept, collected
      while still being deposited, cancelled and confirmed only by signature,
      deleted at the deadline, refused when it does not fit, and the same
      after a restart. Sending through it is done too (`send::deposit`,
      `relay/tests/sending.rs`): the key is taken from the relay only signed
      by the destination and less than a week old, the deposit resumes from
      what the relay kept, and the person sees «Kept». Collecting is done
      (`relay/tests/collecting.rs`): a device given a relay publishes its key
      there, holds the waiting request open, takes each deposit through the
      same checks and reception as a local send, confirms it signed, and a
      deposit that failed waits a minute before it is tried again. The
      terminal tries direct first and the relay when the device does not
      answer (`--relay`, the destination by name or safety number), proven
      with real processes in `cli/tests/e2e.rs` and by hand with the
      `pombo-relay` binary on loopback (2026-12-16: 5 MB left at the relay
      while the receiver was off, identical on its return, the relay keeping
      only the «delivered» record). Two tests that failed now and then
      were a busy disk, not a race: under load one sync took 3.9 s, an offer
      makes several, and the tests used the real deadlines. They wait patiently
      now, a guard keeps it so, and an exchange waits 30 s for an answer, not 5
      (2026-12-22). The memory rule was dropped (owner, 2026-12-22), since «kept» may only be said of what is on disk. The limits per address and family are done
      (2026-12-22, `relay/tests/relay.rs`, loopback only).
- [x] **Who may use it:** the family's secret, the collector's proof, the
      relay's pinned key, and the sender moved inside the envelope. The
      collector's proof, the pinned key and the sealed sender are done; the
      family's secret follows (c), the admins' list of fingerprints with no
      names (owner, 2026-12-18).
- [x] **The link to the relay encrypted** before the relay leaves loopback
      (moved here on 2026-12-18 from an outside review: the roadmap promised
      TLS with a hybrid key exchange and this sprint had lost it). It hides
      the fingerprints, sizes and timing from the network and closes the
      five-minute replay. **Decided by the owner on 2026-12-18:** a
      certificate made by the relay itself and checked by the fingerprint each
      device already pins, with no domain nor certificate authority; hybrid
      post-quantum if rustls offers it. A test: a relay showing another key
      gets nothing. Done 2026-12-19 (`relay_link.rs`, `relay/src/tls.rs`;
      proven on loopback, on the Raspberry Pi).
- [x] **Where the relay runs, by default:** a computer at home (owner,
      2026-12-18). The setup screen (Family → Relay, 2026-12-22) also explains a rented server, for a
      home behind carrier-grade NAT or with a slow upload.
- [x] **Parts** for a file larger than the relay takes (2026-12-18, above).
- [x] **The file's root off the network and out of the metrics** (2026-12-18,
      from an outside review): the transfer is named by the offer's random
      session, and the metrics keep no file names.
- [x] **The app goes direct, then to the relay** (2026-12-22, on loopback, with
      the real app in `scripts/drive.py relay`): a member that is off shows as
      «Away»; with neither the device nor the relay in reach the card waits,
      retries after 1 s up to a minute and can be cancelled; between parts it says to
      keep the device on. On Android too (2026-12-22, `scripts/android-relay.sh`,
      Android 14 emulator, not yet a real device): the app joins, sends to a
      computer that is off and collects what was sent while it was closed.
      Since 2026-12-22 the app writes down what is on its way to a member
      (`net/src/outbox.rs`): closed and opened again, it withdraws a deposit
      cut halfway and sends again, and every two minutes asks the relay what
      became of what it keeps. A file another app shared can no longer be read
      after closing: its card fails and says so (Android 14 emulator,
      2026-12-22, `scripts/android-relay.sh`). The terminal keeps
      nothing.
- [x] **Setting a relay up:** done by the family's admin (Family → Relay,
      2026-12-22); between machines the same day: the relay on the
      Raspberry Pi, the devices on the laptop, 200 MiB kept in 16 s and
      collected in 11 s over the home network. Lending
      it to a family one knows is starting it with their code too, with a space
      of its own (`each_family_has_a_space_of_its_own`); an invitation read
      once moved to S8b (owner, 2026-12-22).
- [x] Builds for Linux amd64 and arm64 that run with nothing to install
      (2026-12-22, `scripts/relay-builds.sh`: one static file each; the ARM64
      one runs on the Raspberry Pi 5).

Checks that go with them: a TLA+ model of deposit, confirmation, cancellation
and deadline (done before the code: [Relay.tla](../tla/README.md), it holds and
fails when the relay answers before its sync); a Lean proof of the chunk and part arithmetic, with its
differential test (the resume arithmetic is done, 2026-12-16:
[Resume.lean](../../proofs/README.md); the parts' arithmetic is done,
2026-12-18: [Parts.lean](../../proofs/README.md)); a run that cuts the network and the power at each step (the
network is done, 2026-12-16: a proxy cuts the deposit at 21 points, 6 toward the relay and 15 back,
the file always arrives whole and no orphan is left; collecting is cut at 7
points and resumes within seconds, its pause growing from 1 s to a minute;
it found three faults,
now in [pitfalls](../pitfalls.md). The power is
done, 2026-12-22, `scripts/power-cut.sh`: the relay in a virtual machine
killed while files are being left; after four cuts all 18 files said to be
kept arrived byte for byte, and a relay changed to answer before its sync
lost one. A disk that lies about its own cache is not covered).

**It is done when** a file sent from a phone on mobile data reaches a computer
that was off, through the relay at home, byte for byte, and the relay's disk
shows nothing readable.

## S8.2: settings

Narrowed on 2026-12-18 after an outside review: what presumes several families
went to S8b, the app's lock to S10, and updates to S8.3 of their own.

- [x] **Family and Network** as two separate places. The person's name with
      the device beside it; the family is told when a name changes.
- [x] **Portuguese**, following the system's language, changeable. The guard
      that keeps the repository in English gets one narrow exception, the
      two translation catalogues (the app's, and the Android notices'), with a
      self-test that Portuguese anywhere else still fails. Rust speaks English
      and the screen translates; a test fails when a sentence in Rust has no
      translation. The terminal stays in English.
- [x] **Quick setup:** one summary screen, "use these" or "customise".
      Nothing sensitive is turned on there. The offer to set a PIN comes with
      the PIN (S10).
- [x] **Asking before receiving**, also from the family, and the **simple
      mode**: from devices chosen on the spot, turned on at the device only.
      Accessibility comes with it, not in S16: large text, contrast, every
      control reachable by keyboard and by the screen reader, checked by an
      automated audit of each screen (`App.audit` in `scripts/drive.py`: contrast
      in both themes, names, sizes, headings, nothing cut with text at 200% on
      a phone's width). Not covered: listening to it with a real screen reader,
      which is in the validation between machines.
- [x] **Mobile data:** asks from 100 MB, unless told not to.
- [x] **A folder per family**, the downloads folder by default; notices on by
      default; receiving with the app swiped away as an opt-in. Done, notices
      on the desktop included (2026-12-23). Choosing the folder in Android's own picker is
      proven by touches on the Android 14 emulator (`scripts/android-relay.sh`,
      2026-12-23), not yet on a phone. With one family there is one
      folder; one for each comes with several families (S8b).
- [x] **The space the app takes**, shown in the app, with a way to clear it.
- [x] **Blocking a device** by its key, and hiding from strangers on the
      network.

### Design

**The settings** live in one file beside the identity, read and written only
through `net/src/settings.rs`. A file that cannot be read is set aside and the
safe values return: ask before receiving, simple mode off.

**Asking before receiving** (`net/src/asks.rs`, 2026-12-23). Every file is
asked about, by whoever it is sent, except from the devices chosen for the
simple mode. The terminal, which runs with nobody watching, keeps receiving
from whom it accepted.

| Moment | The receiver sees | The sender sees |
|---|---|---|
| the offer arrives | a card with who, what and how big | "waiting for them to say yes" |
| yes, or yes for ten minutes | the file arrives | it goes on by itself |
| no | the card goes | "they did not want it", nothing was sent |
| the sender gives up or drops | the card goes within 45 s | cancelled |
| the receiver's app closes | asked again when the file comes back | it goes to the relay, or waits |

- On the local network the offer is refused with the code `asking`, before its
  nonce is spent. The sender then holds one connection open on that offer's
  session until there is an answer, and makes the same offer again. The answer
  itself is not signed: whoever forges a yes only gets the offer asked again,
  and whoever forges a no could already cut the connection.
- Through the relay the deposit stays sealed there until the answer. A no goes
  to the relay signed by the receiver over that offer's session; the relay
  deletes the bytes and tells the sender. No answer within 7 days is a file
  that was not collected, as today.
- A yes counts for that content from that device, for an hour after its last
  use, so a cut connection does not ask twice. What already began to arrive is
  not asked about again.
- "Yes for ten minutes" is there because files are sent one at a time: thirty
  photos would be thirty questions.

Pre-mortem: if the connection dies while the sender waits, it concludes the
device is out of reach and goes on as for any other; the receiver sees nobody
holding and takes the card down. If it dies between the yes and the file, the
yes still counts.

## S8.3: updates on every platform

S8.4 adds signed acts that older apps ignore, so every device must be able to
update first; Android's updates were in S12, after it (moved here on
2026-12-18 from an outside review).

- [ ] **Updates** on Windows, macOS and Linux: checks by itself, installs by
      itself only if asked, and only what carries our signature. The identity
      survives. Written and proven on Linux (2026-12-23), and the owner's key
      is in the app (2026-12-24); missing: one update on a real Windows and a
      real Mac.
- [ ] **Android:** through the store with the free Google account first, the
      verified one later (owner, 2026-12-14). The free one is the limited
      distribution account: the owner's personal account may hold it, no ID,
      up to 50 devices that say yes by a link or a QR code, and the APK is
      ours to hand out. Google asks for it in four countries now and
      everywhere in 2027.
- [x] **Two versions at once:** from the first real install, a device speaks
      its protocol and the one before it, and says plainly when the other
      side is older or newer. Until then a change of protocol means
      reinstalling every device once, as in S7d. Done (2026-12-23): each app
      says at `/versions`, a route that never changes, which versions it
      speaks, and the side that is behind is named. Nothing older than 7 was
      installed outside the tests, so there is no earlier one to speak yet:
      the build fails if a version 8 forgets 7.

### Design: updates and notices on the desktop (2026-12-23)

Both use the official Tauri plugins (`tauri-plugin-updater`,
`tauri-plugin-notification`). The signing key of the updates is the owner's to
create and keep.

**Updates.** The app reads one small file, `latest.json`, from the releases of
this repository, at most once a day and never on mobile data. A newer version
shows as a card on every tab: what it is, "Install" and "Later". Installing
without asking is a setting, off by default, and waits until no file is moving.

| Moment | The person sees |
|---|---|
| there is a newer version | the card, with the version and what changed |
| it says yes | the download, then the app opens again with the same identity |
| the signature does not match | "this update is not ours: nothing was installed", and the old app goes on |
| no internet | nothing; it looks again within the hour |
| installed by the system's package, not the AppImage (Linux) | the card says to update it the way it was installed |

- The private key never enters the repository nor the CI's logs. Without it
  nobody with an app installed can be updated again: it is kept as the paper
  root is, in two places.
- `latest.json` itself is not signed; the file it points to is. Whoever took
  over the releases could offer an old signed version under a new number. So
  the app installs only what says, inside what is signed, the version that was
  announced (the plugin's `requireSignedVersion`), and only above its own.
- The CI builds the installers and signs nothing; `scripts/release.py` signs
  them on the owner's machine and writes the list. The key never goes to
  GitHub, not even as a secret.
- Looking for updates tells GitHub this computer's address. A setting turns it
  off, and the quick setup says it.
- `pombo` and `pombo-relay` do not update themselves: `/versions` already says
  which side is behind.

Pre-mortem: the update breaks starting: the app that was replaced is kept
beside until the new one has started once (`.previous`, on Linux; on Windows
and macOS the installer of the version before is on the releases page). It is installed while a file
arrives: it waits for the transfers. The key is lost: everybody installs by
hand once, with the identity kept. The new version speaks protocol 8 and the
others still 7: "Two versions at once" above.

Done on 2026-12-23, and `plugins.updater.pubkey` holds the owner's key since
2026-12-24: without one the app does not look, and shows no setting about it. Proven on
Linux with the real app, two versions and a key thrown away
(`scripts/updates.py`): the card, "Later", the once a day, an update signed by
somebody else, an old one under a new number, one that does not say its
version, ours with the identity kept, and installing without asking. A computer
does not know it is on mobile data, so there only the setting stops it. An
update waits for the files that are moving, not for the ones waiting for
somebody away. No internet is not a look: it tries again within the hour.

**Notices on the desktop.** The same three as on Android (somebody wants to
send, a file arrived, somebody may come to lead the family), from the same
`Notice` in `ui/src-tauri/src/notices.rs`, shown only while the window is not in
front. The plugin has no buttons on the desktop, so a notice only brings the
app to mind; the answer is given in the window. Its text is the one the window
uses, in the language chosen there.

Done on 2026-12-23. Rust says that there is something to tell and the window
writes the sentence (`ui/src/lib/notice.ts`), the same as on Android: a test
compares both. On Linux the text of a notice may carry markup, and the name of
the file is the sender's to choose, so it is shown as plain text. Proven on
Linux with the real app; on Windows and macOS only that it builds.

## S8.4: the family without its admin

| Who | May |
|---|---|
| a device in the family for less than 48 h | send, receive, be helped |
| a member for 48 h or more | also suspend any device and let a newcomer in from the local network |
| an admin | also remove, promote, name a substitute, set the rules and the relay |
| the substitute | becomes an admin after the time the admin chose |
| the paper root | everything |

- [x] **Suspending**, with no deadline. Lifted by whoever suspended it, by an
      admin or by the root. The admin may turn suspending off. Suspensions do
      not fill the list's 3000 acts. The device's own PIN or biometrics lift
      it too once the PIN exists (S10); the rule already accepts it.
- [x] **Entering with no admin near:** a member compares the number on both
      screens and says yes. An admin's approval lifts the 48 h limits.
- [x] **Promoting an admin:** takes 48 h, with a notice to all.
- [x] **The substitute:** at once when the admin declares themselves lost, with
      another admin device or the root; otherwise 48 h to 30 days, 7 by
      default. Everyone is told, the admin stops it by showing up, and a
      suspended device cannot.
- [x] **A warning before the family expires** for going 90 days without an
      admin.
- [ ] **A loss drill with people who are not technical**, from beginning to
      end: a phone replaced, an admin with the root but no device, another
      admin present, and the admin gone with the paper. Each case says which
      path recovers it, and the substitute is kept only for what the paper
      does not cover (the admin gone with it). The script is written
      ([loss-drill.md](../loss-drill.md)); the people are missing.

### Design: suspending (2026-12-23)

Until now only admins and the root signed acts. A member signs with its own
device key, and the act carries the encryption key too, so that anyone can work
out the fingerprint that was enrolled and see it is the same device.

- **One act per device**, `Standing`, with everything it says now: whom it
  suspends and which suspensions it lifts. A newer one replaces the older, like
  a presence, so no member can fill the list. At most 64 of each.
- **Its order is its own**, never the family's: otherwise a member could sign
  the highest number and freeze the order of what admins sign.
- **It counts** while its author is a member: at once if an admin enrolled it,
  because that is an admin's approval (Q9), and 48 h later if a member let it
  in.
- **Each suspension has a random number**, and lifting names that number. A
  lift that arrives before the suspension still works, and never lifts a later
  one.
- **Who lifts:** whoever suspended (by no longer saying it), an admin's device,
  the root, or the device itself. The app offers the last only with the PIN
  (S10); until then it says who can help. A modified app could skip the PIN:
  known limit, accepted by the owner (Q11).
- **What it does:** nobody sends to it, receives from it or exchanges the list
  with it, and the relay refuses it. Its later acts therefore do not spread
  from it. It stays a member: lifting restores everything.
- **An admin may turn it off** for members; admins' devices always may.

Pre-mortem: two devices suspend each other: both stay suspended until an admin
or the root decides, which is the safe side when one of them was stolen. A
thief with an unlocked member device suspends everyone: an admin revokes it,
and what a revoked device says no longer counts. If the only admin's device was
suspended too, the paper root lifts it. A device cut off from the others does
not learn of the suspension until it meets one that knows, as with revoking.

These are new signed acts and older apps ignore them, so every device is
updated first. Checks: the family's TLA+ model and Lean proof extended to them.

### Design: entering, promoting and the substitute (2026-12-23)

**Entering with no admin near.** The member says so in its own act
(`Standing`), with the newcomer's fingerprint and name, at most 8 not yet
approved.
- It counts while whoever let it in is a member: revoking a stolen phone takes
  out everything that phone let in. An admin's enrolment makes it permanent.
- The 48 h count on each device from when it first saw the newcomer, not from
  a date a member signed, which could be a lie. The newcomer itself takes the
  dates of the list it was given, which it accepted by comparing the numbers.
- A newcomer already 48 h old may let others in, so who is a member is worked
  out step by step from the admins' enrolments.
- A dishonest member that stops saying it let somebody in leaves that one's
  act without a base: every device drops it when compacting, or the list would
  look damaged when opened again.

**Asking to be an admin.** The admin key is born on the device that will use
it and never travels. So the device asks, in its own act, with the public key;
an admin then makes it an admin or names it the substitute.

**Promoting** is an act with that key. It takes 48 h from when each device saw
it, as removing does; any admin or the root cancels it.

**The substitute.** An admin names one, with the days to wait (2 to 30, 7 by
default). A later naming replaces it. The naming itself takes 48 h to count
and can be cancelled: otherwise a thief with an admin's phone would name his
own device and hand over at once, going round the 48 h of promoting.
- *With no admin:* the substitute asks to take over. It counts the chosen days
  after each device saw it, and any admin cancels it by saying they are here.
  The weekly presence does not count as being here: a lost phone still signs
  it by itself.
- *With another admin's device, or the root:* that one hands over, at once.
- *A suspended device cannot stop it* because the others take nothing from it,
  and its own app refuses to sign.

Pre-mortem: the substitute asks while the admin is on holiday with the phone
off: 7 days by default, and the admin chooses up to 30. The substitute is the
thief: it was named by an admin, waits the days and everyone sees the notice.
An admin cancels a promotion long after it took effect: the promoted one stops
being an admin; the root settles it. Two devices see a request on different
days: for a while one of them already accepts the new admin and the other does
not, as with removing.

**Known limits:** the others trust the suspended app to have asked for its PIN;
and somebody can still be talked into saying yes. A stolen admin device can
stop the substitute through a device that has not yet heard of its suspension:
the substitute asks again once the suspension got around, and then nothing
stops it ([TakeOver.tla](../tla/README.md)).

## Closing

- Done on 2026-12-23, final code: the relay on the Raspberry Pi (ARM64, home
  Wi-Fi, 200 MiB kept in 29 s and collected in 9 s, found again by the public
  list after it moved), the whole Android run on the Android 14 emulator, every
  run of `scripts/drive.py` and `scripts/test.sh` on Linux.
- The mutants of everything S8 changed in `core` (607, 2026-12-23): 65 escaped
  the first run, most of them rules of S8.4 that only the network tests
  watched. Each has a test in `core` now, except one that no test can tell
  apart (`.cargo/mutants.toml`); run again, none escapes.
- The mutants of `net` and `relay` (1260, 2026-12-23): 163 escaped, and each has
  a test now, except the few no test on one machine can tell apart
  (`.cargo/mutants.toml`). Run again, six were left; five got a test or a
  stronger one, each seen to fail with the rule broken by hand. They uncovered
  one bug: a receiver that was stopped went on collecting from the relay until
  its last offer expired. It stops with the receiver now.
- The Windows CI found a real bug (2026-12-23): a file the receiver already had
  was confirmed while it was still being left at the relay, the relay refused
  the rest, and the sender read that as a failure. It is kept now
  (`a_file_confirmed_before_it_was_whole_at_the_relay_is_not_a_failure`).
- The CI builds the installers (run 51463451603, 2026-12-24): both AppImages
  and the Windows setup. The x64 AppImage was opened on a real Linux: it shows
  its number, listens, and says nothing about updates while there is no key.
  The Windows setup and the arm64 AppImage were built, not opened.
- With that fix, on `71b40d2` (Linux, 2026-12-24): `scripts/test.sh`, with every
  run of `scripts/drive.py`, every Lean proof and TLA+ model, and 30 s of
  fuzzing on each of the six targets, all clean. Mutation of the fix: two
  mutants, one that does not compile and one that hangs the tests until their
  time limit.
- The CI on `71b40d2` is green on every system: Linux (x64 and arm64), Windows,
  macOS and Android, and builds every installer.
- [ ] Validated between real machines on Android, Windows, macOS and Linux, one
      line each (rules 10 and 11). The iPhone comes in S9.
      - Windows 11 and Linux over the home Wi-Fi, in the terminal (2026-12-23,
        `scripts/windows.sh`, the CI's `pombo.exe` of `dbb243a`): 200 MiB each
        way at 28 and 31 MB/s, awkward names, a receiver and a sender killed
        halfway and resumed, a corrupted partial, discovery both ways.
      - Android 17 on the tablet and Linux, over the home Wi-Fi (2026-12-23,
        `scripts/android-relay.sh` from an emptied app: the relay both ways,
        the notices, swiped away, the shared file; `scripts/android-send.sh`:
        a photo and a video with their location, picked and shared, byte for
        byte).
- [ ] The validation debts, carried until paid (rule 11):

| Platform | Debt | Paid by |
|---|---|---|
| macOS | S7 never validated between machines | the end of S8 |
| Windows | the notices and one update never seen there (the window opens: the owner, 2026-12-24) | the end of S8 |
| Android | the battery night with a relay (without one: 2026-12-23) | the end of S8 |
- [x] The whole mutation run S7 still owed: every one of the 3,428 mutants of
      `core`, `net` and `relay` on `0b82745` (2026-12-24, in 16 parts on two
      machines): 2,514 caught, 593 that do not compile, 315 stopped at the
      time limit and 6 missed. Each of the 315 had a test that failed or a
      named one left waiting. No missed one was a bug: four rules got the
      test they lacked (a substitute's wait at the relay, the time to wait for
      a person's answer, an unreadable identity, a refused save) and two
      checks the next call repeats were removed.
- [ ] What S7 still owes: real Windows and macOS.
- [ ] Every proof and model passes, then the CI and the tag.
- [x] `scripts/clean.sh`: old builds and test leftovers deleted (2026-12-23, 24 GB).

## The redesign (owner, 2026-12-24)

Brought forward from S16, which keeps only the finishing touches. It comes
before the validation, so that people try the app as it will look. Chosen from
three mock-ups by the owner and three other people: **the dovecote**. Each
device is a nest, and a pigeon carries the letter; the settings and the family
stay a plain, quiet list.

- **Three tabs, not four:** Send (the family's devices first, then strangers
  on this network), Files (what is asked, on its way and done) and Settings,
  where the family is managed. A computer shows them at the side.
- **One main button per screen**, large and in the one warm colour. Every
  icon has its name beside it, and every target is at least 44 px.
- **An empty screen teaches the next step**, instead of saying there is
  nothing.
- **Light and dark** are the same scene by day and by night. Text keeps a
  contrast of 4.5:1 in both, large text still works, and with «reduce motion»
  the pigeon does not move.
- **Our own icon:** the one in use is still the logo Tauri ships with.
- A picture is not shown before it is accepted: the app does not send a
  preview, and the card must not suggest one.
- What has to keep working: every feature of [features.md](../features.md)
  reachable, `scripts/drive.py`, the state charts, the keyboard and the
  screen reader.

- [x] The three tabs and the new look, in both themes and both languages. The
  letters are Fredoka and Nunito, shipped with the app and their licences; the
  theme is chosen in Settings and is now remembered.
- [ ] The icon on every system: drawn for all by `scripts/icons.sh`, with a
  simpler one up to 32 px, and seen on the tablet. Windows and macOS are looked
  at in the validation. The CI passed on every system with it (2026-12-24),
  and its installer went over the earlier app on the owner's Windows.
- [x] The accessibility audit passes on every screen: 22 of them, among them
  the family's steps, each question, a file on its way and an unreadable
  identity (`scripts/drive.py` and `scripts/updates.py`).
- [x] Seen on the tablet (`scripts/android-relay.sh` all good there), on the
  computer, and in a phone-sized page with made-up devices, not on a real
  phone: the A10 is away.

## The outside review of S7 (2026-12-24)

Its tests were run against today's code. S7e-05 (file names in the metrics)
and S7e-06 (a session of another offer) were already fixed; S7e-02, 03, 04 and
07 are fixed now, each in [pitfalls.md](../pitfalls.md) with its test. A device
whose family list cannot be read now sends and receives nothing until it is
repaired or leaves the family: it cannot know who was revoked. A list of which
only some acts are bad is still followed, as S7 decided.

Two changed the family's rules; the owner approved both proposals on
2026-12-24.

### Design: the root always gets its way (S7e-01)

A dishonest admin A signs a request to remove B with an old order; after its
48 hours only A is left, and «the last admin is never removed» then ignores
the root's removal. B can undo it by cancelling (tried), if B is still there.
A list A filled to 3000 acts also refuses the root's removal (tried).

- When the root removes A and nobody else would be left, the admins removed
  **by a request A made**, or made by anybody the root already removed, come
  back, and A goes. Only then: with somebody else
  left, an exit agreed long ago stays an exit. If A asked for nobody's exit,
  A is truly the last admin and stays, as before.
- Whoever the root itself removed never comes back this way.
- 100 of the 3000 acts are kept for the root: everybody else together has
  2900. An act that takes an older one's place fits in a full list.
- Two lists that do not fit together still pass on **the root's acts**; the
  rest is refused and the list stays as it was.

| What could go wrong | What happens |
|---|---|
| A signs the old request after being removed | it matures 48 h later and changes nothing: B comes back in the same reading |
| A has a second key C appointed, and either of them asks for B's exit | the root removes A, then C; B comes back when C goes |
| A splits a full list in two halves over two devices | neither merges, but the root's removal reaches both |
| Two devices read the same acts in another order | the reading depends only on the acts and on what matured, as before |
| A device of before this change reads the same list | it still keeps A: every device of the family has to update |

### Design: a changed key replaces the old one (S7e-08)

When a device with a known name shows another key, the card for sending and
the one for receiving ask, after comparing the number:

- **the same device, reinstalled:** the old key leaves `destinations.json` and
  `trusted.json` together with the new one entering; from then on the old key
  is a stranger;
- **another device with the same name:** both count, as today.

With several devices of that name, each old one is a choice, shown by its
number. The terminal does it with `--replaces "number"`.

| What could go wrong | What happens |
|---|---|
| The other program (app or terminal) has the old key in memory | it reads the file again at every check, and the file wins |
| The file cannot be read at that moment | what is in memory stays |
| «The same» was answered by mistake | the old device asks again, like a new one |
| Power fails between the two files | the old key goes first from both, then the new one enters: at worst the person is asked again |
| An impostor uses the name | nothing changes without a yes, and the card shows the number to compare first |

- [x] S7e-01, with the audit's test and one for each row above.
- [x] S7e-08, with the audit's test, the app and the terminal.

## The review of S8 (2026-12-24)

Made on `bbb2060` by another agent, with tests that show each finding; read
again in the code and all confirmed. F1 and F7 are S7e-01 and S7e-08 above.

### Design of the fixes

- **F2, the relay's roster depends on who hands it first, and one member can
  freeze it.** One number for the whole family cannot tell "knows more" from
  "knows something else". The roster now says, author by author, the latest
  act it knows (`said`): the root, each admin, each member's device, and which
  requests are in force. A huge order counts only against its own author. Of
  two rosters:
  - one that knows everything the other knows takes its place;
  - if each knows something the other does not, the relay serves the members
    of both and shuts out the suspended of both, until an admin who has seen
    both hands a roster that covers them;
  - a revocation always adds up, as before.

  An author who no longer counts in the newer list does not hold it back.
- **F3, writing to a deposit with only its id.** Each upload shows the token
  whose hash the deposit carries, the same that withdraws it. A deposit counts
  as the same one only if its whole offer is the same.
- **F5, a chosen folder that fails sends the file to Downloads.** With a folder
  chosen, a failure is a failure: the file stays in the app, which says so and
  tries again when it opens.
- **F6, a failed send forgets the token that withdraws its deposit.** It is
  kept, and the withdrawal is tried until it works or the deadline passes.
- **F8, no way to cancel what is kept at the relay.** Files shows Cancel there
  too; it withdraws the deposit, now or as soon as the relay answers.

| What could go wrong | What happens |
|---|---|
| Two admins hand different lists at the same moment | both sets are served, in either order of arrival |
| An admin behind the times hands a roster after the newest | it adds nothing the newest does not know, so it is ignored |
| A member signs the highest order there is | only its own entry grows; new members still enter |
| A relay of before this change, or an app | relay and apps are updated together, before the first release |
| Cancel is pressed while the other device is collecting | the relay stops serving it; what arrived whole stays there |
| The folder's permission was taken away | the card says the file is in the app; choosing a folder or Downloads again and opening the app delivers it |

- [x] F2 (2026-12-24, tests)
- [x] F3, the writing and the sameness (2026-12-24, tests)
- [x] F5 (2026-12-24, on the tablet: `scripts/android-relay.sh`, with the app open and swiped away)
- [x] F6 (2026-12-24, tests)
- [x] F8 (2026-12-24, tests and the real app, run `relay`)
- [x] F3, only members deposit, and what a stranger can put in memory (2026-12-24,
      tests, the real app and the tablet)
- [x] F4: with F3 done a stranger reserves nothing, so the share per address
      only divides the space between members; the threat model says so

### Only members deposit (F3, owner, 2026-12-24)

The owner: a stranger must not reserve space at all. Reading the code again
showed worse than the review: the relay read up to 64 MiB of each deposit
before checking anything and kept that description in memory, while the space
counted only the size declared. A stranger who knew one fingerprint could
exhaust the relay's memory.

- **A pass.** Before leaving a file, a device asks the relay for its family's
  pass, proving who it is with its key; the relay gives it only to a device
  the roster serves. The pass is random, the same for the whole family, kept
  in memory only, and changes whenever the roster changes and at each sweep.
- **The deposit shows the pass, not who leaves it.** What the relay keeps
  still does not name the sender. A relay changed to spy could match the
  moment and the address of the two requests, as it already could by address.
- **The pass is checked before a byte of the body is read**, and it has to be
  of the family of the device the file is for.
- **What a family keeps in memory has a limit** (128 MiB of descriptions), and
  a deposit that ended drops its description.
- **What anyone may ask** has small bodies (64 KiB), at most 128 requests at
  once from one address, and eight family lists at once from each.

| What could go wrong | What happens |
|---|---|
| The pass changes between asking and depositing | refused; the sender asks for the new one and goes on |
| The relay restarts | it makes a new pass; the same |
| A device revoked with a pass in its hands | the roster that revokes it changes the pass |
| A device just enrolled, the relay without the new roster | refused as not of the family, until an admin's device hands it |
| A member of another family on the same relay | its pass opens only its own family's deposits |
| Someone not of the family sends with `--relay` | refused: they send when both are on, directly |
| Many devices behind one address | 128 requests at once is far above a home |

**The A10, at home** (2026-12-24, x86-64, over the Wi-Fi, two devices on the
laptop): with the pass, 200 MiB kept in 11 s with the other device off,
collected in 7 s, deleted after; moved to another port, both devices found it
by the public list in 1 s (`scripts/relay-remote.sh`).

**From another house** (2026-12-24, the relay on the Raspberry Pi at home
behind the router's forwarded port, two devices on a laptop on another home's
internet): 30 MB kept in 5 to 6 s with the other device off, and collected in
4 s, byte for byte. A device that only knew the address at home found the
other by the public list in 3 to 4 s, five times in five. A phone's app from
outside is still to do with this version.

**Mutation on the review's changes** (2026-12-24): 277 mutants, 213 caught at
first, 4 missed, 60 that do not compile, none out of time. The four have a
test now and were tried again by hand, each caught.

**Updating a relay** (2026-12-24): the review changed what `families.json`
holds, and the new relay refused the file of the old one. No relay was
published with the old form, so it is not read; the form is now held by a test
in `net/src/relayed.rs` and one in `relay/src/lib.rs`.

## Left out

Several families on a device, with the settings general and per family and
the admin's rules (S8b), public relays (S8c, later), the browser and iPhone
(S9), the app's lock (S10), the console and support (S13), direct connections
between homes (S14, later).
