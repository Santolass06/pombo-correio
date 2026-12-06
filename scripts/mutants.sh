#!/usr/bin/env bash
# Mutation testing on what this branch changed: each mutant of a function the
# branch touched must make some test of core or net fail. Survivors are code
# no test watches. Takes from minutes to hours; run before closing a branch.
#
#   scripts/mutants.sh [BASE]     # BASE defaults to main
set -u
ROOT=$(cd "$(dirname "$0")/.." && pwd)
BASE=${1:-main}
MUTANTS=$(command -v cargo-mutants || echo "$HOME/.cargo/bin/cargo-mutants")
[ -x "$MUTANTS" ] || { echo "needs cargo-mutants (cargo install cargo-mutants)"; exit 2; }
D=$(mktemp -d /var/tmp/pombo-mutants.XXXXXX)
git -C "$ROOT" diff "$BASE"...HEAD -- '*.rs' ':!**/tests/**' >"$D/diff"
[ -s "$D/diff" ] || { echo "  nothing changed in Rust since $BASE"; exit 0; }
cd "$ROOT" && TMPDIR=/var/tmp "$MUTANTS" mutants --in-diff "$D/diff" \
  -p pombo-correio-core -p pombo-correio-net \
  --test-package pombo-correio-core --test-package pombo-correio-net \
  -j 3 --timeout-multiplier 3 -o "$D"
rc=$?
echo "  survivors: $D/mutants.out/missed.txt"
exit $rc
