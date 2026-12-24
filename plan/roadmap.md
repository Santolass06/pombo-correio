# Sprint order and dependencies

The table that decides what comes next, with the limits per platform.

### Next sprints

New numbering. The numbers S6.1 and S9 to S14 of the discarded work, and
those of the `s7-relay` branch, do **not** match these.

| Sprint | Content | Earlier idea | Depends on |
|---|---|---|---|
| S7 | Membership and administration; refusals by code and texts in one place | S9 (trust), redone | Phases A–D |
| S7b | Code, protocol and files in English | new | S7 merged into `main` |
| S7c | Post-quantum hybrid encryption in the envelope and an offer signed in full (see «Post-quantum encryption»); the S7/S7b review fixes; everything in the repository in English | new | S7b |
| S7d | Post-quantum signatures (ML-DSA) in the identity and the family; then fixed vectors and the single reinstall | new | S7c |
| S7e | Quality with proof: the product against its physical limits, every wait, warning and class of bug removed or proved unavoidable, every decision with its evidence | new | S7d |
| S8 | Relay: work without Tailscale; forward secrecy for transfers lands first (see [ideas.md](ideas.md), decided on 2026-12-10); then settings, updates on every platform, and the family without its admin | S7 | S7e |
| S10 | Everyday, and the app's lock | S11 | S7 |
| S9 | Browser: guests by link/QR, and the iPhone, tried on a real one first | S7-R5 and S8 | S8 |
| S9b | Near me: find and pair over Bluetooth (see [ideas.md](ideas.md)) | new | S7, S9 |
| S11 | Clipboard, on an explicit action first | S10 | S7; relay in S8 |
| S12 | Family: simplicity, diagnostics, the safety number tried with people | S12 | S9 |
| S13 | Remote help: find the phone, the device's state, then commands | S14 (K1, K2, K6) | S7, S8 |
| S8b | Several families on one device, flat first; settings per family and the admin's rules | new | S8; a real case for nesting |
| S16 | Final look: animations and finishing touches (the redesign moved to S8 on 2026-12-24) | new | every earlier one that gets done |
| A | A native iPhone app, whenever it can be done: no number, no place in the order | new | S9 and a Mac |

**Reordered on 2026-12-18** after an outside review: S10 comes right after S8,
since it depends only on S7 and is worth it at once; S8b waits for a real case
of several families. Out of the order, each with the condition that reopens
it in its own file: S8c (public relays), S14 (shared screen and voice) and
S15 (extras).

Fixing the failures of the old S6.1 moved to Phase A.

#### The app's languages (decided on 2026-12-01, changed on 2026-12-09)

It covers the window, the terminal and the Android notification.

- **S7:** the receiver's refusals stop crossing the network as text, which
  the sender showed as it arrived, and become an **error code**, before the
  compatibility vectors are fixed (the first real install). The texts are
  gathered in one place, so the new screens are born translatable.
- **S7c (2026-12-09):** everything in the repository moves to English,
  including the texts a person reads; English is now the app's language.
- **S16 (final look):** a Portuguese translation and the choice between
  English and Portuguese, which by default follows the device's language. It
  stays at the end because that is when all the screens exist and no longer
  change: translating earlier would mean translating twice. Until then the
  catalogue (`ui/src/lib/texts.ts`, `net/src/texts.rs`) keeps the screens
  ready to translate. Decided on 2026-12-02.
- **S8 (changed on 2026-12-14):** the translation comes forward to S8, with
  the simple mode. The app follows the system's language, Portuguese if it is
  Portuguese and English otherwise, and the person can change it.

#### Post-quantum encryption (decided on 2026-12-03)

*Why.* On 2 December 2026, eight companies (among them Apple, Google,
Microsoft, Cloudflare and Anthropic) backed the US government's guidance to
migrate «as fast as possible» to NIST's post-quantum algorithms. The practical
reason is *harvest now, decrypt later*: whoever records traffic today can read
it when there is the capacity to break elliptic-curve cryptography. Sources:
the joint statement, published by the signatories, and that day's press. The
theoretical result on lattices (ML-KEM's family) that came with the news was
judged to be no practical threat; it is a reason for **hybrid**, not for
waiting.

*What touches us.* The envelope wrapped the transfer key with the sender's
ephemeral X25519 against the receiver's **fixed** X25519. Whoever records a
transfer (home network, Tailscale, S8's relay) and one day breaks that X25519
reads the file, and family photos and documents are worth decades. Ed25519
signatures cannot be harvested: they only serve whoever forges them once there
is the capacity, and they change later. XChaCha20-Poly1305, BLAKE3 and
Argon2id stay.

*Design.* In the sprint file: [s07c-post-quantum-envelope.md](sprints/s07c-post-quantum-envelope.md).

*Left for later.* ML-DSA signatures (identity and family list), in S7d, right
after S7c and before fixing the vectors; the paper root stays possible,
because ML-DSA is also born from a 32-byte seed. In the relay (S8), TLS with a
hybrid key exchange (X25519MLKEM768).

### Limits per platform

From what is known of the platforms today; **each is confirmed with a run**
in its sprint, before promising.

| Capability | Android | iPhone/iPad (web app) | Windows, macOS, Linux |
|---|---|---|---|
| Send and receive on the local network | yes | no: no discovery and no server, it goes through the relay | yes |
| Receive with the app closed | with a background service | no, only a notification | with the app running |
| Ring to find | to be proven | no | does not apply |
| Remote commands | limited to what the system allows an app | not in the background | yes |
| Share the screen | with consent in each session | **no** | yes; Wayland asks for approval |
| See a shared screen | yes | yes | yes |
| Automatic clipboard | receive only; send with a tap | only with a tap | yes; GNOME limited |

A native iOS app (Apple account, 99 €/year) allows sharing the screen and
working better on the network, but does not remove every background
restriction.

### Decided on 2026-11-30 (second round)

1. **No Apple account.** The minimum on Android is 8. (Reopened on
   2026-12-14 for [Sprint A](sprints/sa-iphone-app.md); until then, the web app.)
2. **The relay runs on a self-owned server.** A single node: R4 (two nodes)
   stays open. It is accepted that guests see that server's IP.
3. **Remote commands:** detailed in S13.
4. **Administration:** settled in S7's detail session (2026-12-02): a paper
   root, 1 to 3 admins, removal with a wait.

**Before each sprint there is a detail session.** Phases A to D are approved
to go ahead now.
