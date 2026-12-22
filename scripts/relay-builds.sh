#!/usr/bin/env bash
if [ "${1:-}" = --help ] || [ "${1:-}" = -h ]; then
  cat <<'HELP'
Builds `pombo-relay` for Linux x86-64 and ARM64 as one static file each, that
runs on any distribution with nothing to install, and proves it: the file asks
for no library, starts, and answers with the safety number it shows.

  scripts/relay-builds.sh       # leaves them in target/relay/

Needs, once: `rustup target add x86_64-unknown-linux-musl
aarch64-unknown-linux-musl`, Zig and cargo-zigbuild (TOOLS, by default
~/.cache/pombo-tools with zig/zig and bin/cargo-zigbuild).

Notes:
  - Zig is the C compiler for both processors: aws-lc-rs is C and assembly.
  - The ARM64 one is started here only where qemu-aarch64 (or its -static form) exists; without it,
    only its headers are checked and the script says so.
HELP
  exit 0
fi
set -euo pipefail
cd "$(dirname "$0")/.."
TOOLS=${TOOLS:-$HOME/.cache/pombo-tools}
export PATH="$TOOLS/zig:$TOOLS/bin:$PATH"
command -v zig >/dev/null && command -v cargo-zigbuild >/dev/null || { echo "Zig or cargo-zigbuild missing: see --help"; exit 2; }

cargo zigbuild -q --release -p pombo-relay --target x86_64-unknown-linux-musl --target aarch64-unknown-linux-musl
mkdir -p target/relay
D=$(mktemp -d /var/tmp/pombo-relay-build.XXXXXX)
background=""
trap '[ -z "$background" ] || kill $background 2>/dev/null; rm -rf "$D"' EXIT

answers() {
  local name=$1; shift
  "$@" --not-announced --dir "$D/$name" --port 0 --listen 127.0.0.1 >"$D/$name.log" 2>&1 &
  background="$background $!"
  timeout 60 bash -c "until grep -q 'Safety number' '$D/$name.log'; do kill -0 $! 2>/dev/null || exit 1; read -rt 0.1 <> <(:) || true; done" ||
    { echo "  FAILED: $name did not start: $(cat "$D/$name.log")"; exit 1; }
  local port
  port=$(sed -n 's/.*listening on 127\.0\.0\.1://p' "$D/$name.log")
  curl -skf -m 10 -o /dev/null "https://127.0.0.1:$port/r1/identity" || { echo "  FAILED: $name does not answer"; exit 1; }
  echo "  ok: $name starts and answers"
}

for cpu in x86_64 aarch64; do
  built=target/$cpu-unknown-linux-musl/release/pombo-relay
  cp "$built" "target/relay/pombo-relay-$cpu"
  readelf -d "$built" | grep -q NEEDED && { echo "  FAILED: $cpu asks for a library"; exit 1; }
  readelf -l "$built" | grep -q INTERP && { echo "  FAILED: $cpu asks for a loader"; exit 1; }
  echo "  ok: $cpu is one static file, $(du -h --apparent-size "$built" | cut -f1)"
done
answers x86_64 target/relay/pombo-relay-x86_64
if QEMU=$(command -v qemu-aarch64-static || command -v qemu-aarch64); then
  answers aarch64 "$QEMU" target/relay/pombo-relay-aarch64
else
  echo "  (no qemu-aarch64: the ARM64 one was not started here)"
fi
echo "ALL GOOD"
