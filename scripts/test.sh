#!/usr/bin/env bash
# Every check on this machine, in one command.
#
#   scripts/test.sh              # tests, clippy, interface, real processes and
#                                  # simulated network (the latter where the system allows)
#   scripts/test.sh --quick      # without the real processes or the network
#   scripts/test.sh --mutation   # mutation only (slow; needs cargo-mutants)
#   scripts/test.sh --fuzz [s]   # fuzz only, s seconds per target (needs
#                                  # cargo-fuzz and nightly Rust)
set -euo pipefail
cd "$(dirname "$0")/.."

step() { printf '\n== %s\n' "$*"; }

if [ "${1:-}" = --mutation ]; then
  # `/tmp` is usually memory, and each copy builds the whole tree.
  TMPDIR=${TMPDIR:-/var/tmp} exec cargo mutants \
    -p pombo-correio-core -p pombo-correio-net \
    --test-package pombo-correio-core,pombo-correio-net,pombo-correio \
    --jobs "${JOBS:-4}" --timeout 120 -o target/mutation
fi
if [ "${1:-}" = --fuzz ]; then
  cd net
  # Seeds: without valid examples the fuzzer barely gets past the first `{`.
  mkdir -p fuzz/corpus/offer fuzz/corpus/manifest
  cp tests/vectors/v*/offer.json fuzz/corpus/offer/
  printf '{"name":"f","size":0,"chunk_size":1048576,"root":[%s0],"chunks":[]}' \
    "$(printf '0,%.0s' $(seq 31))" >fuzz/corpus/manifest/empty.json
  for target in $(cargo +nightly fuzz list); do
    step "fuzz: $target"
    cargo +nightly fuzz run "$target" -- -max_total_time="${2:-60}" -rss_limit_mb=2048
  done
  exit 0
fi

# The app embeds the built interface, so that comes first.
step "interface: dependencies, tests, types and build"
# `npm ci` again when the lock changed (another branch, an update): a
# node_modules from other versions fails only later, when building the app.
(cd ui && { [ node_modules/.package-lock.json -nt package-lock.json ] || npm ci; } \
  && npm test && npm run check && npm run build)

step "tests"
cargo test --workspace

step "clippy, without a single warning"
cargo clippy --workspace --all-targets -- -D warnings

step "guards: the pitfalls already paid for (plan/pitfalls.md)"
python3 -I scripts/guards.py --self-test
python3 -I scripts/guards.py

step "plan: every link and every citation from the code resolves"
python3 -I plan/_tools/links.py . --skip target
python3 -I plan/_tools/code_refs.py

if [ "${1:-}" != --quick ]; then
  step "real processes"
  cargo build --release -p pombo-correio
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
    python3 -I scripts/drive.py   # builds the app with the interface embedded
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
