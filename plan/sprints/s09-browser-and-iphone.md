---
status: planned
---

# S9: browser: guests by link or QR, and the iPhone

First, before deciding anything about Sprint A (added 2026-12-18 from an
outside review): the web app on a real iPhone, sending and receiving through
the relay, with what it cannot do written down as the promise (no local
network server, no discovery, nothing in the background, no share sheet).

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

**Decided by the owner (third round, 2026-12-26):** an iPhone too old for
WebTransport (before iOS 26.4) is a guest only. It opens links, receives and
sends in Safari when the family has the ordinary certificate; it does not join
the family and gets no notices. The short code of the invitation waits for S12;
the relay may use the libraries `wtransport` and `instant-acme`.

**To decide**

- [ ] What the web app on the iPhone promises, after trying it on one.

## Design (2026-12-26, before the code)

**Three steps**, each usable and tried before the next: S9.1 a guest receives,
S9.2 a guest sends and a device is invited from a distance, S9.3 the web app on
a recent iPhone.

**What to try first, because it can change the design.** Real browsers
connecting to `wtransport` by the hash; Safari on iOS 15 fetching from the
ordinary certificate; 2 GB written to the page's private storage and handed to
the downloads, on the 7 Plus and on a computer. If the last one fails, 2 GB
comes down to what was measured.

Tried on 2026-12-26 with `wtransport` 0.7.2, headless Chrome 159 and Firefox
162 on a Windows desktop, server and browser on the same machine (loopback):

| | Chrome | Firefox |
|---|---|---|
| connects with the right hash, and with two hashes of which one is right | yes | yes |
| refuses a wrong hash, no hash, and a certificate of 15 days | yes | yes |
| 256 MiB over WebTransport | 173 MiB/s | 156 MiB/s |
| 2 GiB written to the page's private storage | 1828 MiB/s | 1684 MiB/s |

The disk's figure includes the system's cache. Not tried yet: between machines,
any iPhone, the ordinary certificate, and handing the 2 GB to the downloads.

### The two doors of the relay

The devices' door does not change: it takes only X25519MLKEM768 and the pinned
certificate. Guests get doors of their own, closed until the relay's owner
opens them, which serve only the guests' routes.

- **By hash:** WebTransport over QUIC, UDP on the port the relay already uses.
  An ECDSA P-256 certificate of 14 days, starting a day back for a clock that
  lags. The next one is made after 10 days and takes over after 12; a link made
  in between carries both hashes, so a link of 24 hours never outlives its
  certificate, even if the relay looks at it only once in 20 hours.
- **By an ordinary certificate:** HTTPS on another port, which the router shows
  as 443. The relay gets it from Let's Encrypt with the TLS-ALPN-01 proof, for
  the domain or for the home's address, and renews it at half its life. It
  answers only the page's own origin (CORS).
- One set of handlers behind both, so the rules cannot differ. The page tries
  the hash first when the browser has WebTransport, then the certificate.
- The settings show each door as open, closed, or the reason it does not work,
  after a check from outside. A relay nobody reaches from outside makes no
  links: the app says so when the link is asked for, not to the guest.

### A guest receives

- **The link** is `https://<page>/#<everything>`: version, the relay's addresses,
  the hashes, the deposit's number and a random 32-byte key. All of it is after
  the `#`, so GitHub learns that the page was opened and nothing else. It fits
  a QR.
- The file key and the *claim* both come from the link's key and the PIN, each
  with its own label. The relay keeps only the claim's hash: with the number
  alone nobody reads a byte, and the relay cannot try PINs, not having the key.
- The member's device seals the manifest and the chunks as today, with no
  recipient, and deposits them with the family's pass, inside the family's
  space. The relay learns size, times and addresses, not the file's name.
- The page shows name and size, then collects. Each chunk is opened and checked
  in a worker and written to the page's private storage; after the root checks,
  it is handed to the downloads and the page confirms. The relay deletes on the
  confirmation.
- **«One download»** is one confirmed. A guest who never confirms is cut off
  after the relay has served three times the size, or at the deadline.
- **The PIN:** ten wrong claims and the link dies.

| What goes wrong | The guest sees | The member sees |
|---|---|---|
| the connection dies midway | it goes on from the last chunk while the page is open; a closed page starts over | «not collected yet» |
| it dies after the file is whole, before the confirmation | the file is saved | «not confirmed»; the relay deletes it at the deadline |
| already used, cancelled or past the 24 h | one message, the same for the three | collected, cancelled or expired |
| the home's address changed, or the relay is off | «cannot reach the sender's home: ask for a new link» | the link marked as broken once the relay knows its new address |
| no private storage (a private window) | works up to a size that fits in memory, else «open it in a normal window» | nothing |
| the wrong PIN | how many tries are left | the link died, after ten |
| somebody else opened the link first | «already used» | collected, with the time: the warning that it leaked |

### A guest sends

- The member's device makes a key pair for that link alone and hands the relay
  a *ticket*: the public key, the hash of a secret, 2 GB, 24 hours, one
  delivery, the member it is for.
- The link carries the ticket's number, the secret and the hash of the public
  key. The page takes the key from the relay and refuses one that does not
  match, so the relay cannot put its own in the middle.
- The page seals in the browser and deposits; space is counted when the
  delivery starts, not when the link is made.
- The member sees «from the link you made for …», the name and the size, and
  always has to accept, even where files from the family enter by themselves.
  A guest proves only that they hold the link, never who they are, and the card
  says so. Refused or expired, the relay deletes it.
- The link's private key is deleted once the file is received or refused, or
  a day after the deadline: a delivery made in the last minute still opens.
- If the connection dies midway, the page asks how many chunks are kept and
  goes on; a closed page loses the file it was reading and starts over.

### Invitation from a distance

A link or a QR, single use, at most 3 hours, opened in the app of the new
device. It carries a random 32-byte secret, so nobody can guess it and no PAKE
is needed. Whoever invites still compares the safety number, by voice, before
signing: the link alone never lets a device in. The short code waits for
[S12](s12-family-updates.md), since it is the only piece that needs CPace, and a person who can
receive a message can receive a link.

### The page

A folder of its own, `web/`, with no package from npm: one page, one worker and
the core as WebAssembly, in two builds, with SIMD and without (iOS before
16.4). A strict content policy, no script from elsewhere, no statistics.
Published only by CI from `main`, with the hash of each file in the release, so
a changed page can be noticed by whoever compares; a guest will not. In English
or Portuguese, by the browser's language.

### Pre-mortem

- *The link leaks through the messaging app.* One download and the time shown
  to the member; the PIN for what matters.
- *A preview robot opens the link.* It gets the page without what follows the
  `#`; a robot that runs the page collects nothing until the button is pressed.
- *The page is changed by whoever takes over the GitHub account.* It reads what
  passes through it from then on. Devices of the family do not use the page.
- *The relay is found by scanners once 443 is open.* The guests' doors have no
  list, no name and no answer without a number of 128 bits, and the limits per
  address of the devices' door.
- *Let's Encrypt is down or the port closes.* The certificate for an address
  lasts six days: the member is told at the first failed renewal, and links by
  hash go on working.

## Pieces

**S9.1, a guest receives**

- [ ] The tries above, each written here with the browser and the version.
- [x] `core` for wasm32 (`web/`, 2026-12-26): `scripts/web.sh` builds it with
      SIMD and without, about 200 kB each, and `web/core.test.mjs` opens in both
      what the native code sealed, byte for byte, and refuses what was touched
      (in Node on the laptop; not yet inside a browser). The reverse comes with
      S9.2, where the browser seals.
- [x] The link and what comes out of it (`core/src/guest.rs`): a cut or changed
      link is told apart from a later version
      (`a_link_reads_back_the_same_and_a_cut_or_changed_one_is_incomplete`), and
      the claim opens nothing
      (`the_claim_opens_nothing_and_another_pin_gives_another_claim_and_another_key`).
      Mutation still to run.
- [x] What the relay keeps for a guest (`relay/src/guests.rs`, 2026-12-26):
      left by a member with the family's pass and inside its space, given to
      whoever shows the claim, deleted on the confirmation, at the day, at the
      tenth wrong claim or after three times the size
      (`a_link_never_gives_more_than_ten_wrong_tries_three_times_the_size_and_a_day`
      and `relay/tests/guests.rs`, on loopback).
- [x] The door by hash (`relay/src/by_hash.rs`, 2026-12-26), closed unless the
      relay runs with `--guests`. Its rotation
      (`a_link_made_at_any_moment_still_names_the_certificate_shown_until_it_ends`)
      and a collection by a WebTransport client that checks the hash
      (`a_guest_collects_by_the_hash_of_the_certificate_and_by_no_other`), on
      loopback. A member's device learns the hashes and the addresses seen from
      outside through `/r1/door/{id}`, with its pass. Still to do: a browser
      collecting through it, and between machines.
- [ ] The door with the ordinary certificate, tested against a local authority.
- [ ] Links: made, listed, cancelled in the app and in `pombo`; QR.
      Done in `net/src/guests.rs`
      (`a_member_makes_a_link_and_whoever_has_only_the_link_and_the_pin_collects_the_file`)
      and in `pombo link` (`a_link_is_made_listed_and_cancelled_in_the_terminal`),
      on loopback. Written in the app, on the Send tab (`Guests.svelte`), but not
      yet seen on screen: `guests` in `scripts/drive.py` was never run. The QR
      is missing. Only one link is made at a time.
- [ ] The page, driven in Chrome and Firefox by a test; on the 7 Plus by hand.

**S9.2, a guest sends, and the invitation**

- [ ] The ticket, the page that sends, the card that always asks.
- [ ] The invitation by link and QR.

**S9.3, the iPhone**

- [ ] The web app on a recent iPhone: installing, notifications, sending
      through the Files app (it avoids the HEIC to JPEG conversion).

## Closing

- [ ] Every check passes, then the CI and the tag.
- [ ] `scripts/clean.sh`: old builds and test leftovers deleted.
