---
status: closed
---

# Acceptance on reception (design, 2026-12-02)

Part of [S7](CONTEXT.md). (The names below are the ones of the time.)

- The receiver keeps the accepted devices in `aceites.json` (full fingerprint
  and name). `conhecidos.json` stops being used: it recorded anyone who sent,
  without comparison, and cannot start counting as acceptance.
- The decision happens at the offer, after checking the signature and opening
  the manifest (to show the name and size) and **before** reading the partial
  or reserving anything. Not accepted: a 403 «not yet accepted» answer, and
  nothing waits on the receiver's side except the request in the window.
- The HTTP request is not held open waiting for the person: the sender has
  timeouts of seconds, and a connection hanging on phone screens dies. Once
  the device is accepted, the sender **repeats**; in the app, with a «Try
  again» button and the files kept (as with the destination to confirm).
- *What each side observes:* the sender sees «waiting for X to accept this
  device», with its own number, for the other to compare; the receiver sees «X
  wants to send you «file» (size). Accept this device?», with X's number. One
  request per device: repeating does not stack cards.
- *Terminal:* a reception from an unknown device refuses and shows the
  number; it is accepted by starting with `pombo receber --aceitar "<number>"`
  (it can be repeated). The number only counts for the identity whose number it
  is, and it is kept.
- *Pre-mortem:* the connection drops after the 403 → nothing to clean, the
  request stays in the window; accepting later only records the device. The app
  closes before accepting → the request is lost and comes back with the next
  send.
- A neighbour can fill the window with requests: one card per fingerprint,
  and S10's panel will handle silencing.
- Revocation (S7's list) goes into this same decision and wins over
  acceptance.
- The offer's «new» field goes: every offer that gets through is from an
  accepted device.

**How it ended (2026-12-02, branch `aceitacao-na-rececao`).**
- The refusal uses the 401, which no other refusal uses; the next item
  («rejections by code») swaps it for a code.
- The reception gets a deciding function (a gatekeeper), like the send: in
  the app and the terminal it is the accepted registry; the transfer tests,
  which are not about acceptance, pass one that accepts everyone.
- In the window, the receiver has an «Accept» / «Not now» card with the
  number; the sender, a card with its own number and «They accepted — try
  again».
- The scripts start the receivers with `--aceitar` and the number the sender
  shows; the Android one accepts the computer by pressing the app's card, after
  checking the number is its, and `android-envia.sh` reads the number from the
  app in Settings.
- On the way: the test `dois_envios_em_simultaneo_nao_corrompem` waited a fixed
  200 ms for one of the connections to be refused and failed with the machine
  busy; it now waits for the refusal.
- Proven on loopback: `rede` tests (unknown refused without leaving a partial,
  accepted gets through, impostor with the same name refused, name changed),
  the terminal's (codes 4 and acceptance kept) and the bridge's;
  `scripts/testar.sh` complete. To validate: the window, the Android scripts
  and between machines.
