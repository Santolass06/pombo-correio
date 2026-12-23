# Proofs in Lean

What a test can only sample, proved for every input. Each model is tied to
the Rust code by a differential test, so a proof never drifts into a copy:
the compiled model and the code get the same random inputs and must agree.
`scripts/lean.sh` builds the proofs, refuses a theorem that rests on `sorry`
and runs the differential test; `scripts/test.sh` runs it.

## The family list merge (`FamilyMerge.lean`)

A list is a bag of acts `(id, signature)`; the id names the body (author,
whether it is one the next replaces, its order). Merging keeps the smaller signature of
an id, as `keep_one` does, and compaction keeps only each author's newest
presence by `(order, id)`, as `superseded` does. What a device says about
suspensions (`Standing`) is replaced the same way: to the model it is a
presence by an author of its own. Proved, on what a list
shows for every id:

| Theorem | What it guarantees |
|---|---|
| `merge_comm`, `merge_assoc`, `merge_idem` | devices that exchange lists in any order, any number of times, end with the same view: the same signature for every id and the same newest presence per author; after compaction, the same list |
| `compacting_first_changes_nothing` | compacting each list before merging gives what compacting after gives, so each device may compact on its own |
| `an_act_that_is_not_a_presence_is_never_lost` | a revocation, an enrolment or an appointment survives every merge and every compaction, with a signature no larger than the one it had |
| `the_smaller_signature_is_kept` | an act signed twice (hedged ML-DSA) settles on one signature whichever side merges |

Tied to `List::merge` by `the_merge_agrees_with_the_lean_model` in
`core/src/family.rs`: the Lean model receives the acts as they were signed,
compacts and merges them on its own, and must give what the Rust merge
gives. Changing `keep_one` or the choice of the newest presence makes it
fail.

## The relay's resume arithmetic (`Resume.lean`)

A deposit of `len` sealed bytes in chunks of `c` (the last one may be short)
has `total = ⌈len / c⌉` chunks; chunk `k` starts at `offset k = min (k·c) len`,
and `whole b` counts the chunks wholly inside the first `b` bytes. The relay
answers «kept» with `whole` of what it synced, a resuming sender starts at
`offset` of that, and a collector is served up to `offset (whole synced)`.
Proved for every length and chunk size:

| Theorem | What it guarantees |
|---|---|
| `resume_round_trip` | a sender that resumes where the relay said is counted exactly as far as it was told: nothing skipped, nothing sent twice |
| `kept_iff` | chunk `k` counts as kept exactly when its bytes are all on disk |
| `served_is_on_disk` | a collector is never served past what was synced |
| `no_whole_chunk_is_missed` | a chunk that is on disk is always counted |
| `whole_mono`, `whole_le_total`, `offset_total` | the count only grows, never passes the total, and the last chunk ends at the sealed length |

Tied to `Deposit` by `the_resume_arithmetic_agrees_with_the_lean_model` in
`net/src/relayed.rs` on 2000 random deposits, including short last chunks,
the three chunk sizes and offsets past the end. Rounding the total down,
comparing with `>` instead of `>=`, or not capping the offset makes it fail.

## The parts of a large deposit (`Parts.lean`)

A file larger than the relay's largest deposit goes in parts of `p` whole
chunks: part `k` holds chunks `[min (k·p) t, min (k·p + p) t)` of the `t`
chunks, and `count = max 1 ⌈t / p⌉`. A receiver that declines a part says how
far it has, and the sender starts again at `partOf` of that. Proved for every
total and part size:

| Theorem | What it guarantees |
|---|---|
| `every_chunk_is_in_its_part` | every chunk lies inside the part `partOf` names: starting over from what the receiver has skips nothing |
| `only_one_part_holds_a_chunk` | no other part holds it: no chunk is sent twice |
| `parts_meet`, `parts_start_at_zero`, `the_last_part_ends_at_the_total` | the parts follow one another with no gap, from chunk 0 to the last |
| `the_confirmations_add_up_to_the_total` | the parts' confirmations add up to the whole file |

Tied to `Parts` by `the_parts_agree_with_the_lean_model` in
`net/src/relayed.rs` on 3000 random cases, including empty files, a largest
deposit under one chunk, part sizes past `u32` and chunks past the end.
Counting the parts with a rounded-down division, a wrong cap on the part size
or no cap on `partOf` makes it fail.

## Not in Lean, and why

- The Reed-Solomon paper code (`core/src/rs32.rs`): proving the decoder
  correct is a project of its own; its two claims (up to two wrong letters
  put back, three or four refused) are held by property tests on every run.
- Cryptography: vetted libraries, official vectors and differential tests
  against a second implementation.
- The network and the races between two ends: the TLA+ models in
  [plan/tla](../plan/tla/README.md).
