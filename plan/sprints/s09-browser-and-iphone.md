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
- **`core` runs in a browser, and fast enough** (2026-12-26, a throwaway page,
  headless Chrome 159 and Firefox 162 on a Windows desktop, 1 MiB pieces, middle
  of three runs). It opened an envelope and a piece sealed by the native code,
  and in Node it refused the same piece with one bit changed. The module has
  438 kB with SIMD (419 kB without, about 170 kB of it compressed). Not measured
  on a phone, nor with the network or the disk in the way.

  | With SIMD | Chrome | Firefox |
  |---|---|---|
  | sealing | 486 MiB/s | 339 MiB/s |
  | opening | 445 MiB/s | 301 MiB/s |
  | hashing | 823 MiB/s | 696 MiB/s |
  | envelopes sealed and opened | 2958 a second | 2894 a second |

- **Naming the hash** is `serverCertificateHashes` of WebTransport: Chrome
  100, Firefox 125 and Safari 26.4, by
  [MDN's data](https://github.com/mdn/browser-compat-data/blob/main/api/WebTransport.json).
  An [open report](https://github.com/hyperium/h3/issues/347) says Safari does
  not manage it with a pinned certificate, so a real iPhone decides.
  WebKit marks it [done](https://bugs.webkit.org/show_bug.cgi?id=300057).
- **Such a certificate lasts two weeks at most**
  ([reported from the specification](https://community.letsencrypt.org/t/two-week-lasting-certificates-to-comply-with-webtransport-requirements/209345))
  and its key is
  [ECDSA P-256](https://developer.mozilla.org/en-US/docs/Web/API/WebTransport/WebTransport).
  So the relay needs a second certificate that it renews, a link by hash cannot
  outlive it, and the web app on the iPhone must learn the next hash in time.
- **Chrome is putting WebTransport behind its local network prompt**
  ([announcement](https://groups.google.com/a/chromium.org/g/blink-dev/c/OuQArRDHoBg)):
  a guest inside the same home may be asked for permission.
- **A certificate for an IP address** exists at Let's Encrypt
  [since January 2026](https://letsencrypt.org/2026/01/15/6day-and-ip-general-availability.html),
  for six days, and proving the address needs
  [port 80 or 443](https://letsencrypt.org/docs/challenge-types/).

**Decided by the owner (first round, 2026-12-26)**

- **Both ways to reach the relay, in this sprint**, since no later sprint has a
  place for the second: first WebTransport with the certificate's hash in the
  link, then an ordinary certificate. Safari before 26.4 has no WebTransport,
  so the second way has to speak plain HTTPS to serve an older iPhone.
- **GitHub Pages serves the page.** GitHub sees who opens it, never the key nor
  the file; whoever controls the page can change it, so the account and GitHub
  are trusted.
- **A guest's link to receive a file:** one complete download, 24 hours, 2 GB,
  an optional PIN sent through another channel.
- **iPhones:** a 7 Plus is at hand now; a more recent one later (an 11 or a
  mini, to be confirmed).

**Decided by the owner (second round, 2026-12-26)**

- **The ordinary certificate is for a domain or for the home's address**,
  whichever the family has: the app has to fit different kinds of people. The
  relay asks for it and renews it by itself. The settings say that the name or
  the address becomes public in the lists of certificates.
- **A link through which a guest sends to a member:** one delivery, 24 hours,
  2 GB, and nothing reaches the downloads before the member accepts.

**What each iPhone can prove** (from the sources, not tried on either)

- The 7 Plus stops at [iOS 15](https://discussions.apple.com/thread/255711921):
  no WebTransport, so only the ordinary certificate; no
  [SIMD in WebAssembly nor notifications](https://webkit.org/blog/13966/webkit-features-in-safari-16-4/),
  which came with 16.4, so it needs the module without SIMD. Files can go to
  the [page's private storage](https://webkit.org/blog/12257/the-file-system-access-api-with-origin-private-file-system/)
  from 15.2, though not in a private window.
- An iPhone 11 or later runs
  [iOS 26 and 27](https://engadget.com/2189977/ios-27-can-run-on-phones-as-old-as-the-iphone-11),
  so once updated it can try the certificate's hash, the notifications and the
  installed web app.

**To decide**

- [ ] What an iPhone too old for WebTransport and notifications is promised.
- [ ] What the web app on the iPhone promises, after trying it on one.
