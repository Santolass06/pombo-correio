# Pombo-Correio

File sharing between your home devices, **byte for byte**, without handing your
content to third-party services. What arrives is identical to what left: no
recompression, no conversion.

*Pombo-correio* is Portuguese for "carrier pigeon".

> **Work in progress.** There are no releases yet: you build it from source. Only
> use it on a network you trust (see [Security](#security)).

## What it does today

- Sends and receives over the **local network**, device to device, with no server
  in between. Devices find each other on their own (mDNS).
- Encrypts each file's content, name and declared size.
- Verifies every block (BLAKE3) and **resumes** interrupted transfers: just
  send the file again.
- Cancels from either side, keeping what has already arrived.
- Does not duplicate a file that is already there; a different file with the same
  name is saved as `name (1)`.
- No file contents move between two devices until each has compared the other's
  safety number: the sender confirms the destination, and the receiver accepts
  the sender the first time it tries. Before that acceptance, the receiver does
  see the name and size of the file being offered, so it knows what is asked.
- **Asks before receiving**, except from the devices you choose, and asks again
  before a large file on mobile data.
- Joins your devices in a **family**: a list signed by its admins, so members do
  not accept each other one by one, a lost device is suspended by any member or
  revoked for good by an admin, and a root on paper recovers it. An admin can
  promote another, or name a substitute for the day no admin is left.
- Sends to a device that is **off or away** through a **relay** you run yourself
  (`pombo-relay`, on a computer at home that is always on). It keeps the file
  sealed until it is collected, and holds no key.
- Comes as a **graphical app** and a **command-line tool** (`pombo`), sharing the
  same transfer logic.

Away from home, devices find the relay by its domain or by BitTorrent's public
list, where its address is published encrypted for the family. It needs a port
open in the router. That path is proven inside the home network only, not yet
from mobile data.

## Platforms

"Validated" means tried between real machines; building or passing the automated
tests is not enough. The details of each trial, with dates, are in
[plan/](plan/CONTEXT.md).

| System | Status |
|---|---|
| Linux x86-64 | validated |
| Linux ARM64 | the relay, on a Raspberry Pi 5; the app never tried |
| Windows 11 | an earlier version was validated; the current protocol was not tried there yet |
| Android 8 or later | an earlier version validated on 16; the current one on 14, on an emulator only (on 11, with the stock WebView, it receives but the window stays blank); other versions untried |
| macOS | automated tests only; **never tried on a real device** |
| iPhone and iPad | nothing yet (planned as a web app) |

## Security

Content is encrypted (XChaCha20-Poly1305, with a new key for each offer, sealed
to a key the destination renews every day). Keys are exchanged with X-Wing
(X25519 and ML-KEM-768) and signatures are ML-DSA-65 with Ed25519, so what is
recorded today should not open to a quantum computer later. The libraries were
not all audited, and neither was this project. What is defended, by which test,
and what is not, is in [plan/threat-model.md](plan/threat-model.md). What is
**not** protected yet:

- **The destination is only as safe as the comparison.** The first time you send
  to a device, nothing leaves until you confirm that its safety number matches
  the one it shows. A device with a new key is always asked again, and flagged
  as changed when it keeps the name of one already confirmed (a new key under a
  new name looks like any new device). If you confirm without comparing, a
  device posing as another one gets the file.
- **Acceptance is only as safe as the comparison.** A device that has not been
  accepted is refused and the receiver is asked; if they accept without
  comparing the number, a device posing as another one can send files. Outside
  a family, a stolen device cannot be revoked other than by hand.
- Between two devices, transport is plain HTTP with the content sealed inside.
  Someone watching the network sees device names, public keys and the amount of
  data transferred. The link to the relay is TLS, and the relay sees sizes,
  times and which device collects.
- Cancellation notices are signed by the device that cancels and checked against
  the other side of that transfer, so a third device cannot stop it. A version
  from before signed notices is not understood: the other side only sees the
  connection drop.
- Each device's private key is stored in an unencrypted file (on Linux and macOS,
  readable only by its owner).

Do not expose a device's port to the internet; only the relay's is meant for it. To report a vulnerability, see
[SECURITY.md](SECURITY.md).

## Getting started

You need stable [Rust](https://rustup.rs). For the graphical app you also need
Node 24 and the
[Tauri prerequisites](https://v2.tauri.app/start/prerequisites/). On Ubuntu:

```sh
sudo apt-get install libwebkit2gtk-4.1-dev libappindicator3-dev librsvg2-dev libdbus-1-dev patchelf
```

### Graphical app

```sh
cd ui
npm install
npm run app:build
../target/release/pombo-correio-app
```

Open it on both devices, on the same network, pick the destination from the list
and then the file to send. It only receives while it is open. Received files go
to the Downloads folder, or to one you choose in Settings. The command-line tool
keeps them in the `received` folder of its data directory
([where that is](RUNNING.md#where-data-is-stored)).

### Command line

```sh
cargo build --release -p pombo-correio

./target/release/pombo receive                         # receive, on one device
./target/release/pombo devices                    # on the other: list who is waiting
./target/release/pombo send photo.jpg "Laptop"       # send by name
./target/release/pombo send photo.jpg 192.168.0.20:53318   # or by address
```

The first send to a device stops and prints its safety number. Compare it with
the one that device shows (`pombo identity`, or Settings in the app) and, if it
matches, repeat with `--confirm "<number>"`. On the receiving side, a device
that has not been accepted is refused and its number printed; restart with
`pombo receive --accept "<number>"` to accept it.

It sends one file at a time; folders are not supported.

### Android

To build, sign and install it, see
[RUNNING.md](RUNNING.md#android). Before you use it:

- The app asks for access to "photos and videos". Without it Android **strips the
  location** from the photos and videos you send; the app sends them anyway and
  warns you.
- Received files go to Downloads, or to a folder you choose, and stay there if
  you uninstall the app.
- Sharing from another app to Pombo-Correio also sends, several files at once if
  needed.
- It receives in the background, with a notice, until the app is swiped away; a
  setting keeps it receiving after that too. If the manufacturer
  restricts it to save battery, it stops receiving.
- It needs an up-to-date Android System WebView (Chrome 85 or later); with an
  older one the window stays blank.

### If nothing arrives

The receiving device's firewall must let in port 53318 (TCP) and discovery
(5353 UDP): see [RUNNING.md](RUNNING.md#firewall). On Windows, antivirus
software may block the program, which is not signed yet.

## Roadmap

In the order set out in [plan/roadmap.md](plan/roadmap.md): what everyday use
asks for, sending by link or QR code to people without the app (iPhone
included), remote help tools and, last, visual polish. Signed updates for the
computers and the Android store are designed or planned and not done.

## Code

The password suggestions use the EFF large wordlist
(<https://www.eff.org/dice>), licensed CC BY 3.0; see
[core/src/words/ORIGIN.md](core/src/words/ORIGIN.md).

Everything in the repository is in English: code, the texts a person reads,
commits and the development documents in `plan/`. The code carries no comments:
the reasons live in names, tests, lint messages and `plan/`.

| Folder | What it is |
|---|---|
| `core/` | pure Rust: protocol, identity, encryption and blocks |
| `net/` | discovery, sending and receiving |
| `relay/` | `pombo-relay`, which keeps sealed files for a device that is away |
| `cli/` | the `pombo` command-line tool |
| `ui/` | the app: Tauri 2 and Svelte 5; the bridge to the network code is in `ui/src-tauri/` |
| `proofs/` | Lean proofs of the pure logic, each tied to the code by a test |
| `scripts/` | tests and trials between devices |
| `design/` | interface mock-up |

```sh
scripts/test.sh   # everything that can be proven on a single machine
```

More in [RUNNING.md](RUNNING.md).

## Licence

[BSD Zero Clause](LICENSE) (0BSD): use, copy, change and distribute it for any
purpose, with no conditions, not even attribution. It comes with no warranty.
Third-party dependencies and files keep their own licences.
