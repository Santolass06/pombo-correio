#!/usr/bin/env bash
if [ "${1:-}" = --help ] || [ "${1:-}" = -h ]; then
  cat <<'HELP'
The guests' page: builds the core for the browser, with SIMD and without
(iOS before 16.4), and checks both against what the native code sealed.

  scripts/web.sh    # needs Node and `rustup target add wasm32-unknown-unknown`

The modules end in target/web/. getrandom takes its bytes from the page
(`getrandom_backend="custom"`), so no JavaScript generator is needed.
HELP
  exit 0
fi
set -euo pipefail
cd "$(dirname "$0")/.."
out=target/web
mkdir -p "$out"
build() {
  RUSTFLAGS="--cfg getrandom_backend=\"custom\" $2" cargo build --release --lib -p pombo-web \
    --target wasm32-unknown-unknown --target-dir "$out/$1"
  cp "$out/$1/wasm32-unknown-unknown/release/pombo_web.wasm" "$out/$1.wasm"
}
build simd "-C target-feature=+simd128" & simd=$!
build plain "" & plain=$!
cargo run --quiet -p pombo-web --example fixture >"$out/fixture.json" & fixture=$!
wait "$simd"
wait "$plain"
wait "$fixture"
RUSTFLAGS="--cfg getrandom_backend=\"custom\"" cargo clippy --lib -p pombo-web --target wasm32-unknown-unknown \
  --target-dir "$out/plain" -- -D warnings
POMBO_WEB="$PWD/$out/fixture.json:$PWD/$out/simd.wasm:$PWD/$out/plain.wasm" node --test web/core.test.mjs
