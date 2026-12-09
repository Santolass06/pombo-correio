---
status: closed
---

# S5: interface and desktop ✅ closed on 2026-12-01 (see «Closing S3, S5 and S6»)

A graphical application working on Linux. It receives and sends, with live
progress. (The names below are the ones of the time; S7b renamed `rede/` to
`net/`.)

`ui/src/App.svelte` · `ui/src/lib/api.ts` · `ui/src/app.css` ·
`ui/src-tauri/src/lib.rs` · `rede/` (extracted from `cli/`)

**Done**
- [x] `rede/` extracted from `cli/`, talking through events instead of
      printing.
- [x] Tauri v2 + Svelte 5, with the design converted.
- [x] Device list, sending, progress, safety number.
- [x] Light and dark theme, with a button that beats the system preference.
- [x] **Bytes never go through the IPC**: only names, sizes and counts.
- [x] Checked: 40 MB from the CLI to the application, byte for byte
      identical.
- [x] **Runs on Windows** (2026-11-30, before the five fixes).

**Structure the interface forced into being**

The transfer logic lived in `cli/`, and the interface needed exactly the same.
I postponed the split in S3 on purpose (back then the CLI was the only
consumer) and did it now, that it no longer is:

```
core/  protocol, identity, encryption, chunks   (will also go to wasm)
rede/  discovery, sending, receiving            (does not write to the terminal)
cli/   terminal                                  ┐ the two only differ
ui/    Tauri + Svelte                             ┘ in what they do with the events
```

The network layer talks through an `Evento` handed to a closure. The CLI
prints them, the interface draws them. The 57 tests passed without changes,
which was the point: the refactoring changed where the code lives, not what it
does.

**Difficulties and details**

- **The design came packed.** The 468 KB file was a loader that unpacked the
  page at run time; the real HTML was in a JSON string inside it. Extracted to
  `design/interface.html`.
- **The design only had a dark theme**, although I had asked for both. The
  light one was added with the same token names, so no component needs to
  know which theme it is in. The button uses `data-theme`, which has to win in
  both directions and not only when it matches the system preference.
- **The spacing scale came from a presentation grid**: values like 2.8 px and
  8.4 px, which the browser rounds inconsistently between elements. They became
  integers.
- **Safe areas from now on.** On the iPhone the application runs installed on
  the home screen, with no browser bar protecting the content; without
  `env(safe-area-*)` the header sits under the notch and the buttons under the
  gesture bar. It costs two lines now and avoids redoing the layout in S9.
- **The server starts with the application.** Having the window open is what
  being available to receive means; asking for something to be turned on
  separately would be the first thing someone forgets.
- **`Identity` is not cloneable on purpose**, so secret material does not
  spread by carelessness. The copy for the background tasks is explicit and in
  a single place.
- **`app.emit` requires `Clone`** on the event type: Tauri can have several
  windows receiving the same event.
- **The workspace's `--release` now dragged in the Tauri tree**, which is
  huge. For the CLI, `cargo build --release -p pombo-correio` is used.
- **The application is not built with `cargo`.** A `cargo build -p
  pombo-correio-app` produces a binary that opens with *"Could not connect to
  localhost: Connection refused"*: `cargo` does not run the
  `beforeBuildCommand` that generates `dist/`, does not embed those files, and
  leaves `devUrl` pointing at Vite. It is built with `npm run app:build`. See
  `RUNNING.md`.
- **The symptom misleads, and it misled me.** With the interface failing,
  *the rest works anyway*: the application listens, is discovered by mDNS and
  receives files correctly. My first test confirmed the process did not crash
  and that a 40 MB transfer arrived whole, and I called S5 checked. I had never
  confirmed the window drew anything. **Checking a graphical application
  requires proving the interface loaded**, not just that the process survived.
  The proof used: the `identidade` command is only invoked by the frontend, so
  an `eprintln` inside it tells the two cases apart without ambiguity. (Today
  `scripts/drive.py` waits for the tabs.)

**Screens in the design still without support in the core:** history, QR
pairing, trusted devices, link deadlines, simple mode. They were left out
instead of showing without a function: history and QR come when there is
somewhere to keep them, links in S9.
