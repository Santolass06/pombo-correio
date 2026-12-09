---
status: closed
---

# S2: encryption and identity on disk ✅

Chunk sealing, an envelope for the recipient, a persisted identity. 35 tests
in total. (The names below are the ones of the time.)

`core/src/crypto.rs` · `core/src/identity.rs`

**Done**
- A random key per transfer, with bytes from the system CSPRNG.
- Chunk sealing with XChaCha20-Poly1305, a random nonce per chunk and the
  index as associated data.
- An envelope with an ephemeral pair, in the manner of `age`.
- The identity saved on disk at `0600`, with `load_or_create`.

**Difficulties and details**

- **An ephemeral pair instead of static-static DH.** The sender generates a
  new pair for each envelope and destroys it afterwards. It is `age`'s design.
  **Correction of 2026-12-01:** this does *not* give forward secrecy against
  theft of the recipient, as was said here: their static key reopens any stored
  envelope. What it protects is the sender's side. Before the relay (S8), which
  stores envelopes, decide whether a key per transfer or deleting after
  delivery is needed.
- **A random nonce per chunk, not a counter.** It is the decision that
  interacts most with resumption. A counter would force persisting its state
  between sessions, and resuming a transfer days later with the wrong counter
  would repeat a nonce, a catastrophic failure in an AEAD. XChaCha20's 192-bit
  nonce makes the random choice safe and removes the state entirely. That is
  why it is XChaCha20 and not plain ChaCha20.
- **The chunk index goes in as associated data**, authenticated without being
  encrypted. It is what stops already sealed chunks from swapping positions
  without being able to open them. Test: `indice_errado_nao_abre`.
- **Permissions are set on creation, not afterwards.**
  `OpenOptions::mode(0o600)` instead of writing and then `chmod`: the second
  order would leave a window in which the secret material was readable by
  everyone. Test: `ficheiro_de_identidade_fica_0600`.
- **The identity's format on disk:** 32 bytes of signing, 32 of encryption,
  and the name after it, raw. No serializer and no header: two fixed fields
  and a rest. There is a test with accents, because device names have them.
- **The `chacha20poly1305` 0.11 API changed.** `generate_nonce` and
  `XNonce::from_slice` stopped existing, and `rand` 0.10 took `OsRng` out of
  `rand::rngs`. Solved by calling `getrandom::fill` directly: it is the system
  CSPRNG with no layers in between, and the coupling between the `rand` and
  `aead` versions goes away.
