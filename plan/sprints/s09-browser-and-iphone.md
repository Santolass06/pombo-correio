---
status: planned
---

# S9: browser: guests by link or QR, and the iPhone

First, before deciding anything about Sprint A (added 2026-12-18 from an
outside review): the web app on a real iPhone, sending and receiving through
the relay, with what it cannot do written down as the promise (no local
network server, no discovery, nothing in the background, no share sheet).

- [ ] `core` for wasm32.
- [ ] **Send to a guest:** `https://domain/d/<id>#<key>`.
- [ ] **Receive from a guest:** a link of yours with your public key; the
      browser encrypts for you before sending.
- [ ] QR for both directions.
- [ ] **Invitation to the family from a distance** by link or short code
      (TeamViewer style): single use, lasts **at most 3 h**, and whoever
      invites confirms the number of the device joining before signing. A short
      code is never an encryption key (it would be forced offline); it only
      works through a PAKE (CPace), with one guess per attempt and a limit of
      attempts at the relay.
- [ ] The web app on the iPhone: installing, notifications, sending through
      the Files app (it avoids the HEIC→JPEG conversion).

**Privacy:** the key goes after the `#`, which the browser does not send to
the server. Only through the relay, never on the local network; only members
create links (Firefox Send closed in 2020 because of abuse of unauthenticated
uploads); single use, a deadline, limits on downloads, size and throughput; an
optional PIN sent through another channel. **Limits:** the relay sees sizes,
times and IPs; the guest sees the server's domain and IP; whoever controls the
server can serve tampered code to the page. The channel the link is sent
through (messaging) sees the key, hence the PIN.
