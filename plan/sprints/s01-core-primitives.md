---
status: closed
---

# S1: core primitives ✅

Identity and content addressing. 18 tests. (The names below are the ones of
the time; S7b put the code in English.)

`core/src/identity.rs` · `core/src/chunk.rs` · `core/src/error.rs`

**Done**
- Ed25519 + X25519, with serialization to persist.
- A fingerprint derived from **both** keys.
- A safety number in 6 groups of 5 digits, Signal style.
- Shared key derivation with context separation.
- 1 MiB chunks, BLAKE3 Merkle, a manifest with validation and per-chunk
  verification.

**Difficulties and details**

- **A short `read()` is not end of file.** A `Read` can return fewer bytes
  than asked without having finished; it always happens with sockets. The
  naive version would cut irregular chunks and the manifest would not
  reproduce between sender and receiver. The reader fills the buffer to the
  limit before closing a chunk. Locked by the test
  `leitura_fragmentada_nao_altera_o_manifesto`, with an artificially slow
  reader.
- **The chunk index goes into the hash.** Without it, chunks with equal
  content are interchangeable and the file can be reordered keeping every hash
  valid. Test: `bloco_certo_no_indice_errado_e_recusado`.
- **On odd levels the last node goes up unchanged, not duplicated.**
  Duplicating is what Bitcoin does and drags in the CVE-2012-2459 ambiguity, in
  which two different lists produce the same root. Test:
  `merkle_distingue_listas_de_comprimento_impar`.
- **Leaves and internal nodes use distinct derivation keys**
  (`pombo-chunk-v1` vs `pombo-node-v1`), against second preimages.
- **The fingerprint covers the encryption key.** If it covered only the
  signing one, the encryption key could be swapped without the fingerprint
  changing, and checking it out loud would stop protecting against
  substitution. Test: `fingerprint_cobre_a_chave_de_cifra`.
- **Context:** `rustup` was installed without a default toolchain. Solved
  with `rustup default stable` (1.97.1).
- **Context:** the first `git init` was made in the parent folder of several
  projects. Undone and redone inside `pombo-correio/`. Nothing was lost: there
  were no commits.
