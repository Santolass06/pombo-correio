---
description: Membership and administration (two layers, roles, a signed list)
status: closed
---

# S7: membership and administration

S7 is big: here are the overview, the transition and the pieces; each design
block has its own file. (The names below are the ones of the time; S7b put
the code, the protocol and the commands in English.)

- [The signed list: entries, order, validity](the-list.md)
- [Root on paper and in an encrypted file](root-on-paper.md)
- [Admins: appoint, remove, the 48 h wait](admins.md)
- [The family panel in the app](family-panel.md)
- [Enrollment, list exchange and renewal](enrollment-and-exchange.md)
- [Signed cancellation](signed-cancellation.md)
- [Rejections by code and texts in one place](rejection-codes.md)
- [Enrollment review](enrollment-review.md)
- [Tidying](tidying.md)
- [Review of `arrumacoes`](tidying-review.md)
- [Core fixes before the vectors](core-fixes.md)
- [Review of `nucleo`: what changes](core-review.md)
- [The audit findings: where they go](audit-findings.md)
- [Acceptance on reception](reception-acceptance.md)
- The code in English (S7b): [../s07b-english-code.md](../s07b-english-code.md)

Design decided in the detail session of 2026-12-02. It replaces the earlier
proposal (a single admin with a list that rules everything).

**First point.** «Confirmed destination» (in [the audit](../../audit-2026-12-01.md)):
it closes sending to an impostor. It is no longer provisional: it is half of
the local layer below.

#### Two layers

1. **Local, without an admin (the default).** Like phones' quick sharing:
   two devices trust each other when they accept each other, face to face or by
   phone, comparing the safety number. The sender confirms the destination
   («Confirmed destination»); the receiver asks on the first reception «accept
   this device?», with the number in sight. It works on the local network,
   without a relay and without a family created. In the terminal, a reception
   from an unknown device refuses and shows the number; it is accepted with
   `--aceitar "<number>"`.
2. **Family, managed.** A member list signed by the admins. Whoever is on the
   list is accepted by every member without local acceptance. It is what allows
   managing from a distance and, with the relay (S8), using it away from home.

**Revocation always wins.** A revocation signed by an admin overrides local
acceptance: a stolen and revoked phone stops being accepted also by whoever had
accepted it by hand. Revoked fingerprints are kept **forever** once seen and
never expire with the list. Only the **grant** expires.

#### Roles

- **Root.** An Ed25519 key that **only exists on paper**. On creating the
  family, the app generates it, shows it as a code to print or write down (32
  bytes in readable groups, with error checking; format to be fixed), confirms
  it was kept by asking for part of it, and deletes it from the device. It
  appoints and removes admins. Used only to recover.
  - **Also in a file, but always encrypted** with a password (the app
    suggests a generated one, 5 to 6 random words, and refuses weak ones);
    never in the clear. Whoever steals the file can try to guess it with time
    and without limit, hence the demand. The app recommends keeping it on a USB
    stick away from the computer and warns against folders synced with the
    cloud (it cannot prevent it). Recovering: open the file and type the
    password, the same as typing the paper code.
  - This password is not the «family password» refused below: it only
    protects your file and only you know it. Forgetting it makes the file
    useless, so paper stays recommended as a second copy.
- **Admins, 1 to 3.** Each signs with its own admin key, generated on its
  device and separate from the device's identity. They enroll and revoke
  members. The app suggests, without forcing, a second admin.
- **Members.** Enrolled devices.
- **Guests** (S9): they are not members.

**Removing an admin:**

- By another admin: a signed request, with a **48 h wait** (with a test).
  Every admin is notified and the target can cancel **at any time**, also after
  the 48 h. It is a **negotiated exit**: it serves whoever leaves by agreement,
  or whoever is not using the device. **Against the target's will, only the
  root removes**: also a dishonest admin or a stolen admin device (which can
  always cancel the request).
- By the root: **at once**, without a wait. It is the path for a stolen phone
  or a broken computer: on a new device, with the paper code, the lost admin is
  removed and the new device appointed.
- **The last admin is never removed** (Tailscale started preventing the same
  after a customer ended up with a frozen network).
- There is no family password: every admin would know it (it stops none of
  them) and anything derived from it kept at the relay would let whoever
  compromised it guess it with time and become an admin.

#### Joining the family

In S7, in person or by phone: the new device shows a QR or the number; the
admin confirms, signs the enrollment and hands over the list, which the device
then follows (it pins the root's key at that moment). Inviting from a distance
by link or code is S9's.

**Reinstalling the app creates a new identity.** The device becomes a guest
again, and the app suggests the admin revoke the old one.

#### Transition

The devices in real use stay as they are until the end of S7; then there is
**a single** reinstall (new identities, new signing) and the compatibility
vectors are fixed at that time: after S7b (names in English) and S7c (the
post-quantum hybrid envelope), which change the wire and the identity.

On the reinstall, the compatibility that only served today's devices goes:
the 401 without a code for «not yet accepted» (RFC 9110 keeps 401 for
credentials; it becomes 403 with the code). A tripwire test
(`o_401_antigo_sai_na_reinstalacao`) fails when the protocol version changes.
*Done in S7b:* the version became 3, the tripwire fired and the 401 went; the
sender decides by the code alone.

#### Left for later

- **S8:** the list distributed and renewed through the relay; the relay only
  serves members.
- **S9:** inviting to the family by link or code, and a file by link for
  whoever does not have the app.

#### Pieces

- [x] Confirmed destination (design in the audit; validation between machines
      to do).
- [x] Acceptance on reception, in the app and the terminal (validation between
      machines to do).
- [x] Rejections by code; the text catalogue.
- [x] List: format, signatures, merge, validity by duration, permanent
      revocations; checked in `core`/`rede`, also on the local network.
- [x] Signed cancellation.
- [x] Root on paper: generate, confirm, delete, recover; a file encrypted with
      a password (generate, export, import). Only in the terminal; the screens
      are the panel's.
- [x] Admins: appoint, remove with a wait, cancel, the last one protected.
      Only in the terminal; the list does not travel yet (enrollment branch).
- [x] The admin panel in the app (not at the relay: a compromised relay cannot
      enroll anyone) and the action log.
- [x] Enrollment by number (the QR goes to S9); list exchange after each send;
      renewal by an admin's presence.
