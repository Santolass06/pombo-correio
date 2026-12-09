---
status: closed
---

# Core fixes before the vectors (design, 2026-12-03, branch `nucleo`)

Part of [S7](CONTEXT.md). (The names below are the ones of the time.)

The `core` findings that touch what is written down or the encryption: they
are handled before the vectors are fixed. CORE-11 (`verify_strict`) is already
done; a regression test with a weak key stays.

**Identity with a checksum (CORE-5).** A flipped bit in the keys, or any 64
bytes, read as another identity, without a warning. New format: `"POMBO-ID"` ‖
version (1 byte, `2`) ‖ 32 bytes Ed25519 ‖ 32 bytes X25519 ‖ name ‖ a 32-byte
checksum (BLAKE3 in derivation mode, `"pombo-identidade-v2"`, over everything
before it).
- *Reading:* with the marker, it checks the length and the checksum; if they
  do not match, it is an error («damaged identity») and **it is never written
  over**: loading or creating already returns the error instead of generating
  another, and the app and the terminal show it. Without the marker, it is the
  earlier format (64 bytes and the name): it is read, and loading rewrites it in
  the new format, under the lock.
- *What is observed:* nothing. The same identity, the same number. A damaged
  identity stops the start-up with the error, instead of becoming another
  device.
- *Failures:* the rewrite is the usual atomic write (beside it, then
  `rename`). If it fails halfway, the old one stays, which reads again.
- The checksum catches accidental damage. It does not stop whoever can write
  the file: they can also replace it whole. The anchor is still the number.
- An old file that happens to start with the marker: 1 in 2⁶⁴. Accepted.

**The envelope refuses low-order keys (CORE-7).** With a low-order X25519
key at the destination, the shared secret is zero and anyone opens the
envelope. Sealing the envelope now returns `Result` and refuses a
Diffie-Hellman that does not contribute (`was_contributory`); opening refuses
the same coming from the ephemeral; the shared key too.
- *What each side observes:* whoever sends to such an identity gets «the
  destination's encryption key does not serve» before sending the offer.
  Whoever receives a low-order ephemeral answers as to an envelope that does not
  open (the refusal that already exists).
- *Pre-mortem:* it does not change the wire. A normal key never gives a
  non-contributory secret, and the vectors still open.
- The root fix is pinning the key (confirmed destination, S7); this is defence
  in depth, and it still holds with S7c's hybrid envelope.

**A chunk limit in the core (CORE-9).** A maximum of `1 << 17` chunks
(128 GiB with 1 MiB chunks), in `core`:
- Manifest validation refuses more than that. Reading from a reader stops on
  passing the limit, without reading the rest.
- The sender checks the file's size before reading it: «larger than 128 GiB:
  not sent».
- Hashing the file runs off the executor (`spawn_blocking`), with a reader
  that checks for cancellation: cancelling during hashing stops it.
- A test in `rede` proves an offer with the maximum fits in the offer limit
  (64 MiB). It is what keeps the two limits aligned.
- *What each side observes:* up to 128 GiB, nothing changes. Above, the
  sender knows at once, and the receiver refuses the manifest as bad, before
  allocating the tree.

**Secrets wiped from memory (CORE-10).**
- `TransferKey` is wiped on drop (`ZeroizeOnDrop`) and stops being `Clone`.
- `chacha20poly1305` with the `zeroize` feature, which already comes with it
  (not a new dependency).
- The shared secret, the wrapping key and the envelope's plaintext stay in
  `Zeroizing`.
- `Identity` becomes `Clone` (its keys already wipe themselves): copies stop
  going through `secret_bytes`, which stays only for writing and returns
  `Zeroizing`.
- The chunks' decrypted content is not wiped: it goes to disk anyway.

**Vectors (CORE-12).** The current ones have a single chunk. Added, with
deterministic content (no large files in the repository):
- the manifests of an empty file, of exactly 2 MiB and of 2 MiB + 7 bytes;
- the last sealed chunk of that one (index 2, 7 bytes);
- `identidade-v2` beside `identidade`: both must open, with the same number.

The generator now writes each missing file, instead of giving up because the
folder exists. The test checks that the acceptance's session is the start of
the offer's signature.

**How it ended (2026-12-03, branch `nucleo`).** Checked on loopback, on one
machine. It does not change the wire, so there is nothing to validate between
machines beyond what the end of S7 already validates.
- `core::identity`: a format with a marker, version and checksum. The earlier
  one reads, and loading rewrites it (also proven with the binary: the same
  number, and the file became `POMBO-ID`). A damaged identity is an error and
  is not replaced. `Identity: Clone`; `secret_bytes` only for writing, in
  `Zeroizing` (the app's copy helper and the terminal's became `clone`). The
  shared key returns `Result` and refuses a low-order key.
- `core::crypto`: sealing returns `Result` and refuses a low-order
  destination; opening refuses a low-order ephemeral. `TransferKey` is wiped on
  drop and is not copied (with a hand-written `Drop`: deriving would bring a new
  dependency). `chacha20poly1305` with `zeroize`.
- `core::chunk`: the chunk maximum and the size check; validation and reading
  respect it.
- `rede::enviar`: checks the size before reading; hashing runs in
  `spawn_blocking`, with a reader that stops on cancelling (and the send ends as
  cancelled, without an offer).
- `rede::protocolo`: a test that the offer with the maximum and a 255-byte
  name fits in 64 MiB.
- Vectors: `identidade-v2`; the empty, 2 MiB and 2 MiB + 7 manifests; the
  latter's last sealed chunk. The generator writes each missing file and
  recovers the offer's key already written (it opens it with the receiver's
  test key).
- Mutations: removing each fix makes its test fail.
