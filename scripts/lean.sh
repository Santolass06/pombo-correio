#!/usr/bin/env bash
if [ "${1:-}" = --help ] || [ "${1:-}" = -h ]; then
  cat <<'HELP'
Checks the Lean proofs in proofs/ and ties them to the code: `lake build`
checks every theorem, no theorem may rest on `sorry`, and the compiled model
must agree with the Rust family merge on random lists
(`the_merge_agrees_with_the_lean_model` in core/src/family.rs) and with the
relay's resume arithmetic on random deposits
(`the_resume_arithmetic_agrees_with_the_lean_model` in net/src/relayed.rs) and
with the parts of a large deposit (`the_parts_agree_with_the_lean_model`).

  scripts/lean.sh       # needs lake (elan); LAKE=path to use another one
HELP
  exit 0
fi
set -u
ROOT=$(cd "$(dirname "$0")/.." && pwd)
LAKE=${LAKE:-$(command -v lake || echo "$HOME/.elan/bin/lake")}
[ -x "$LAKE" ] || { echo "  FAILED: needs lake (https://github.com/leanprover/elan); this check may not be skipped"; exit 1; }
cd "$ROOT/proofs" || exit 2
"$LAKE" build --wfail >"/var/tmp/pombo-lean-build.log" 2>&1 || { cat /var/tmp/pombo-lean-build.log; echo "  FAILED: the proofs do not build without warnings (a sorry is one)"; exit 1; }
axioms=$("$LAKE" env lean Axioms.lean 2>&1)
if grep -q sorryAx <<<"$axioms" || ! grep -q "depends on axioms" <<<"$axioms"; then
  echo "$axioms"; echo "  FAILED: a theorem rests on sorry, or the axiom check did not run"; exit 1
fi
echo "  ok: every theorem builds, without sorry"
cd "$ROOT" || exit 2
out=$(POMBO_LEAN_FAMILY_MODEL="$ROOT/proofs/.lake/build/bin/family-model" \
  cargo test -q -p pombo-correio-core --lib the_merge_agrees_with_the_lean_model -- --nocapture 2>&1)
if grep -q "test result: ok. 1 passed" <<<"$out" && ! grep -q skipped <<<"$out"; then
  echo "  ok: the Rust merge agrees with the Lean model"
else
  echo "$out"; echo "  FAILED: the Rust merge and the Lean model disagree"; exit 1
fi
out=$(POMBO_LEAN_RESUME_MODEL="$ROOT/proofs/.lake/build/bin/resume-model" \
  cargo test -q -p pombo-correio-net --lib the_resume_arithmetic_agrees_with_the_lean_model -- --nocapture 2>&1)
if grep -q "test result: ok. 1 passed" <<<"$out" && ! grep -q skipped <<<"$out"; then
  echo "  ok: the relay's resume arithmetic agrees with the Lean model"
else
  echo "$out"; echo "  FAILED: the relay's resume arithmetic and the Lean model disagree"; exit 1
fi
out=$(POMBO_LEAN_PARTS_MODEL="$ROOT/proofs/.lake/build/bin/parts-model" \
  cargo test -q -p pombo-correio-net --lib the_parts_agree_with_the_lean_model -- --nocapture 2>&1)
if grep -q "test result: ok. 1 passed" <<<"$out" && ! grep -q skipped <<<"$out"; then
  echo "  ok: the parts of a large deposit agree with the Lean model"
else
  echo "$out"; echo "  FAILED: the parts of a large deposit and the Lean model disagree"; exit 1
fi
