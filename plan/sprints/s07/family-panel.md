---
status: closed
---

# The family panel in the app (design, 2026-12-03, branch `painel`)

Part of [S7](CONTEXT.md). (The names below are the ones of the time.)

A new tab, **Family**. The logic stays in `rede` (like the rest: the app and
the terminal only differ in what they show): the panel is the picture to show
(validity, admins, requests and time left, members, revoked, action log,
whether this device administers and the `familia.json` problem) and the
actions (appoint this device, request or make the removal, cancel, revoke,
change the validity) become `rede` functions the terminal uses too.
`pombo familia estado` now shows the panel; `pombo familia registo` shows the
log; `revogar` and `validade` come into the terminal.

*Screens:*
- **No family:** what it is, and «Create family». Creating shows the code (14
  numbered groups) and the warning; «I've written it down» asks for two random
  groups; then, optionally, «Also keep it in an encrypted file» (a suggested or
  chosen password, typed twice). The founding lives in Rust between the steps;
  giving up drops it and nothing is left.
- **A problem in `familia.json`:** a notice at the top of the app and in the
  tab (L11).
- **With a family:** validity; admins (this device marked); requests with the
  hours left; members; revoked; log. Whoever administers sees the buttons:
  request removal, revoke (in two taps: it is forever), validity, cancel a
  request against oneself. With the root (code typed, or file and password):
  appoint this device, remove at once, cancel a request.

*The root and the files in the app.* The code and the password go through
the bridge (they are small text; file bytes still do not go through). Rust
opens the pickers (the system dialog on the desktop, the Android picker on
Android) and reads or writes itself: reading the root file keeps it in Rust
until the password arrives; writing chooses the place **before** creating the
family, creates, and only then writes (on Android, if creating fails, it deletes
the empty document the picker created).

*What each side observes:* only this device. The others learn about the
changes when the list reaches them (enrollment branch); the panel says so.

*Failures:*
- giving up halfway through creating, or closing the app: the founding is
  lost, nothing written (as in the terminal);
- the save picker cancelled: it is asked before creating, so nothing changes;
  the chosen file already exists (desktop): refused, nothing changes;
- writing the file fails after creating: the family exists, the app says the
  paper counts and the file was not kept;
- the root is of another family, or the password is wrong: said, nothing
  changes;
- an action that would do nothing: the «why not» message, nothing changes.

*Left out:* enrolling devices and getting the list to the others (enrollment
branch); exporting the paper root to a file in the app (the terminal does it).

**How it ended (2026-12-03, branch `painel`).**
- `rede::painel`: the panel and the actions (appoint this one, remove,
  cancel requests, revoke, change validity, the root from paper or file, reading
  the file with a limit). The terminal now uses them; `pombo familia revogar`,
  `validade` and `registo` are new.
- «Why not» also refuses a validity outside the options or equal to the
  current one, and revoking or enrolling an already revoked device.
- The app: the Family tab (`ui/src/lib/Familia.svelte`) and
  `ui/src-tauri/src/familia.rs`; the `familia.json` problem stays in sight on
  every tab. Revoking asks for two taps. Leaving the tab drops the family being
  born and the chosen root file.
- `scripts/conduzir.py` drives the app through WebDriver (`tauri-driver` with
  `WebKitWebDriver`), in a test data folder: presses buttons by their text,
  types, reads the screen. It runs in `testar.sh` when there is a screen. It
  tries creating (wrong group refused, the code leaves the screen), the
  validity, the log and the notice of a damaged `familia.json`.
- *Where it is proven:* Linux desktop, on one machine, debug build. The save
  and open pickers (native dialog and Android's) cannot be driven by WebDriver:
  the path with an encrypted file in the app is only built (also for Android),
  not tried. It stays for the devices.
- *On the way, a race in cancelling an offer still without chunks:* with the
  button pressed and the offer's loop yet to see it (100 ms slices), a chunks
  `PUT` arriving in that interval got the 409 while the sender was sending the
  body; the connection dropped before it read it, and it concluded «failed».
  The chunks route now announces (and hands over the signed notice) before
  answering. The test `cancelar_reflete_nos_dois_lados_pelo_canal` failed about
  1 time in 10–15; afterwards, 80 of 80 (loopback).

**Review of `painel` (2026-12-03), fixed on the `inscricao` branch.** No
cryptographic break. Decided with the owner: the 48 h are a negotiated exit
(the text changed, the protocol did not) and a removed admin's revocations are
limited to the «reach» (see [admins](admins.md); the «reach» went in the next
review). Fixed:
- *P1 (major):* the app and the terminal on the same `familia.json` no longer
  lose each other's entries. On reading, the family sees whether the file
  changed (size, date, inode) and merges it with what it has; if memory had
  entries the disk did not, it rewrites it. Writing happens under a lock
  (`familia.trava`) and merges the disk first, if it changed. A test with two
  instances on the same file.
- *P2:* the «when» shown is capped at 9999-12-31 and the date in the
  interface gives «?» if it cannot be formatted (a signed `u64::MAX` broke the
  tab).
- *P3:* the panel stopped being quadratic (revoked by set, requests computed
  once) and carries only the 200 most recent log lines, with the total; the
  view is read off the window's thread. 10 000 revocations: under 3 s in debug
  (a test).
- *P4:* «expired» in sight in the app and the terminal, with what brings it
  back.
- *P5:* «Repair» also in the app, on the problem card.
- *P6:* on Android, the root file is reread after being written; if it fails
  or does not match, it is deleted. *Built (clippy for arm64), not proven on a
  device.*
- *P7:* a request whose author or target left, or that would leave the last
  one, says «no longer applies» and counts no hours.
- *P8:* «Never» shows the warning, in the app and the terminal.
- *P9:* the standby is visible, and the root removes it before getting in.
- *P10–P12:* revoking warns that it does not remove the admin key and names
  the device; the second tap disarms with another action or after 8 s; the
  terminal chooses by key without duplicates; plurals.
- *P13:* `conduzir.py` builds the app with the interface embedded, instead of
  loading whatever is on Vite's port.
- *P14:* `quick-xml` updated (`cargo update -p plist`).
- *P16, P17:* tests of the key not being written after the list and of
  cancelling by the root.
