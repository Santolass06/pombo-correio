# Architecture, requirements and risks

What Pombo-Correio is, the closed decisions, the architecture, product verification and the risks.

# Pombo-Correio

The family's Swiss army knife: share files without losing quality and help
from a distance whoever needs it (find the phone, remote commands, see the
screen), without handing content to third-party services.

---

## Context

The platforms to serve are Android, iOS, iPadOS, macOS, Windows and Linux
(x86-64 and ARM64). Quick Share depends on Bluetooth, which not every computer
has, and there is no single way to send a file between all of them. The
consumer alternatives recompress photos and videos, which is unacceptable.

Hosting is on modest self-owned servers, x86-64 or ARM64, both with hardware
crypto acceleration.

### Requirements

- Every platform above, including Linux ARM64.
- Designed for an **ordinary person**, with an **easy and accessibility
  mode** in which someone without technical knowledge can use it.
- **Byte-exact** transfer. No transcoding, ever.
- Several independent paths, with automatic fallback.
- **Work normally without Tailscale**, on the local network and outside it.
- The effort stays on the devices that transfer, not on the servers.
- **Two trust modes:** on the local network, each device accepts whom it
  wants, without an admin; in a family, admins enroll and revoke from a
  distance, and a compromised device that is revoked stops being accepted by
  all.
- **Guests without the app** send and receive files by link or QR, as
  privately as possible for the owner.
- Family support tools: find the phone, remote commands, see the screen and
  talk.
- No platform is left behind (see «Closed decisions»).

### Closed decisions

| Question | Decision |
|---|---|
| Apple Developer account | **No**. iOS stays a target platform, through the web app. |
| Stack | Rust + Tauri v2 + web interface. See the reasoning below. |
| Exposure | A relay on a self-owned server, reachable from the internet (domain and TLS). Tailscale only as an administration tool. |
| Platforms | A feature only closes on **every** target platform, or with the impossibility written down for each. |
| Membership | Two layers (S7): local acceptance between devices, and a family with enrollment and revocation by admins. Nothing is received from whoever was not accepted and is not a member. |
| Discarded work | The ideas are kept; the code is rewritten from scratch. |
| Where it is implemented | The local machine, with the test devices within reach. The web environment only plans and reviews. |
| Secrets | **None in the repository, which is public:** root and admin keys, the Android signing key, notification keys. |
| Encryption | Post-quantum hybrid from S7c: X-Wing (ML-KEM-768 + X25519) for the envelope; ML-DSA signatures in S7d. |

---

## Architecture

It describes the target: the relay, the links and parts of membership do not
exist yet. What the current version does is in `README.md`.

### A single wire format

The central simplification, and the one that saves the most work: **the
transports do not differ in protocol, only in how they reach the other
side.**

Everything is plain HTTP, and browsers speak it natively, which the
no-install path demands anyway.

There are two halves, and both are needed:

- **Up**: the sender pushes in a single `PUT` with the body streamed. It
  resumes with `?from=N`. It is what links device to device, and also device
  to relay. Done in S3.
- **Down**: the receiver pulls with a `GET` and `Range`. Only needed from the
  relay for the receiver. Comes in S8.

| Path | How the other side is reached | Goes through the server? |
|---|---|---|
| **LAN** | mDNS discovery → local IP | No |
| **Tailscale** | 100.x IP | No |
| **Relay** | URL of the home node, encrypted content, with a TTL | Yes, encrypted |
| **No-install link** | Short URL sent by WhatsApp/SMS | Yes, encrypted |

Tailscale comes almost for free: it hands out really routable IP addresses,
so it is the LAN path without changing a line.

QUIC stays out until a measurement justifies it. It would bring multiplexing
and better behaviour on lossy links, but it costs a second wire format and
browsers do not speak it. LocalSend uses plain HTTP and that is enough for it.

**Chunks are the unit of verification and resumption, not of requests.** One
HTTP request per chunk would be the naive design and would kill throughput
over the internet: at 1 MiB per chunk, gigabit is ~125 requests per second, and
with 30 ms of latency, sequentially, it does not pass ~33 Mbps. Instead it is
**a single request, with the body streamed**, letting TCP fill the pipe; the
chunks are checked as they go by. Resuming is restarting at the boundary of
the first chunk not yet checked.

### Where the bottleneck really is

In order, from the tightest to the loosest:

1. **Server upload** on the internet paths (~50–500 Mbps).
2. **Disk.** On an ARM board, a microSD card does ~50–100 MB/s and is the real
   ceiling; an NVMe through the PCIe HAT passes 800 MB/s.
3. **Gigabit LAN**: 125 MB/s.
4. **Encryption and hashing**: BLAKE3 and ChaCha20 run at 500+ MB/s, 4 to 40×
   above the wire. Never the bottleneck.

RAM is not on the list: what is left goes to Linux's page cache, which is a
better use than buffering in user space. Filling memory with whole files would
only take cache from the system and serialize read → encrypt → send, instead
of overlapping them.

A note on the cipher choice: with hardware acceleration AES-GCM beats ChaCha20
on the servers, but both are far above the network's throughput, so it does
not matter. The tie-breaker is iOS: in WASM there is no access to the AES
instructions, and there ChaCha20 wins comfortably. Hence XChaCha20-Poly1305.

### Security model

- Per device: an **Ed25519** pair (signing) and an **X-Wing** pair
  (ML-KEM-768 + X25519, encrypting), since S7c. Separate on purpose: reusing
  the same key for signing and key agreement is possible but fragile, and
  generating two pairs costs microseconds. ML-DSA signatures come in S7d.
- Membership in two layers: local acceptance and a list signed by the admins
  (see «S7: membership and administration»).
- A random key per transfer, wrapped for each recipient's public key. **The
  relay only sees ciphertext.** This matters precisely because the relay is
  exposed to the internet: compromising it exposes no file.
- No-install link: `https://home.example/d/<id>#<key>`. Browsers never send
  the `#` fragment to the server, so the model holds even with the recipient
  in a browser. An optional PIN on the side.

### High availability without replicating files

Files in transit are **ephemeral and resendable**. Building blob replication
between two weak machines would be paying a lot for nothing.

- Both nodes run the same binary, active-active, differing only in
  configuration.
- The client knows both endpoints and races them, keeping whichever answers
  first.
- **Blobs are not replicated.** The sender uploads to whichever node is up; if
  it falls halfway, it resends to the other.
- Only the device registry is replicated: it is small and changes little.

### Why Rust + Tauri v2

The choice of a PWA for iOS decided everything. Since the web interface **has
to exist anyway** for the iPhone, the right option is the framework that reuses
that same interface on the desktop and on Android. Flutter would force keeping
two interfaces for the same product.

```
core/     Rust. Protocol, identity, encryption, chunks. Builds natively; wasm32 planned (S9).
net/      Rust. Discovery, sending and receiving; talks through Event.
cli/      The `pombo` program.
ui/       TypeScript + Svelte. ONE interface, four consumers:
          Tauri desktop · Tauri Android · iOS PWA (S9) · download page.
          The Tauri v2 shell is in ui/src-tauri/.
relay/    Still to create (S8). Rust (axum + tokio), musl binaries for amd64 and arm64.
```

`core/` built for WASM makes the iPhone run exactly the same encryption and
chunk logic as Linux.

### Constraints found in the research

1. **Bytes never cross the Tauri IPC.** The IPC serializes everything to a
   JSON string and collapses with large payloads. Rust owns the file from
   start to end; the WebView only receives progress events. An architectural
   rule, not an optimisation.
2. **Safari on iOS transcodes HEIC→JPEG** when the file comes from the Photo
   Library through `<input type="file">`. It collides head-on with the
   requirement of not losing quality. Mitigation: route to the **Files** app,
   and leave `image/heic` out of `accept`. A real fix only with a native app.
3. **Android needs plugins**: `tauri-plugin-android-fs` (SAF and
   `content://` URIs) and a foreground service.
4. **Home-screen PWAs work in the EU.** Apple announced it would remove them
   in iOS 17.4 and reverted two weeks later, in March 2024.

### The Android shell (`MainActivity.kt`, `ReceiverService.kt`)

- **Files written before `super.onCreate`.** `super.onCreate` starts Rust, so
  everything Rust reads on start is written first: `device-name` (the name the
  person recognises, in Android's Settings, only reachable from Android code),
  `pending-share` and `no-media-location`. The files had Portuguese names
  until S7b (`nome-dispositivo`, `sem-localizacao`, `partilha-pendente`); the
  old ones are deleted.
- **`no-media-location`.** Without `ACCESS_MEDIA_LOCATION`, Android strips the
  location from the photos and videos the app reads: the file arrives with the
  same size and different content, and none of our checks notices. The marker
  lets Rust warn before sending. Android stops showing the permission dialog
  after two refusals.
- **`pending-share` always describes the current intent.** The read
  permission on a shared `content://` lasts only while the activity lives and
  cannot be persisted; a URI left from a share never consumed would fail later
  with a permission error nobody understands. Only `content://` from another
  app is accepted: a `file://`, or the app's own provider, would open with the
  app's permissions, and whoever shares could ask for the identity itself to
  be sent. Plain-text sharing brings no `EXTRA_STREAM`, so there is no file.
  The app is `singleTask`: when already open, a share arrives in
  `onNewIntent`, before `onResume`, so the file is ready when the WebView asks.
- **The foreground service.** Without it, some vendors' Android drops
  incoming connections as soon as the app leaves the foreground (the SYN
  arrives and is filtered). It hosts no work: the server runs in the app
  process; the service keeps the process alive with network priority and
  holds the MulticastLock, without which Android filters multicast and mDNS
  neither sees nor is seen (discovery then falls back to the address, not
  fatal). `START_NOT_STICKY` on purpose: a restart in a process with no
  activity would have no Rust server. The foreground type must match the
  manifest's (`specialUse`), or the service crashes; before API 34 the
  manifest's applies. The notification channel was `pombo_rececao` until S7b
  and is deleted.

### What was deliberately left out

- **Bluetooth as a transport.** iOS does not expose arbitrary file transfer
  to third-party apps and has no Web Bluetooth, and where it works it gives
  ~1–2 Mbit/s. The LAN already covers "we are both at home". Phones' quick
  share only uses Bluetooth to *discover* and moves the bytes over Wi-Fi Direct
  (and that hand-over is where flaws were found in it). Bluetooth to *find and
  pair* stays in the ideas («Near me»).
- **BitTorrent.** Its value is *many seeders for a popular file*; at home the
  source is always one. The useful parts (chunks, resumption, integrity,
  multiple connections) are inside the protocol through BLAKE3 Merkle, without
  dragging in `libtorrent`.
- **NAT hole punching / WebRTC.** It was the most expensive step of the
  original plan and is only an *optimisation* over the relay: it saves home
  bandwidth when both sides are away. Postponed until the relay hurts.
  `ponytail: the relay spends the home upload twice when both are remote; WebRTC if that bothers.`
- **QUIC.** See above.

---

## Verification

- **Integrity:** a BLAKE3 hash compared at both ends in every platform
  combination. A HEIC photo and a video must arrive with the same hash: this
  is the test that validates the central requirement.
- **Fallback:** force each path on its own (no mDNS, no Tailscale, no direct
  access) and confirm the send still arrives.
- **Node failure:** turn off each server halfway through a transfer; the app
  must recover by itself.
- **Resumption:** cut the network halfway through a large file; it must carry
  on from the chunk it was at.
- **Real usability:** a non-technical person sends a photo without spoken
  instructions. If it fails, the interface is wrong, not the user. It is the
  criterion that matters most.

## Risks

| Risk | Mitigation |
|---|---|
| HEIC transcoded on iOS through the Photo Library | Route to the Files app. A real fix needs a native app (99 €/year). |
| Installing the PWA on iOS is not obvious | Instructions with pictures; install in person when possible. |
| Tauri on Android is newer than on the desktop | S6 isolated, with plugins already validated. It fails early and visibly. |
| The home upload is the bottleneck with both sides remote | Accepted for now. WebRTC if it hurts. |
| iOS may evict the PWA's storage | No critical state only on iOS; identity recoverable by pairing again. |
| Losing the admin devices | The paper root appoints a new one; a second admin suggested (S7). Losing the paper too forces creating the family again. |
| Theft of the root paper | Whoever has it is the root: keep it like a passport (S7). |
| A revoked device is still accepted on the local network by someone who did not receive the revocation | The revocation passes at every contact between members and beats local acceptance; the validity limits the grants (S7); the relay distributes (S8). |
| The home IP is visible to guests if the relay runs at home | Open decision: home or a rented server (S8, S9). |
| A future quantum computer reads today's recorded envelopes | X-Wing from S7c; signatures move to ML-DSA in S7d. |
