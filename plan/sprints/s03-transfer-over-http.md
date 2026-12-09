---
status: closed
---

# S3: transfer over HTTP ✅ closed on 2026-12-01 (see «Closing S3, S5 and S6»)

(The names below are the ones of the time; S7b put the code, the protocol and
the commands in English.)

`cli/src/protocolo.rs` · `cli/src/receber.rs` · `cli/src/enviar.rs` ·
`cli/src/progresso.rs` · `cli/src/main.rs` · `cli/tests/e2e.rs`

**Done**
- [x] An `axum` server on the receiving side: `/identidade`,
      `/transferencia`, `/transferencia/{id}/blocos`.
- [x] CLI: `pombo receber`, `pombo enviar <file> <destination>`,
      `pombo identidade`.
- [x] Resumption, with the transfer's identifier being the Merkle root.
- [x] An integration test with two processes and a socket.
- [x] Live progress on both sides: percentage, chunks and throughput.
- [x] **Validated on a real network, x86-64 → ARM64.**

**Matrix validated on real machines** (before the 2026-11-30 check; the
current state of each pair is in «Phase D», in [the audit](../audit-2026-12-01.md))

| | Linux x86-64 | Linux ARM64 | Windows |
|---|---|---|---|
| sends | ✅ | ✅ | ✅ |
| receives | ✅ | ✅ | ✅ |
| resumes | ✅ | ✅ | ✅ |

Also: LAN, Tailscale, two sends at the same time, killing each side halfway,
and names with spaces and with characters Windows refuses.

**Measured**
- Localhost: 400 MB at ~127 MB/s.
- LAN, x86-64 → ARM64: `1GB.txt` cut and resumed at chunk 321 of 1024.
- LAN, Windows → PC: 164 MB at 112.9 MB/s.
- Killing the receiver halfway: 160 of 1145 chunks preserved, resumed,
  identical.
- The 48 tests pass on ARM64 and on Windows without changes. The precaution of
  using `to_le_bytes` explicitly everywhere paid off: nothing to fix between
  architectures.

**Two things that only showed outside Linux**

- **Windows did not even start.** The data folder looked for `HOME` or
  `XDG_DATA_HOME`, which Windows does not set. It moved to `%APPDATA%`, and the
  device name to `%COMPUTERNAME%` instead of `/etc/hostname`; otherwise every
  Windows machine would show as "device" in the list, which is what makes the
  list useless.
- **Names with `:` do not save on Windows.** Timestamps like
  `2026-06-22 23:04:58.mkv` come out like that from screen recorders on Linux
  and Android. Without handling, the transfer ran to the end, checked every
  chunk, and failed only at the final `rename`. Trailing dots and spaces, which
  Windows removes silently, and MS-DOS device names are handled too. Applied
  only on Windows (on Unix these characters are legitimate) but built
  everywhere, so the logic has tests where it is most convenient to run them.

**Open:** on Windows the identity gets the folder's default permissions,
because the `0600` is `#[cfg(unix)]`. `%APPDATA%` is already per user, but it
is not the same guarantee.

**Progress: where it is counted, and why it matters**

On the sender the step comes **after** the `yield`. The stream is lazy, so
execution only resumes when the previous chunk really left over the
connection. Counting before the `yield` would show the pace at which the disk
is read: nice, false numbers, which would hide exactly the problem progress is
there to catch.

Outside a terminal nothing is drawn. The `\r` only makes sense on a screen; in
a log file it would fill everything with garbage, and the integration test
reads this output line by line.

**Departures from the plan, and why**

- **Push instead of pulling with `Range`.** The plan had the receiver pulling
  with `Range` requests. It ended the other way round: only the receiver has a
  server, and the sender pushes in a single `PUT` with the body streamed.
  Resuming uses a `?de=N` parameter instead of a `Range` header. The reason is
  that pushing is needed anyway (on the relay path the sender also pushes),
  while pulling is only needed from the relay for the receiver. Doing first the
  half that serves both cases avoids writing two servers. The `GET` with
  `Range` comes in S8, for the relay's way down. The principle that mattered
  stays: **a single request, with the body streamed**, instead of one request
  per chunk.
- **No TLS in this phase.** The content already goes sealed end to end since
  S2, Tailscale already encrypts with WireGuard, and the local network is
  trusted. TLS here would only add certificate management without closing any
  real hole. It comes in S8, where the relay is exposed to the internet and
  there is a real certificate.
- **The manifest now goes sealed.** A direct consequence of doing without
  TLS: otherwise the file's name would travel in the clear even with the chunks
  encrypted, and the name usually says more about the content than the bytes
  themselves. The envelope stays in the clear, because it is the wrapped key
  and only the recipient opens it.

**Difficulties and details**

- **The file's name is reduced to its last component.** It comes from another
  machine, and a `..` or a leading slash would write outside the destination
  folder.
- **The signature is checked before opening anything.** The offer carries an
  Ed25519 signature over the sealed manifest; without validating it first, the
  server would be decrypting anyone's material.
- **The stream does not arrive aligned with the chunks.** The pieces coming
  out of the HTTP body have arbitrary sizes and do not match the sealed chunks'
  boundaries. The receiver accumulates until it has a whole chunk before trying
  to open it: the same problem as the short `read`, in another layer.
- **Resumption is keyed by the Merkle root**, not by the name. Two attempts
  at the same file find the half-done work even if the name changes, and
  different files with the same name do not mix.
- **Complete chunks are counted from the partial file's size**
  (`size / chunk_size`), with no separate state file. It is only correct
  because chunks are written in order and all have a fixed size except the
  last.
- **`plain_len` at the exact multiple.** With a file whose size is an exact
  multiple of the chunk, `size % chunk_size` gives zero but the last chunk is
  full, not empty. Test: `multiplo_exato_do_bloco_nao_da_ultimo_vazio`.
- **A test closing the stdout pipe.** The first version of the test read the
  receiver's output until it found the port and dropped the reader. The
  receiver's next `println!` got EPIPE and the process died halfway through the
  transfer. The test now drains the output in a thread.
- **`try_stream!` does not take type annotations** and `reqwest`'s
  `wrap_stream` is too generic to infer them. Solved with a typed identity
  function.
