---
status: closed
---

# Rejections by code and texts in one place

Part of [S7](CONTEXT.md). (The names below are the ones of the time.)

The receiver's refusals become an **error code** on the wire (today they are
text the sender shows as it arrives), before the compatibility vectors are
fixed. The app's and the terminal's texts are gathered in a catalogue, so the
new screens are born translatable (see «The app's languages» in the
[roadmap](../../roadmap.md)).

**How it ended (2026-12-02, branch `recusas-por-codigo`).**
- A refusal is `{"codigo": "..."}`, the protocol's rejection `enum` (the names
  on the wire locked by a test). The failure's detail does not travel (it could
  carry local paths): it stays in the refuser's metrics. The HTTP status still
  goes with the code, for whoever does not read the body, and is also locked by
  a test: the 401 is the «not yet accepted» of an app from before the codes.
- `rede/src/textos.rs` has each code's texts for the receiver and for the
  sender (the sentences differ: «could not write» / «the destination could not
  write»), and the sender's connection failures. Failures halfway through
  receiving carry the code in the error (`context`/`bail!`), and it is the code
  that picks the text.
- An unknown code (a newer app) gives a generic text asking to update; an
  answer with text only (an old app) is shown cleaned, as before.
- `ui/src/lib/textos.ts` has the texts of S7's new cards; those of the old
  screens stay in the component until S16.
- The «not yet accepted» refusal moved from the bare 401 to the `por_aceitar`
  code.

**Review of «Confirmed destination» (2026-12-02), fixed on the
`recusas-por-codigo` branch.** An agent reviewed `acdc610`; no security
blocker. Fixed:
- The waiting cards (confirm destination, waiting for acceptance, acceptance
  requests) were lost if the window reloaded: the bridge keeps each one's
  notice and the window asks for them on start-up (the pending ones).
- Two sends to the same unknown destination gave two cards, and confirming one
  left the other stuck: the waits group by destination and leave together.
- The registries changed memory before writing: if writing failed, the device
  passed only in that session. Now it writes first.
- `destinos.json` was born `0644` and writing followed symbolic links: see the
  line about writing to disk in [the audit findings](audit-findings.md).
- The README promised the key-change warning in every case; it only shows when
  the name stays (the comparison is always asked).
- The file was read whole before asking for confirmation; now the identity is
  asked first.
- The bridge's wait got tests.

**Review of `lista-assinada` (2026-12-03), fixed on the
`cancelamento-assinado` branch.** An agent reviewed `dbe3198`; no blocker in
what is wired. Fixed:
- Following renewed with any list of the same root, even an empty one, with no
  signature at all. Now joining is only without a family and with an admin;
  merging does not renew; renewing with a peer requires the peer to be a member
  of this list, up to date, and an expired list is not revived by contact.
- The name of a revoked destination reached the terminal and the window raw:
  the displayable helper moved to `rede` and serves the errors, the terminal
  and the window.
- `familia.json` had the other registries' 1 MiB limit, and on top of that was
  read as «no family», silently. Now it has its own limit (16 MiB), each entry
  name has at most 120 characters, what would not be read is never written, and
  a file that exists and cannot be read gives a notice on start-up and is not
  written over. In the app the notice only goes to the log: the screen is the
  panel's.
- Sums without saturation with extreme values; the entries' order at the end
  gives an error.
- A test that locks `verify_strict` (the lenient one would accept a neutral
  key).
- Signing re-verified the whole list on each entry; it checks only the new
  one.
- RUNNING and README updated.

**To decide on the enrollment branch:**
- Renewing by contact with an up-to-date member lets a device revoked
  elsewhere (but still a member in our list, which does not know of the
  revocation) renew our list at each encounter, and validity stops cutting it.
  Alternatives: renewing only with new admin entries, or a «presence» entry an
  admin's device signs from time to time.
- The root stays only in `familia.json`: another file at start-up switches
  family without ceremony. Enrollment must pin it somewhere else and say what it
  does to a `familia.json` of another family.

**Review of `recusas-por-codigo` (2026-12-02), fixed on the
`lista-assinada` branch.** An agent reviewed `ea66059`; no security blocker.
Fixed:
- A 401 without a code (text from the earlier version, or an empty body) is
  again «not yet accepted», with exit code 4 and the waiting card.
- The acceptance checks the root, that it does not claim more chunks than the
  file and that the session can go in a URL; otherwise nothing is sent and «sent»
  is not said. The legitimate «I already have everything» is still without proof
  (enviar-3, in the audit findings).
- The refusals' detail stopped travelling (it carried local paths); it stays
  in the refuser's metrics, and failing to write an acceptance gives a local
  event.
- Accepting a device in the window only removes the request after it is
  written.
- Names coming from the network go to the window cleaned and with a limit.
- At most 32 acceptance requests waiting in the window.
- An old registry readable by everyone becomes `0600` on reading.
- README and RUNNING stopped promising too much (the offer's name and size are
  seen before accepting; the change warning only with the same name).
- Tests: the HTTP status of each code, the old 401, an invalid acceptance, and
  in the bridge the cap, the acceptance that does not write, the pending ones
  and the names.

Left to do: the work of opening and validating an offer from a device not yet
accepted happens before the refusal (it is needed to show the file on the
card); the window's cap limits memory, not that work. It joins the per-address
limiting, in the tidying.
