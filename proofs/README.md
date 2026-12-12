# Proofs in Lean

What a test can only sample, proved for every input. Each model is tied to
the Rust code by a differential test, so a proof never drifts into a copy:
the compiled model and the code get the same random inputs and must agree.
`scripts/lean.sh` builds the proofs, refuses a theorem that rests on `sorry`
and runs the differential test; `scripts/test.sh` runs it.

## The family list merge (`FamilyMerge.lean`)

A list is a bag of acts `(id, signature)`; the id names the body (author,
whether it is a presence, its order). Merging keeps the smaller signature of
an id, as `keep_one` does, and compaction keeps only each author's newest
presence by `(order, id)`, as `superseded` does. Proved, on what a list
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

## Not in Lean, and why

- The Reed-Solomon paper code (`core/src/rs32.rs`): proving the decoder
  correct is a project of its own; its two claims (up to two wrong letters
  put back, three or four refused) are held by property tests on every run.
- Cryptography: vetted libraries, official vectors and differential tests
  against a second implementation.
- The network and the races between two ends: the TLA+ models in
  [plan/tla](../plan/tla/README.md).
