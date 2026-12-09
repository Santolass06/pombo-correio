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
- Verifies every 1 MiB block (BLAKE3) and **resumes** interrupted transfers: just
  send the file again.
- Cancels from either side, keeping what has already arrived.
- Does not duplicate a file that is already there; a different file with the same
  name is saved as `name (1)`.
- No file contents move between two devices until each has compared the other's
  safety number: the sender confirms the destination, and the receiver accepts
  the sender the first time it tries. Before that acceptance, the receiver does
  see the name and size of the file being offered, so it knows what is asked.
- Comes as a **graphical app** and a **command-line tool** (`pombo`), sharing the
  same transfer logic.

There is no dedicated path outside the local network yet: it only works if both
sides can already reach each other (over a VPN, for instance), by typing the
address in the command-line tool.

## Platforms

"Validated" means tried between real machines; building or passing the automated
tests is not enough. The details of each trial, with dates, are in
[plan/](plan/CONTEXT.md).

| System | Status |
|---|---|
| Linux x86-64 | validated |
| Linux ARM64 | automated tests only |
| Windows 11 | command line validated, including the latest fixes; the window was validated before them, and sending from it to Linux is unverified |
| Android 8 or later | validated on 16; 11 and 14 on emulators only (on 11, with the stock WebView, it receives but the window stays blank); other versions untried |
| macOS | automated tests only; **never tried on a real device** |
| iPhone and iPad | nothing yet (planned as a web app) |

## Security

Content is encrypted (XChaCha20-Poly1305, with a new key for each offer, sealed
to the destination's key) and the manifest is signed by the sender (Ed25519).
What is **not** protected yet:

- **The destination is only as safe as the comparison.** The first time you send
  to a device, nothing leaves until you confirm that its safety number matches
  the one it shows. A device with a new key is always asked again, and flagged
  as changed when it keeps the name of one already confirmed (a new key under a
  new name looks like any new device). If you confirm without comparing, a
  device posing as another one gets the file.
- **Acceptance is only as safe as the comparison.** A device that has not been
  accepted is refused and the receiver is asked; if they accept without
  comparing the number, a device posing as another one can send files. There is
  no member list yet, so a stolen device cannot be revoked other than by hand.
- Transport is plain HTTP. Someone watching the network sees device names, public
  keys and the amount of data transferred.
- Cancellation notices are signed by the device that cancels and checked against
  the other side of that transfer, so a third device cannot stop it. A version
  from before signed notices is not understood: the other side only sees the
  connection drop.
- Each device's private key is stored in an unencrypted file (on Linux and macOS,
  readable only by its owner).

Do not expose the port to the internet. To report a vulnerability, see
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
and then the file to send. It only receives while it is open. Received files go to
the `received` folder inside the app's data directory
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
- Received files stay in the app's private folder, and the app cannot open or
  export them yet. **Uninstalling deletes them.**
- Sharing from another app to Pombo-Correio also sends, several files at once if
  needed.
- It receives in the background until the app is closed. If the manufacturer
  restricts it to save battery, it stops receiving.
- It needs an up-to-date Android System WebView (Chrome 85 or later); with an
  older one the window stays blank.

### If nothing arrives

The receiving device's firewall must let in port 53318 (TCP) and discovery
(5353 UDP): see [RUNNING.md](RUNNING.md#firewall). On Windows, antivirus
software may block the program, which is not signed yet.

## Roadmap

In the order set out in [plan/roadmap.md](plan/roadmap.md): trust between devices, a
self-hosted relay so it works away from home, sending by link or QR code to
people without the app (iPhone included), remote help tools and, last, visual
polish. Of trust, local acceptance already works (each side compares the other's
safety number); the family managed by administrators who enrol and revoke
devices has its signed list and checks in place, and a family can be created
from the command line (`pombo family create`), with its root key on paper or in
a password-encrypted file, and its administrators managed there; lists do not
travel between devices yet, and enrolling other devices does not exist yet. The rest
does not exist yet.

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
| `cli/` | the `pombo` command-line tool |
| `ui/` | the app: Tauri 2 and Svelte 5; the bridge to the network code is in `ui/src-tauri/` |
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
