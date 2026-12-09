---
status: closed
---

# Root on paper and in a file (design, 2026-12-03, branch `raiz`)

Part of [S7](CONTEXT.md). (The names below are the ones of the time.)

*Paper code.* The root key's 32 bytes in Crockford base32 (without I, L, O or
U; when reading, `I`/`L` count as 1 and `O` as 0, upper or lower case, spaces
and hyphens ignored): 52 letters, in 13 groups of 4, each with a fifth check
letter (BLAKE3 of the group's number and its 4 letters). A 14th group, of 5
letters, checks the whole key. That is 14 numbered groups of 5. A letter
swapped in a group is caught with 31 chances in 32 and the group it is in is
named; the final group catches the rest. The definitive proof is another: the
public key that comes out of the code must be the root of the family the device
follows.

*Encrypted file.* JSON with the format (`pombo-raiz-v1`), the root's public
key (to know which family it is without the password), the Argon2id
parameters (64 MiB, 3 passes, 1 lane), the salt (16 bytes), the nonce (24) and
the key encrypted with XChaCha20-Poly1305. The header goes in as associated
data: changing the parameters or the public key breaks decryption. On reading,
more than 4 times what is written is refused (memory above 256 MiB, work
(memory × passes) above 768 MiB·passes, or more than 4 lanes), so a hostile
file does not lock up the device. It is written `0600`, never over a file that
already exists.

*Password.* The suggested one is 6 words from the EFF long list (7776 words,
about 77 bits), separated by hyphens. One chosen by hand must have at least 16
characters and an estimate of at least 60 bits: words from the list count 12.9
bits each; the rest counts by the character set used, with repetitions
discounted. It is a rough estimate, which stops the obvious weak ones, not a
meter.

*Creating the family* (`pombo familia criar`, only without a family):
generates the root and this device's admin key; the root appoints it, and it
enrolls this device. Shows the code and asks for two random groups; only after
both match does it write the admin key (`administracao`, `0600`) and the list
(`familia.json`). With `--ficheiro`, it also writes the encrypted file. The
root is not written in the clear anywhere and is wiped from memory on exit.

*Using the root* (`pombo familia raiz`): reads the code (from the input,
never as an argument: it would stay in the shell history) or the file, checks
it is the root of this device's family and, with `--exportar`, writes it to
another encrypted file (from paper to a file, or changing the password).
Appointing and removing admins with it is the next branch's.

*Failures:*
- giving up before confirming: nothing is written and the root is lost: there
  is no family, start again;
- a group badly copied or typed: it says which; the final group catches the
  rest;
- a wrong password or a damaged file: the same message (the cipher does not
  tell them apart), and nothing changes;
- the code or the file are of another family: it says so, and nothing
  changes;
- the program dies after writing the admin key and before the list: a key
  without a family remains, harmless; creating again writes over it;
- the terminal shows the typed password where echo cannot be turned off
  (Windows): it says so before asking;
- Ctrl+C halfway through the password: echo comes back, it exits with 130 and
  nothing is written.

*Left out:* the app's screens (panel branch); securely wiping all memory
(CORE-10).

**Review of `raiz` (2026-12-03), fixed on the `administradores` branch.** No
cryptographic blocker. Fixed:
- *Z1:* a `familia.json` of a family other than this device's admin key's is
  not followed, and the app says so (it does not switch family silently). Full
  pinning of the root stays for enrollment.
- *Z2:* creating sees the `familia.json` problem before showing the code, and
  the encrypted file is only written after the family exists.
- *Z3:* writing a new file writes beside it, syncs and publishes without
  overwriting (a hard link; on a FAT USB stick, a rename), and syncs the folder.
  A process killed halfway no longer leaves the empty backup with the final name
  (proven with `ulimit -f 0` in `familia.sh`; the earlier code left it).
- *Z4:* on reading, at most 4 times the memory and work of what is written
  (256 MiB), the ciphertext with the right length and the file up to 64 KiB,
  all before Argon2; running out of memory has its own message; only regular
  files (a FIFO does not hang it).
- *Z5:* paper messages: length the wrong way round, a control character
  escaped, the final group.
- *Z6:* the entries that do not count are counted, not the difference in
  lengths: a repeated entry no longer blocks writes.
- *Z7:* a list without admins in `familia.json` is not followed.
- *Z8:* the suggestion does not use the four hyphenated words; the test runs
  3000.
- *Z9:* tests of the name cut in the signed body and of the final group; the
  echo and Ctrl+C in a pseudo-terminal now run in `testar.sh`
  (`scripts/terminal.py`).
- *Z10:* the estimate discounts common passwords, whole repetitions and
  sequences (`passwordpassword`, `Password12345678!` refused).

**How it ended (2026-12-03, branch `raiz`).** `core/src/raiz.rs`: to and
from paper (with letter, length, group and general errors), group checking,
groups to confirm, encrypting/decrypting/the file's root (with format,
excessive and password errors), suggesting, the bit estimate, acceptable. New
dependencies in `core`: `argon2` (without the defaults) and `zeroize` (already
in the tree through `ed25519-dalek`). The EFF list lives in
`core/src/palavras/`, with its origin and licence (CC BY 3.0). `rede`: the
founding, loading the admin key, writing the encrypted root, creating the
family, checking it is the root, writing a new file (never over). The admin key
is written to `administracao` (JSON with the root it belongs to), `0600`.
Terminal: `pombo familia criar [--ficheiro]`,
`pombo familia raiz [--ficheiro] [--exportar]`, `pombo familia estado`; the password is read without echo through `stty` on Unix.
`scripts/familia.sh` drives the binary like a person (reads the code, answers
the asked groups, makes mistakes on purpose) and runs in `testar.sh`. Checked
on this machine, also in a pseudo-terminal: the password hidden, echo back at
the end and after Ctrl+C. Not tested on Windows or macOS.
