# How to run

## Requirements

Stable Rust ([rustup](https://rustup.rs)). For the graphical app, Node 24 and the
[Tauri prerequisites](https://v2.tauri.app/start/prerequisites/); on Ubuntu:

```sh
sudo apt-get install libwebkit2gtk-4.1-dev libappindicator3-dev librsvg2-dev libdbus-1-dev patchelf
```

## Graphical app

**Build it with the Tauri CLI, never with `cargo` directly.**

```sh
cd ui
npm install          # first time only
npm run app          # development, with live reload
npm run app:build    # release build
```

The binary ends up in `target/release/pombo-correio-app`, and the `.deb`, `.rpm`
and `.AppImage` packages in `target/release/bundle/`.

### For real use, run the release build

**`npm run app` builds in debug mode, and cryptography in debug is tens of times
slower**: transfers drop to ~2–5 MB/s instead of ~90. One side in debug is enough
to slow both down, because the one encrypting slowly keeps the other waiting.

For real use, on **every** machine, from the repository root:

```sh
(cd ui && npm run app:build)
./target/release/pombo-correio-app
```

`npm run app` (dev) is for working on the interface, with live reload; a profile
in `Cargo.toml` optimises the cryptography dependencies even in debug to make it
bearable, but it never matches the release build.

### Publishing a version, so that apps update themselves

The key that signs the updates lives on the owner's machine, and its public half
is in `plugins.updater.pubkey` of `ui/src-tauri/tauri.conf.json` since
2026-12-24. Keep it in two places, as the paper root is: without it no installed
app can be updated again. It was made with this, and a new one is only of use
before the first version is out:

```sh
cd ui && npx tauri signer generate -w ~/pombo-updates.key
```

With no public half there, an app does not look for updates and shows nothing
about them.

For each version: raise `version` in `Cargo.toml` and in `tauri.conf.json`, run
the CI, sign what it built, and run the command that the script prints.

```sh
gh workflow run tests --ref main
gh run download RUN --pattern 'pombo-installer-*' --dir installers
python3 -I scripts/release.py installers --key ~/pombo-updates.key --notes "What changed"
```

If a new version does not open on Linux, the one it replaced is beside it, with
`.previous` at the end of its name.

### Why not `cargo build`

`cargo build -p pombo-correio-app` compiles and runs, but opens a window saying
**"Could not connect to localhost: Connection refused"**.

`cargo` knows nothing about the interface. It does not run the
`beforeBuildCommand` that produces `dist/`, does not embed those files in the
binary, and leaves `devUrl` pointing at the Vite development server, which is not
running. The Tauri CLI takes care of all three.

The symptom is misleading because **the rest of the app still works**: it listens,
is discovered on the network and receives files correctly. Only the window is
empty. A test that merely checks that the process does not crash will not catch
this: you have to confirm that the interface renders.

## Command line

This one is built with `cargo`:

```sh
cargo build --release -p pombo-correio

./target/release/pombo receive                              # wait for files
./target/release/pombo devices                         # list devices waiting
./target/release/pombo send photo.jpg "Laptop"            # send by name
./target/release/pombo send photo.jpg 100.64.0.5:53318    # outside the local network
./target/release/pombo identity                           # this device's name and safety number
```

The first send to a device sends nothing: it prints the destination's safety
number. Compare it with what that device shows and repeat with
`--confirm "<number>"`; from then on it is remembered.

The receiver refuses devices it has not accepted and prints their safety number.
Compare it with what that device shows and start it again with
`pombo receive --accept "<number>"` (it can be repeated); from then on it is
remembered. In the app both sides get a card with the number instead.

`send` exits with 0 if the file arrived, 1 if it failed, 2 if it was
cancelled, 3 if the destination still has to be confirmed and 4 if the
destination has not accepted this device yet.

### Family

```sh
./target/release/pombo family create                        # create a family, this device as administrator
./target/release/pombo family create --file root.pombo  # also save the root key, password-encrypted
./target/release/pombo family root                         # check a root key typed from paper
./target/release/pombo family root --file root.pombo --export new.pombo
./target/release/pombo family status                       # the family this device follows
./target/release/pombo family appoint                       # make this device an administrator (needs the root)
./target/release/pombo family remove NAME                 # request removing an administrator (48 h wait)
./target/release/pombo family remove NAME --root          # remove an administrator now, with the root
./target/release/pombo family cancel                     # cancel requests to remove this device
./target/release/pombo family revoke NAME                 # revoke a member, for good (name or start of fingerprint)
./target/release/pombo family validity 365                 # how long the list stays valid: 30, 90, 365 or never
./target/release/pombo family log                      # the family's log of actions
./target/release/pombo family repair                      # keep a copy of a damaged family.json and rewrite the valid part
./target/release/pombo family suspend NAME                # a lost device stops sending and receiving; any member may
./target/release/pombo family lift NAME                   # lift a suspension
./target/release/pombo family approve NAME                # an administrator approves whoever a member let in
./target/release/pombo family ask                         # ask for this device to administer, or to be the substitute
./target/release/pombo family promote NAME                # make a device that asked an administrator, in 48 h
./target/release/pombo family substitute NAME --days 7    # who leads if the administrators are gone; «none» for nobody
./target/release/pombo family take-over                   # on the substitute: the administrators are gone
./target/release/pombo family hand-over                   # to the substitute, at once; --root signs with the root
./target/release/pombo family leave                         # leave the family (family.json is kept beside, as family.json.left-…)
./target/release/pombo family enroll NAME --confirm "NUMBER"  # enrol a device and send it an invitation
./target/release/pombo receive --join "NUMBER"            # accept the invitation from the administrator with this number
```

**Joining a family.** On the new device, run `pombo receive --join` with the
administrator device's safety number (`pombo identity` there). On the
administrator device, run `pombo family enroll` with the new device's name
or address; without `--confirm` it shows the new device's number to compare
and changes nothing. The new device is added to the list only once it says
yes to the invitation; if it is already in a family, or does not answer,
nothing changes. The invitation is accepted only if it comes from the device
with that number, and it must also be signed by an administrator key that is
in office in the family, delivered by a member (by that key's own device,
when the list names it); the card (and the terminal) shows that
administrator's name, the start of the family's root and the date of the
list's latest action. An administrator that was removed but kept an old copy
of the list cannot be caught offline: an old date is the hint, and once in,
if no member recognises the device, «My family» in the Settings (and `pombo family
status`) says so and offers to leave (`pombo family leave`). A device whose
administrator key is in office cannot leave; it is removed with the root. One
whose key was removed leaves like any member. The app does the
same from Settings → My family («Enroll a device» on one side, the invitation
card on the other).

After every successful send, the two devices swap their family lists, so
changes (revocations, new members, validity) spread with use. The list travels
encrypted to the receiving device's key, like a transfer; an invitation too.
If the administrator never got the new device's "yes", the new device's next
swap completes the enrolment. The app and
`pombo receive` also swap with the members they see on the local network, 30 s
after starting, whenever their own list changes, and then every 10 minutes (only announcements that carry a
member's fingerprint, at most 16 per round, 30 s per round). Only members swap; a revoked device
gets nothing, and is told so. The list's validity restarts only when a
new action from the root or an administrator arrives; administrator devices
sign a small "presence" action once a week (when started, and before a swap),
so a family stays valid while an administrator device is used. `pombo family …`
can run while `pombo receive` or the app uses the same data folder: each one
merges the other's changes from disk before writing.

`pombo family create` shows the family's root key as 14 groups of 5 characters, to write down
on paper, then asks for two of them back before saving anything. The last
letters are Reed-Solomon parity: a smudged group, or up to six wrong letters in
a row, are put back when the code is typed in; more than that is refused, never
read as another key. The root key
is never stored on the device: whoever holds the paper (or the file and its
password) controls the family, so keep it away from the devices. Giving up at
the confirmation leaves no family behind.

The paper code and passwords are read from standard input, never from
arguments (they would stay in the shell history). On Unix the password is not
echoed; where echo cannot be turned off the program says so first. The
suggested password is six words from the EFF list; one of your own needs at
least 16 characters and is refused if it is easy to guess. Encrypted files are
never written over an existing file.

A family has 1 to 3 administrators. One administrator removing another is a
request: it takes effect on each device 48 hours after that device first saw
it, unless the administrator concerned cancels it, which they can do at any
time (even later, and then they are back). The root removes an administrator
at once and for good, which is the way to deal with a lost or stolen device.
The last administrator can never be removed. Revocations made by an
administrator always stand, even after that administrator is removed.

**When the administrator is not there.** Any member of 48 h or more suspends a
lost device, and with no administrator near lets a new one in, with limits
until an administrator approves it or 48 h pass. A device that wants to
administer asks first; an administrator then promotes it (48 h, and any
administrator can stop it) or names it the substitute. If every administrator
is gone the substitute asks to take over, and leads after the days chosen
unless one of them stops it. Which path fits which loss, and how to practise
it: [plan/loss-drill.md](plan/loss-drill.md).

Both sides need the same wire format version; otherwise the refusal tells you to
update the older app.

Use `-p pombo-correio`: without it, `--release` also builds the Tauri dependency
tree, which is huge and takes minutes.

### The relay (S8)

A device that is off can still be sent to: the file waits sealed at the
relay, and arrives when the device comes back. The relay listens on every
network of its computer (`--listen 127.0.0.1` keeps it there) on port 53912
(TCP), which the firewall has to let in from the home network. It shows its
address and its safety number, and serves only the families it admitted.

```sh
cargo build -p pombo-relay -p pombo-correio
target/debug/pombo-relay --dir /var/tmp/relay --port 53913   # shows its safety number
pombo receive --relay 127.0.0.1:53913 --relay-confirm "<the relay's number>"
pombo send big.bin "<the device's number>" --relay 127.0.0.1:53913 --relay-confirm "<the relay's number>"
```

`scripts/relay-builds.sh` makes one file for Linux x86-64 and one for ARM64 (a
Raspberry Pi with a 64-bit system), in `target/relay/`: copy the right one and
run it, there is nothing to install.

To lend the relay to another family, start it with their code too (`--family`
once for each family, each with a space of its own); they choose it in their
app like any other.

Away from home, the family finds the relay by itself: the relay leaves its
addresses in BitTorrent's public list, encrypted so that only the members read
them, every half hour and when they change. For that:

- the router has to forward TCP port 53912 to the relay's computer; if the port
  outside is another, say it with `--public 203.0.113.9:4000`;
- each device has to reach the relay once at home first, where it is given what
  it needs to read those addresses;
- `--not-announced` keeps the relay out of the list.

With a domain that points at the home, choose the relay by its name
(`relay.example.org:53912`): every device then finds it without having been
there first.

With no address of your own from the provider (CGNAT), or a slow upload, run
the same program on a rented server: it holds no key.

In a family, an admin chooses the relay once and the members learn it from the
list, with no `--relay` and no question:

```sh
pombo family status                                              # shows the code for the relay
pombo-relay --dir /var/tmp/relay --port 53913 --family "<the code>"
pombo family relay 127.0.0.1:53913 --confirm "<the relay's number>"
```

Outside a family, the relay's number is confirmed once per device, like another device's; after
that `--relay` alone is enough, and a relay that answers with another key is
refused.

The send tries the device directly first; when it does not answer, it leaves
the file at the relay and says «kept at the relay». It works only for a device
already confirmed on this one, named by its name or its safety number.

## Firewall

To receive, the device must let in port 53318 (TCP) and discovery (5353 UDP).
Without that it says it is listening but nobody can reach it. Open them to your
home network only (replace the range with yours).

```sh
# Linux with ufw
sudo ufw allow from 192.168.0.0/24 to any port 53318 proto tcp
sudo ufw allow from 192.168.0.0/24 to any port 5353 proto udp
```

```powershell
# Windows, in an administrator PowerShell, with the network marked as private
New-NetFirewallRule -DisplayName "Pombo-Correio" -Direction Inbound -Action Allow -Profile Private -Protocol TCP -LocalPort 53318
New-NetFirewallRule -DisplayName "Pombo-Correio (descoberta)" -Direction Inbound -Action Allow -Profile Private -Protocol UDP -LocalPort 5353
```

## Tests

```sh
scripts/test.sh             # everything that can be proven on this machine
scripts/test.sh --quick     # without real processes or the simulated network
scripts/test.sh --mutation  # slow; needs cargo-mutants
scripts/test.sh --fuzz 120  # needs cargo-fuzz and Rust nightly
```

| What | Where |
|---|---|
| Rust unit and integration tests, including failures halfway | `cargo test --workspace` |
| compatibility with what has already been written and sent | `net/tests/compatibility.rs` |
| properties that hold for any input | `core/tests/properties.rs` |
| interface logic | `cd ui && npm test` |
| real processes, `kill -9`, resuming | `scripts/processes.sh` (or `--remote HOST IP`) |
| `pombo family`: paper code, confirmation, encrypted file, invitation and list swap between two local processes | `scripts/family.sh` |
| hidden password, echo restored, Ctrl+C (in a pseudo-terminal) | `python3 -I scripts/terminal.py` |
| the app itself, including accepting an invitation from `pombo`, driven through WebDriver (Linux desktop; needs `tauri-driver` and `WebKitWebDriver`) | `python3 -I scripts/drive.py` |
| the app one step at a time, ending in proof (what is on screen, a screenshot); the features and how to reach them are in [plan/features.md](plan/features.md) | `python3 -I scripts/app.py start`, then `press`, `snapshot`, `screenshot FILE`, `stop` |
| what a person feels, in numbers (receiver ready, a small file by name and by address, MB/s, resend), compared with the previous run on this machine; `--app` adds the window's startup | `python3 -I scripts/metrics.py` |
| the TLA+ models in `plan/tla` (every order of the steps of cancelling); needs java and `tla2tools.jar` in `~/.local/share/tla2tools/` | `scripts/tla.sh` |
| delay, loss and silent cuts (Linux only, simulated) | `scripts/simulated-network.sh` |
| the power failing on the relay's computer, in an emulator (about 1 min, and 20 s for each cut) | `scripts/power-cut.sh` |
| deleting old builds and test leftovers | `scripts/clean.sh` (`--list` only shows them) |
| fuzzing of what arrives from the network | `net/fuzz/` |
| Linux x64 and ARM64, Windows, macOS, Android build | `.github/workflows/tests.yml`, run on demand: `gh workflow run tests` |

Between real devices (each script lists what it needs at the top):

| What | Script |
|---|---|
| from this computer to an Android device over Wi-Fi, with cuts and resuming | `scripts/android.sh` |
| the family's relay with the Android app, on an emulator or a device (clears the test app's data) | `scripts/android-relay.sh` |
| the relay on another computer, such as a Raspberry Pi, and finding it after it moves | `scripts/relay-remote.sh` |
| from an Android device to a computer, with geotagged photos and videos | `scripts/android-send.sh` |
| between Linux and Windows, both ways | `scripts/windows.sh` |

## Android

Built on Linux, with [mise](https://mise.jdx.dev) (for Java 17) and Python 3.

```sh
scripts/prepare-android.sh  # once, in a terminal: you accept Google's licences
scripts/apk.sh               # signed release APK for ARM64
scripts/apk.sh --test        # test variant, installable alongside the real one
~/Android/Sdk/platform-tools/adb install -r PATH.apk   # apk.sh prints the path
```

The icon of every system is drawn from `ui/src-tauri/icons/source` by
`scripts/icons.sh` (needs `rsvg-convert` and `magick`).

Without a signing key the APK cannot be installed. Create one once (`keytool`
comes with Java: `mise exec java@temurin-17 -- keytool …`):

```sh
mkdir -p ~/.config/pombo-correio
keytool -genkeypair -keystore ~/.config/pombo-correio/signing.jks \
  -alias pombo -keyalg RSA -keysize 4096 -validity 10000
```

and describe it in `~/.config/pombo-correio/signing.properties` (to keep it
elsewhere, set `POMBO_SIGNING`). The property names are fixed: `file` is the
keystore path, `password` its password and `alias` the key alias. (The older
`assinatura.properties`, with `ficheiro`, `senha` and `alcunha`, still works.)

```properties
file=/home/USER/.config/pombo-correio/signing.jks
password=THE_PASSWORD
alias=pombo
```

Both files stay **outside the repository**. **Keep a copy of both somewhere other
than this computer:** without them a new version cannot update the installed one,
and you have to uninstall (the identity and the received files are lost).

## Diagnostic metrics

Each transfer records what it did in `<data>/metrics/events.jsonl`, one JSON
line per event. It is there to diagnose problems between devices, which the
developer cannot observe otherwise.

The most useful event is `rececao_fim` (and the `rececao_amostra` samples every
second), with the **time spent in each phase**:

```
{"tipo":"rececao_fim","mb_por_s":99.4,"rede_ms":366,"decifra_ms":1146,"verifica_ms":197,"disco_ms":158,...}
```

How to read it: the phase that dominates is the bottleneck.

- High `disco_ms` (disk) on an ARM board → the SD card is the limit (switch to
  NVMe).
- High `rede_ms` (network) → the link, or the other side sending slowly.
- High `decifra_ms` (decryption) → CPU. It is expected to be the largest share; it
  is only a problem if the total is slow and the other phases are low.

To inspect it, on the receiving side:

```sh
tail -n 5 ~/.local/share/pt.pombo.correio/metrics/events.jsonl        # app
tail -n 5 ~/.local/share/pombo/metrics/events.jsonl                   # command line
```

## Where data is stored

| System | Path |
|---|---|
| Linux | `~/.local/share/pombo` (command line) · `~/.local/share/pt.pombo.correio` (app) |
| Windows | `%APPDATA%\pombo` · `%APPDATA%\pt.pombo.correio` |
| macOS | `~/.local/share/pombo` (command line) · `~/Library/Application Support/pt.pombo.correio` (app) |
| Android | `/data/data/pt.pombo.correio/` (private; only the test variant can be inspected, with `adb shell run-as`) |

On the command line, `--data FOLDER` picks another one.

Inside: `identity` (private keys, `0600` on Unix), `trusted.json` (devices
accepted to send here), `destinations.json` (destinations whose safety number was
confirmed), `family.json` (the family list, once the device belongs to one),
`admin-key` (this device's administrator key, if it created the family;
`0600`), `family-root` (the family root this device joined; a `family.json`
from another family is not followed) and `received/` (received files; on Android they move on to Downloads). If
`family.json` exists but cannot be read, the program says so at startup and
does not write over it. If only `family.json` disappears while the program
runs, the list it holds in memory is saved again; deleting both `family.json` and `family-root` is leaving the
family, without a copy beside (coming back takes a new invitation). A `conhecidos.json` left by an older version is no
longer used.

A folder from a version before the post-quantum signatures (S7d) starts over:
the old identity (`identity`, or `identidade` from before the rename to
English) is set aside with `.pre-s7d`, together with everything bound to it
(accepted devices, destinations, family, admin key), and a new identity is
made. The safety number changes, so the other devices have to be accepted
again and the family created again; the window says so. Received files stay
where they are. Each save of the identity keeps the previous file as
`identity.prev`; if `identity` is damaged, that copy is used and the program
says so, leaving the damaged file in place. If both are damaged, the program
stops instead of making a new identity. An older version cannot read the new identity, and the two
versions cannot send to each other: the older one is told to update.

Deleting `identity` creates a new device as far as the others are concerned, and
the safety number changes: it has to be accepted again before it can send, and
whoever sends to it has to confirm it again. The sender is warned that it
*changed* only if it kept the same name; under a new name it looks like any new
device.
