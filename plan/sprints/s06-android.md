---
status: closed
---

# S6: Android ✅ closed on 2026-12-01 (see «Closing S3, S5 and S6»)

Tested on a tablet with Android 16, ARM64, over USB (adb). (The names below
are the ones of the time; S7b put the code and the files in English.)

**Done and proven**
- [x] Builds for ARM64, installs and starts on the tablet.
- [x] The interface **renders** (checked through the DOM via the WebView's
      DevTools: `screencap` shows black because it does not capture the
      WebView's hardware layer, but the content is there, dark theme included).
- [x] The server listens on `0.0.0.0:53318`.
- [x] **Receives a file from the PC byte-exact** (hash confirmed), with
      per-phase metrics working. ~3.4 MB/s in debug (slow crypto, as on the
      desktop).

**A discovery that changes the design**
- **Some vendor versions of Android block incoming connections for apps
  under battery restriction.** Symptom: ping passes, a closed port gives RST,
  but the app's port *times out*: the SYN arrives and is dropped locally.
  Confirmed: taking the app out of the restriction
  (`dumpsys deviceidle whitelist +`) let the external connection through (200
  in 9 ms). **Consequence:** the *foreground service* is no longer only for
  "screen off": it is needed for the app to **accept connections at all**,
  reliably.

**Piece A: foreground service ✅ (a native service, not the plugin)**

Proven on the tablet: app in the background + screen off + **no** battery
exemption → receives a file byte-exact. `isForeground=true`, type
`specialUse`.

- **`tauri-plugin-background-service` was abandoned.** Its headless
  architecture requires the app to export JNI symbols
  (`Java_..._HeadlessBridge_startCore` etc.) that we do not have; without
  them it crashed in `onStartCommand` and `START_STICKY` restarted the process
  **without the activity**, so without the Rust server, which lives in
  `setup`. It was actively worse than having no service. A young-plugin risk
  the plan already foresaw.
- **Replaced by a native Kotlin service** (`RecetorService.kt`, ~70 lines):
  it calls `startForeground()` directly, `START_NOT_STICKY` (a restart without
  the activity would have no server; an FGS is rarely killed, and if it is the
  person reopens), `stopWithTask` (stops when the app is swiped away). Started
  by `MainActivity`. The Rust server stays in `setup`.

**Piece B: MulticastLock ✅ (in the same service)**

Acquired in `RecetorService`'s `onCreate`, released in `onDestroy`. Proven:
the PC started discovering the tablet by mDNS (`device — <address on the local
network>`), which did not show before.

**Piece C: sending from Android ✅ validated by the user**

`tauri-plugin-android-fs` v29 gives `open_file_readable(uri) -> std::fs::File`
and `get_name(uri)`. Implemented:
- A `Fonte` (source) abstraction in `rede` (`FonteCaminho` for desktop/CLI;
  `FonteAndroid` in the app), without breaking the callers: `enviar(&Path)` is
  a wrapper over `enviar_fonte(&dyn Fonte)`. 23 `rede` tests green.
- An `enviar_android` command: opens the SAF picker in `spawn_blocking`,
  resolves the URI into a `std::fs::File`, and sends. The frontend calls it
  when the user agent is Android; on the desktop it keeps the dialog by path.
- Builds (desktop and Android), installs, and **receiving did not regress**
  (same hash).
- **Picker validated**: the user tapped "Send file" on the tablet, chose, and
  the file arrived. It was later confirmed over adb that the earlier suspicion
  was right: SAF needs a real gesture; invoking it through DevTools opens
  nothing, and an `input tap` only works with the app in the foreground (with
  it in the background the tap lands on the home screen).

**Piece C.1: the 3 seconds before the picker ✅**

The user reported sending as "very slow", but while opening the picker, not
transferring. Measured on the tablet's clock, with their tap and then with a
synthetic `input tap`:

| | user's tap | synthetic tap |
|---|---|---|
| tap → OPEN_DOCUMENT `Intent` | 3.149 s | 3.064 s |
| `Intent` → picker drawn | 0.528 s (cold) | 0.104 s (warm) |

That is: **Android did its part in ~100 ms; the 3 seconds were ours.** The
cause was `enviar_android` calling `descoberta::resolver()` before opening the
picker, and the resolver waiting the whole mDNS window, a fixed
`from_secs(3)`, not ending early when it found something. It matches to the
millisecond.

The absurd part was that the search was unnecessary: the list already has the
address and even shows it on the card. The interface passed only `v.nome` and
Rust threw the address away to rediscover it. **The same happened on the
desktop** (`enviar_ficheiro`), where it went unnoticed because the picker
opens first and the 3 s were hidden inside "sending".

Fix: `descoberta::resolver_com_dica(hint, name, fingerprint, ...)`:
1. Confirms with a short request to `/identidade` who is at the hint's
   address.
2. It fits → returns at once (milliseconds).
3. It does not → only then pays for the search by name.

Confirming the fingerprint **is not decoration**: once addresses are kept,
an IP may have changed hands since the list was made, and delivering the file
to the wrong device is far worse than being slow. It is still not
authentication (the envelope authenticates): it only detects that the address
went stale. The connection timeout is short on purpose: a silent IP would only
give up after minutes, much worse than the search avoided.

Proven on loopback, with deliberate sabotage confirming each test catches its
regression (`rede/tests/dica_de_endereco.rs`). The fallback path (the mDNS
search when the hint does not fit) is **not** proven in a test, because it
depends on multicast; it only counts as validated between real machines.

**Piece D: sharing from another app to Pombo-Correio ✅**

The reverse path of C: instead of opening the picker inside the app, the
Gallery (or Files, or WhatsApp) offers "Pombo-Correio" in the share sheet.

*Design: what each side observes, and when*

Android hands over the files as `content://` URIs in an `Intent`, and the
read permission lasts **while the activity that received it lives**. It cannot
be persisted (`takePersistableUriPermission` only works for `OPEN_DOCUMENT`),
so the URI cannot be kept for another session. That decides the whole design.

1. **Kotlin** (`MainActivity`) catches the intent (in `onCreate` if the app
   was closed, in `onNewIntent` if it was already open,
   `launchMode="singleTask"`) and writes the URIs, one per line, to
   `<data>/partilha-pendente`. The same trick as `nome-dispositivo`: no new
   JNI bridge, just a file.
2. **Rust** (`partilha_pendente`) reads **and deletes** the file, and resolves
   each URI's readable name through the plugin.
3. **The interface** keeps the list in memory, shows "sharing: N files" and
   swaps each device's button: instead of opening the picker, it sends these.
4. **Rust** (`enviar_partilhados`) sends them **one by one**, each its own
   transfer with its own identifier and cancel button.

*Where the interface asks again:* on mounting (cold start) and on
`visibilitychange` (the app was in the background and the share brought it to
the front; `onNewIntent` runs before `onResume`, so the file is already
there).

*Pre-mortem: the process dies between the share and choosing the
destination:* the URI in memory is lost and the file on disk would describe a
permission that no longer exists. So **each intent rewrites the file, and an
intent that is not a share deletes it**: the file never describes anything but
the current intent. Without this rule, a share never consumed would come back
in a later session and fail with an incomprehensible permission error. That is
what `partilha_pendente_consome_uma_vez` protects.

*Cancelling one of three does not affect the others:* each file carries its
own cancellation signal, created inside the loop.

*Proven on the tablet, with the real share sheet*

Driven through the system's **Files** app (`uiautomator`), not by a made-up
intent; the distinction matters, see below:

| | result |
|---|---|
| Android lists "Pombo-Correio" when sharing | ✅ (`SEND` and `SEND_MULTIPLE`) |
| One file: the right name in the app, and it reaches the PC | ✅ `prova-partilha.bin`, same SHA-256 |
| Two files at once | ✅ 3 MB + 500 kB, both with the same SHA-256 |

**An intent made up by `adb` is not a test.** The first attempt was
`am start -a SEND --grant-read-uri-permission`, and it failed with "could not
open the file", but for no reason of ours: `dumpsys activity permissions`
showed no grant for the app, because the `shell` cannot grant a MediaStore URI
to third parties. The symptom (the name showing as "file", and then opening
failing) was indistinguishable from a real bug, and would have sent us to fix
code that was right. With the real share, the grant shows in `dumpsys` and
everything works the first time.

**A second trap, of the same kind:** an `input tap` hit a forgotten "Open
with" box on top of the app: `uiautomator` showed the app and the tap went
elsewhere. This path does **not** need a real gesture (unlike piece C's SAF
picker, which does), so the button is now pressed through the DOM via
DevTools, which is deterministic.

#### Design of what was missing (send and receive equally important)

Plugins checked to exist and be current: `tauri-plugin-android-fs` v8.1.0
(`content://` URIs) and `tauri-plugin-background-service` (foreground
service). The `MulticastLock` stays as native Kotlin code: no plugin covers
it.

**Piece A: foreground service (the foundation)**

Why: without it, some Android versions block incoming connections (this
phase's discovery) and the app does not receive with the screen off.

- Plugin `tauri-plugin-background-service`: a persistent notification,
  `START_STICKY` (the OS tries to restart under memory pressure),
  `service_label` (the notification's text), `foreground_service_type`.
- **Decision to close: `foreground_service_type`:** `dataSync` fits the
  semantics but Android 15 limits it to ~6 h/day, which cuts off a device meant
  to be always available; `specialUse` is flexible (it only needs a
  justification, and we do not distribute through the Play Store).
  **Recommendation: `specialUse`.**
- Lifecycle: starts when the app opens, or by a "receive in the background"
  switch in Settings. The axum server and mDNS run in the app process, which
  the service keeps alive. Stops: an action in the notification / the switch.
- **Decision to close: on by default?** On a tablet always plugged in, yes.
  On a phone, the user may want it off. Proposal: a switch in Settings, on by
  default.
- *What each side observes:* service running → the sender connects and it
  works. No service → the sender times out → "the destination is not
  available, open Pombo-Correio on it" (an existing message).
- *Pre-mortem (process killed by the OS halfway through receiving):* the
  connection drops, the sender shows "the connection ended", the partial file
  stays on disk → resumption saves it; `START_STICKY` tries to bring the
  service back.

**Piece B: mDNS `MulticastLock` (coupled to A)**

Why: without the lock, Android filters multicast: the tablet does not receive
queries or answers, so it sees nobody and does not answer whoever looks for
it.

- Kotlin code, inside A's service (where there is already Android context):
  ```kotlin
  val lock = (getSystemService(WIFI_SERVICE) as WifiManager)
      .createMulticastLock("pombo")
  lock.setReferenceCounted(false); lock.acquire()
  ```
  (`release()` on stopping.)
- No bridge to Rust: acquired in the service's `onCreate`, released in
  `onDestroy`. Coupled to A's lifecycle for that reason.
- *Fallback:* if it fails, the direct IP still works (the resolver accepts a
  literal address). Discovery is a convenience, not a requirement.

**Piece C: sending from Android (a `content://` URI)**

The picker returns a `content://`, and sending opens by path.
`tauri-plugin-android-fs` resolves it: `open_file(uri, Read)` returns a
**real `std::fs::File`** and `get_name()` gives the name: much simpler than
copying to the cache or bridging Java streams.

- *Challenge:* sending reads the source **twice**: once for the manifest
  (hash of everything), again for streaming (with `seek` for resumption). A
  `content://` is not a path, but the plugin's `std::fs::File` is *seekable*
  and can be reopened.
- *Design:* a source abstraction in `rede`, to keep what is Android-specific
  at the edge and sending agnostic:
  - `name()`, `size()`, and opening a fresh reader at `offset`
    (`Read + Seek`).
  - A path source: desktop/CLI, as today.
  - An Android source: keeps the URI; reopens through the plugin. Resolving
    the URI happens in the **Tauri command layer** (where the
    `AppHandle`/plugin exists), not inside `rede`.
- *Resuming an Android send:* the `std::fs::File` is seekable → it works.
  Risk: if some URI is not seekable, fall back to reading and discarding up to
  the offset (to note).
- *Name:* `get_name()`; sanitizing on the receiver already exists.

**Piece D: share sheet (after C)**

An `ACTION_SEND`/`SEND_MULTIPLE` `intent-filter` in the manifest → another
app "shares to Pombo-Correio". The content arrives as `content://`, the same
handling as C. Lower priority.

**Order**

1. **A + B** together: the foundation; it receives reliably and makes
   discovery possible.
2. **C**: sending from Android.
3. **D**: share sheet.

**Risks**

- Young plugins: before integrating each, a short *spike* validating that it
  behaves; the fallback is hand-written Kotlin (a native service), more work.
- Battery: the persistent service costs. Mitigated by the switch and by the
  target being a plugged-in tablet.
- All the Android code stays behind `#[cfg(target_os = "android")]`: the
  desktop and the CLI do not change.
