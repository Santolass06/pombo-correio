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

## Detail session (open since 2026-12-24)

No code before the decisions below are taken by the owner.

**Found so far**

- **A browser refuses our relay as it is.** The relay shows its own pinned
  certificate, and a page can only talk to a server whose certificate the
  browser trusts, or whose hash the page names. This decides the whole sprint.
- **`core` builds for wasm32** once `getrandom` gets its `wasm_js` feature:
  tried in a scratch copy on 2026-12-24. Whether it runs, how fast and how
  large it is, was not measured.
- **Naming the hash** is `serverCertificateHashes` of WebTransport: Chrome
  100, Firefox 125 and Safari 26.4, by
  [MDN's data](https://github.com/mdn/browser-compat-data/blob/main/api/WebTransport.json).
  An [open report](https://github.com/hyperium/h3/issues/347) says Safari does
  not manage it with a pinned certificate, so a real iPhone decides.
- **A certificate for an IP address** exists at Let's Encrypt
  [since January 2026](https://letsencrypt.org/2026/01/15/6day-and-ip-general-availability.html),
  for six days, and proving the address needs
  [port 80 or 443](https://letsencrypt.org/docs/challenge-types/).

**To decide**

- [ ] How a browser reaches the relay: (a) WebTransport with the hash in the
      link, no domain; (b) an ordinary certificate, for a domain or an IP.
- [ ] Who serves the page, since whoever does can change it and see the keys.
- [ ] What the web app on the iPhone promises, after trying it on one.
- [ ] Limits of a guest's link: deadline, downloads, size, PIN.
