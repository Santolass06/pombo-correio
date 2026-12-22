# Grill session: S8, the relay

Date: 2026-12-13, in progress
Participants: the owner, Claude

The plan written from it is [s08-relay.md](sprints/s08-relay.md), approved
on 2026-12-14.

## Settled

- **Order:** S8 is a relay that serves several families, each with its own
  space; S8b puts one device in several families, and families inside
  families (a company and its departments); S8c lends a relay to the public.
  Owner.
- **Each family configures its own relay.** The app ships with no address.
  Why: no central server. Owner.
- **The first relay runs at the owner's home.** Measured on 2026-12-13: a
  public IPv4 without CGNAT and about 10 MB/s up.
- **Finding the relay when its address changes (Q1):** by default, a record
  encrypted for the family on BitTorrent's public DHT
  ([BEP 44](https://www.bittorrent.org/beps/bep_0044.html): 1000 bytes,
  renewed each hour); optionally a domain of one's own, for a company or an
  association. The last address that worked is tried first. Owner.
  **Not proven:** it must work from the home and from a mobile network.
- **The relay is chosen by the app, not by the person:** the family's first,
  then at random among the ones that answer well. The criteria are public, so
  chance, not secrecy, is what stops someone steering the sends. Owner.
- **A file waits 7 days at the relay,** then it is deleted and the sender is
  told. Owner.
- **Everything is opt-in, per device.** An admin can only restrict, never
  turn something on from a distance. Helping others does not mean accepting
  help. Owner.
- **The app lock** (PIN, fingerprint or face) is opt-in. Owner.
- **Leaving a family** takes away that family and those inside it, not the
  others. Owner.
- **Under attack:** limits per address before anyone proves who they are, per
  family after that, and a proof of work for the public only. Owner.
- **Public relays (S8c):** using them and lending are both opt-in, and using
  requires lending. What one may use is what one lends times the reliability
  each partner measured for itself (answers, surprise proofs), with a minimum
  for weak connections. On a metered connection a relay serves only its
  family, unless its owner sets a monthly limit. Statistics have no collector:
  each family's relay counts the ones that answer. Owner.
- **Remote console (S13):** off, or for chosen devices only, never the whole
  family; whoever helps can neither see nor change the permissions of the
  device helped. Owner.

- **What the family's relay knows (Q2):** which device collects, proven by its
  identity; of whoever deposits, only that it belongs to the family, proven by
  a secret the family shares. The secret changes by itself at each revocation,
  with nothing to configure. A device that was off meanwhile is refused with
  the old secret, proves its identity as a collector does, and gets the new
  list and secret; a revoked one gets neither. The offer's sender, today in
  the clear (`from` in `net/src/protocol.rs`), goes inside the envelope.
  Owner.

- **Who may suspend (Q3):** a device that has been in the family for at least
  48 h, so someone who gets in without permission cannot start by blocking the
  others. Only an admin revokes, as today (`may` in `core/src/family.rs`).
  Owner.

- **Receiving from the family (Q4):** the app asks, except in the simple mode,
  which only relaxes receiving files, and only from devices chosen on the
  spot. It is turned on at the device itself, never from a distance. The name
  is "simple mode", not accessibility: making the app accessible never lowers
  security. Owner.
- **Sensitive settings:** if the app has a PIN, it is asked for. A second
  family device beside it is an extra, opt-in. Social engineering is met with
  a clear warning on the screen, not with more locks. Owner.
- **Setup (Q5):** a quick one, with the recommended settings or the family's
  rules, and a detailed one. Owner.
- **Turning on what is very sensitive (Q6, Q7)** (console, support): with
  another device of the family on the same local network, no code is asked.
  With none, the device shows a code under a large red warning and the admin
  types it in their panel. No waiting period and no QR witness: the owner
  judged them too complicated. Known limit: a scammer who is the admin can
  still talk someone into reading the code aloud. A VPN does not count as the
  same network. Owner. The console and support themselves stay in S13.
- **Entering from the local network (Q9):** an admin's approval is no longer
  needed; every device that enters has limited permissions for its first 48 h,
  even with a relative beside it.
  It changes today's rule, where only an admin enrolls (`may` in
  `core/src/family.rs`), so it needs a new signed act and everyone updated.
  In those 48 h it can send, receive and be helped, but not suspend, bring
  others in, count as presence or reach another device's console. An admin's
  approval lifts the limits at once. The case behind it: a phone breaks on
  holiday, the admin computer is at home, and a relative's phone lets the new
  one in. Being an admin does not come back by itself: the root appoints.
  Owner.
- **Mobile data (Q8):** an opt-in setting, "use mobile data without asking",
  for sending and receiving. While it is off, the app asks
  from 100 MB up. Owner.
- **Suspending, in full (Q10):** members suspend, an admin's device included;
  only admins revoke. The suspended device lifts it by authenticating with its
  PIN or biometrics. The admins are told who suspended whom and decide: remove
  the device, leave it, or restrict it. Members being able to suspend is on by
  default and an admin can turn it off, for a company or against accidents.
  Owner.
- **A suspension has no deadline (Q11):** with one, a thief would only have to
  wait. It ends when the owner authenticates, when whoever made it undoes it,
  or by an admin or the root. The PIN is the app's own, not the phone's, with
  few attempts; without one, the owner cannot lift it alone. Known limit: the
  other devices trust the suspended app to have asked for the PIN. Owner.
- **The quick setup's screen (Q12):** one summary of what will be on, an offer
  to set a PIN, and two buttons, "use these" and "customise". Support, the
  console, public relays and the simple mode are never turned on there, even
  if the family's rules have them. Owner.
- **When an admin changes the family's rules later (Q12):** a stricter rule
  applies by itself. A looser one asks on each device, except in the simple
  mode and in a company, where it applies by itself too. Owner. The line from
  the quick setup holds everywhere: rules never turn on the console, support,
  public relays or the simple mode, and in the simple mode files still come
  without asking only from the devices chosen on the spot.
- **Settings belong to a family on a device (Q13):** one device may have
  different settings in each of its families. A family is created as "family"
  or as "company or association"; in the second the admin controls the
  settings inside that family, in the first each person does, except in the
  simple mode. Nothing is detected. Owner. Read as: the type belongs to the
  family and not to the relay, which may serve both kinds; it changes later
  only with the root; the app's PIN, mobile data and lending a relay belong to
  the device, so no family controls them.
- **Where received files are kept** is chosen on the device, per family.
  By default, the system's downloads folder. Owner.
- **General settings and settings per family (Q14):** changing the general
  ones changes the families, never a company or association; changing a
  family's is isolated, it touches neither the others nor the general ones.
  Owner.
- **The relay's settings** are changed only by the family's admin. Each family
  gets 20 GB by default, configurable. Owner.

- **A file larger than the space at the relay (Q15)** passes in parts. The relay deletes each part once the receiver confirms it, and the
  sender deposits the next; one file takes at most half of the family's space,
  so the others still pass. The sender has to stay on until the last part is
  deposited. If the receiver itself lacks the space, the send is refused
  before it starts. Owner.
- **Changing a general setting (Q16)** asks where to apply it: every family,
  the ones chosen, or only the families to come; and it can always be undone.
  A company or association is never in that list. Owner.
- **Keys:** each device rotates its encryption key every day and deletes the
  old one 8 days after publishing the next. Owner.
- **The relay's disk:** what passes while the receiver is collecting stays in
  memory, and only goes to disk when the receiver is not there or the network
  fails; new files are refused below 20 GB free. The sender is told it may
  switch off only once the bytes are on disk or delivered, since a power cut
  empties the memory. Owner; the last sentence is proposed.
- **Notices** (a device entered, and the rest) are on by default and can be
  turned off. Owner.

- **After the owner read all 72 stories (2026-12-14):** agreed and placed.
  First piece of S8: received files reach the downloads folder on Android,
  with a button to open them. S8.1: space at the receiver checked before
  starting; 256 KiB, 1 MiB and 4 MiB chunks measured before the relay depends
  on the size; a family without a relay is the starting point, and a relay may
  serve a family its owner knows, with nothing asked in return. S8.2:
  Portuguese, following the system; checking for updates, installing them by
  itself only if asked; blocking a device by its key; hiding from strangers on
  the network; "trust this device"; receiving with the app swiped away as an
  opt-in; a limit on PIN attempts. S8.3: an admin may promote another, and
  names a substitute in advance.
- **Memory at the relay:** while the whole machine uses less than 80% of its
  memory, what arrives stays there; above it, what arrives next goes to disk,
  so a machine with little memory uses the disk from the start.
  This also settles the slow receiver. Owner; nothing is moved back and forth.
  **Dropped by the owner on 2026-12-22:** everything goes to disk, since only
  what is on disk survives a power cut.

- **Family and Network are two separate places in the app,** and what may be
  removed from a photo is any metadata, location being one of the choices
  (S10). Owner.
- **A company is a family and its departments are families inside it.** Owner.
  Sending to someone in another department goes through the family that holds
  both, and asks like any other send.
- **Chunk size, measured on 2026-12-14** (this laptop, release builds of
  `8c64de2` that differ only in the size, a network simulated with `tc`, not
  between machines): 256 KiB, 1 MiB and 4 MiB hash, seal and open at the same
  speed, and a 100 MB send over 40 Mbit/s with 1% loss takes 22 s in all
  three. Peak memory, sender and receiver: 10 and 11, 14 and 17, 30 and 31 to
  42 MB. Cut every 4 s at 5 Mbit/s, a 6 MB file arrives in 14 s with 6.3 MB
  sent, in 20 s with 8.4 MB, and **never** with 4 MiB. With 256 KiB
  the largest offer no longer fits its limit (87 MB against 67): each chunk
  costs 167 bytes in the offer, which every resume sends again. The
  owner wants the size to follow the size of the send, each within its best
  range. Bytes sent in excess per cut, over five or six cuts every 3 s,
  refused retries included:

  | File, link | 64 KiB | 256 KiB | 1 MiB | 4 MiB |
  |---|---|---|---|---|
  | 5 MB, 5 Mbit/s (once) | 0.2 MB | 0.3 MB | 0.4 MB | never arrived |
  | 40 MB, 20 Mbit/s (once) | 0.8 MB | 0.6 MB | 0.9 MB | not arrived in 6 cuts |
  | 400 MB, 200 Mbit/s (twice) | 3.4 MB | 1.4 MB | 1.1 MB | 1.5 to 2.3 MB |
  | 2 GB, 1 Gbit/s (twice) | 8.8 MB | 2.8 to 3.4 MB | 0.9 to 1.3 MB | 2.1 to 3.7 MB |

  Proposed: 256 KiB up to 256 MiB, 1 MiB up to 16 GiB, 4 MiB above. The last
  range is only calculated (half a chunk plus the list again) and has to be
  measured. 64 KiB wins too little to deserve a range. It changes the
  protocol, so it goes in before anyone uses the app. Not sending the whole
  list again on a resume would cut most of this cost; to weigh in the design.
- **Any file arrives as it was, its attributes do not:** a 60-byte source file
  with Windows line endings and accents, an empty file, a 1-byte file and a
  script arrive identical (2026-12-14, loopback), but the modification date
  becomes the day it arrived and a script loses its permission to run.
  Proposed: keep the date, and never carry the permission to run.

- **Who sees whom in a company (S8b):** one's own department, plus whoever each
  department's admin shows. Somebody who expects
  a file opens a window: for how long, and from which departments (one, some
  or all). Whoever sends picks the family and sees only the departments and the
  people open to them. Owner. Proposed: it closes by itself, what was sent
  while it was open still arrives, and the department's admin may forbid it. Today the
  whole list goes to everyone, so this needs its own design.
- **The person's name, not the model's:** each family may have its own, with a
  general one by default. Owner. Proposed: the device beside it ("phone",
  "laptop"); the family is told of a change; the keys still decide who is who;
  on the local network only the general name is announced.
- **Ranges of chunk size, not a size computed for each file:** three cases can
  be tested one by one, and by calculation they cost at most 1 MB more per cut
  than the best possible size. The receiver works the size out from the file's
  and refuses any other. Proposed.

- **No election (Q17):** the admin names a substitute in advance, who takes
  over after the time the admin chose, counted from being declared lost. At
  once when the admin declares it, from another admin device of theirs or with
  the root; when somebody else does, from 48 h to 30 days, 7 days by default. With
  no substitute, the paper root. Owner. Everyone is told, the admin stops it
  by showing up, and a suspended device cannot stop it.

- **A family with no relay (Q18)** is the starting point. Outside the home, a
  family its members know lends it one by invitation, with nothing asked in
  return. Owner.
- **iPhone:** the web app first, a native app later
  ([Sprint A](sprints/sa-iphone-app.md), whenever it can be done). Owner.

- **Credit on the public network (Q19, S8c):** two relays are picked at random
  and the less busy of them is used. What one earns by helping is spent with
  anyone. Owner. Proposed way to do it with no central ledger: whoever was
  helped vouches with the credit they hold themselves, so vouching for a lie
  costs the one who lies. Where no chain of partners exists, the guaranteed
  minimum. It needs a simulation and a proof that nobody spends more than was
  earned before any of it is built.

- **Updates on Android (Q20):** Google's free limited account first (20
  devices); the verified one when somebody the owner does not know wants the
  app. Owner. To confirm before the first install: that moving from one to the
  other keeps the same app and signing key, or everyone would have to
  reinstall and lose their identity.
- **Credit is a debt between relays, not money:** proposed that it expires,
  cannot be sold or handed over, and only serves to keep files.

- **The legal side of public relays (Q21):** terms of use and a privacy
  policy, with no closed trial and no legal opinion first. Owner. Claude
  disagreed that this exempts anyone; what the law asks besides is in
  [S8c](sprints/s08c-lent-relays.md).

- **Approved with the plan:** each part sealed to the receiver's newest key,
  the date kept and the permission to run not, promoting an admin in 48 h with
  a notice, no button to report a deposit, and the space the app takes shown
  with a way to clear it. Owner.

## Open



- Found while going over the whole app, not only S8: on Android received
  files stay in the app's private folder and nothing opens or exports them
  (read in the code, not seen on a device yet), proposed as the first thing to
  fix; swiping the app away stops reception (`stopWithTask`); the family
  expires after 90 days without an admin and nobody is warned; the app is in
  English only until S16 while the simple mode is for people who may not read
  it; suspensions need everyone updated while updating is S12; cancelling what
  already waits at the relay; a waiting send retries by itself, planned for
  S12 and needed here.
- [ideas.md](ideas.md) says the family is never asked before receiving, and
  S13 says never a free console: both contradict what was decided here and
  change with the plan.

- How a device learns that something waits: proposed as one idle connection to
  the relay, held by Android's existing service. **Its battery cost is not
  measured.**
- Found while writing one story per decision: the key of a transfer in parts
  has to outlive the daily rotation; our 3373-byte signature does not fit a
  DHT record, so the record is only a hint and the relay proves its identity
  on connecting; the relay gets fingerprints, not the family list, which
  carries names; suspensions must not fill the 3000 acts; whoever lets a
  newcomer in compares the number on both screens; the app's PIN does not
  cover files already in the downloads folder.
- Proposed split: S8.1 relay and sending, S8.2 settings, S8.3 suspending and
  entering without an admin.

- A whole night of Doze on Android: forced deep Doze passed 8 of 8 on an
  Android 16 tablet, without a battery exemption.

## Out of scope

- A direct connection between two homes (hole punching): S14.
- The iPhone and guests by link: S9.
