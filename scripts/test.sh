#!/usr/bin/env bash
if [ "${1:-}" = --help ] || [ "${1:-}" = -h ]; then
  cat <<'HELP'
Every check on this machine, in one command.

  scripts/test.sh              # tests, clippy, interface, real processes and
                                 # simulated network (the latter where the system allows)
  scripts/test.sh --quick      # without the real processes or the network
  scripts/test.sh --mutation   # mutation only (slow; needs cargo-mutants)
  scripts/test.sh --mutation main   # only what this branch changed since main
  scripts/test.sh --fuzz [s]   # fuzz only, s seconds per target (needs
                                 # cargo-fuzz and nightly Rust)

Notes:
  - Seeds: without valid examples the fuzzer barely gets past the first `{`.
  - The app embeds the built interface, so that comes first.
  - `npm ci` again when the lock changed (another branch, an update): a
    node_modules from other versions fails only later, when building the app.
  - builds the app with the interface embedded
  - Everything temporary goes into one folder in /var/tmp, deleted at the end,
    also when stopped: test leftovers and copies of the tree once took 60 GB.
HELP
  exit 0
fi
set -euo pipefail
cd "$(dirname "$0")/.."
TMPDIR=$(mktemp -d /var/tmp/pombo-tests.XXXXXX)
export TMPDIR
trap 'jobs -p | xargs -r kill 2>/dev/null; wait; rm -rf "$TMPDIR"' EXIT
trap 'exit 130' INT TERM

step() { [ -n "${STEP_START:-}" ] && printf '   (%s s)\n' $((SECONDS - STEP_START)); STEP_START=$SECONDS; printf '\n== %s\n' "$*"; }

if [ "${1:-}" = --mutation ]; then
  diff=()
  if [ -n "${2:-}" ]; then
    git diff --no-ext-diff --src-prefix=a/ --dst-prefix=b/ "$2"...HEAD -- '*.rs' ':!**/tests/**' >target/branch.diff
    [ -s target/branch.diff ] || { echo "nothing changed in Rust since $2"; exit 0; }
    grep -q '^+++ b/' target/branch.diff || { echo "the diff lacks a/ b/ prefixes, so cargo mutants would find nothing in it"; exit 1; }
    diff=(--in-diff target/branch.diff)
  fi
  cargo mutants "${diff[@]}" \
    -p pombo-correio-core -p pombo-correio-net -p pombo-relay -p pombo-web \
    --test-package pombo-correio-core,pombo-correio-net,pombo-relay,pombo-web,pombo-correio \
    --jobs "${JOBS:-4}" --timeout 120 -o target/mutation &
  wait $!
  exit
fi
if [ "${1:-}" = --fuzz ]; then
  cd net
  mkdir -p fuzz/corpus/{offer,manifest,family_list,paper,acceptance,root_file}
  seed() { for f in tests/vectors/v*/"$1"; do cp "$f" "fuzz/corpus/$2/$(basename "$(dirname "$f")")-$1"; done; }
  seed offer.json offer
  seed list.json family_list
  seed paper.txt paper
  seed acceptance.json acceptance
  seed root-file.json root_file
  printf '{"name":"f","size":0,"chunk_size":1048576,"root":[%s0],"chunks":[]}' \
    "$(printf '0,%.0s' $(seq 31))" >fuzz/corpus/manifest/empty.json
  for target in $(cargo +nightly fuzz list); do
    step "fuzz: $target"
    cargo +nightly fuzz run "$target" -- -max_total_time="${2:-60}" -rss_limit_mb=2048
  done
  exit 0
fi

step "interface: dependencies, tests, types and build"
(cd ui && { [ node_modules/.package-lock.json -nt package-lock.json ] || npm ci; } \
  && npm test && npm run check && npm run build)

step "tests"
cargo test --workspace

step "clippy, without a single warning"
cargo clippy --workspace --all-targets -- -D warnings

step "dependencies: known vulnerabilities, licences and sources"
cargo audit --version >/dev/null 2>&1 && cargo deny --version >/dev/null 2>&1 \
  || { echo "missing: cargo install --locked cargo-audit cargo-deny"; exit 1; }
cargo audit --deny yanked
cargo deny check

step "browser: the guests' page against what the native code sealed"
scripts/web.sh

step "guards: the pitfalls already paid for (plan/pitfalls.md)"
python3 -I scripts/guards.py --self-test
python3 -I scripts/guards.py

step "releases: every system signed, only with the key the apps trust"
python3 -I scripts/release.py --self-test

step "plan: every link resolves"
python3 -I plan/_tools/links.py . --skip target

step "models: TLC over plan/tla"
scripts/tla.sh

step "proofs: Lean, tied to the code"
scripts/lean.sh
if LAKE=/nonexistent/lean scripts/lean.sh >/dev/null 2>&1; then
  echo "  FAILED: the Lean proof gate can be skipped"
  exit 1
fi

if [ "${1:-}" != --quick ]; then
  step "real processes"
  cargo build --release -p pombo-correio -p pombo-relay
  scripts/processes.sh

  step "family: create, paper, encrypted file"
  scripts/family.sh
  if command -v python3 >/dev/null; then
    python3 -I scripts/terminal.py
  else
    echo "  SKIPPED: no python3 for the terminal test (echo and Ctrl+C)"
  fi

  step "app: the real interface, driven through WebDriver"
  if [ -n "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ] && { command -v tauri-driver || [ -x ~/.cargo/bin/tauri-driver ]; } >/dev/null \
     && command -v WebKitWebDriver >/dev/null && command -v python3 >/dev/null; then
    python3 -I scripts/drive.py
    python3 -I scripts/updates.py
  else
    echo "  SKIPPED: needs a display, tauri-driver, WebKitWebDriver and python3"
  fi

  step "simulated network: delay, loss and cuts"
  if unshare -rn true 2>/dev/null; then
    scripts/simulated-network.sh
  else
    echo "  SKIPPED: this system does not allow unprivileged network namespaces"
  fi
fi

step "all good"
