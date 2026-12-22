#!/usr/bin/env bash
if [ "${1:-}" = --help ] || [ "${1:-}" = -h ]; then
  cat <<'HELP'
The power fails on the relay's machine while files are being left there. The
relay runs in an Android emulator, a virtual machine killed with no warning:
whatever its system had not written to its disk is lost, as when the plug is
pulled. After each start, every file the sender was told is kept has to be
there, and in the end all arrive byte for byte.

  scripts/power-cut.sh        # variables: AVD_HOME, AVD, CUTS, BINARY, RELAY

Notes:
  - Works on a copy of the AVD, with an empty 40 GB disk (the relay keeps 20 GB free), deleted at the end.
  - Each cut leaves an unsynced file behind, which has to be lost: if it
    survives, the cut proved nothing.
  - The cut comes while the next file is on its way.
  - It is the system's memory that is lost. A disk that says it wrote what is
    only in its own cache is not covered.
HELP
  exit 0
fi
set -u
cd "$(dirname "$0")/.." || exit 2
SDK=${ANDROID_HOME:-$HOME/Android/Sdk}
AVD_HOME=${AVD_HOME:-/var/tmp/pombo-avd} AVD=${AVD:-pombo34} CUTS=${CUTS:-3}
export BINARY=${BINARY:-$PWD/target/release/pombo}
RELAY=${RELAY:-$PWD/target/relay/pombo-relay-x86_64}
[ -x "$RELAY" ] || { echo "$RELAY missing: scripts/relay-builds.sh"; exit 2; }
[ -d "$AVD_HOME/$AVD.avd" ] || { echo "no AVD $AVD in $AVD_HOME"; exit 2; }

PORT=5584 THERE=/data/local/tmp/pombo-power-cut
adb() { "$SDK/platform-tools/adb" -s "emulator-$PORT" "$@"; }
D=$(mktemp -d /var/tmp/pombo-power-cut.XXXXXX)
FAMILY='' MACHINE='' background=() failures=0
cleanup() {
  [ ${#background[@]} -gt 0 ] && kill "${background[@]}" 2>/dev/null
  [ -n "$MACHINE" ] && kill -9 "$MACHINE" 2>/dev/null
  rm -rf "$D" ${FAMILY:+"$FAMILY"}
}
trap cleanup EXIT
trap 'exit 130' INT TERM
pass() { echo "  ok: $1"; }
fail() { echo "  FAILED: $1"; failures=$((failures + 1)); }
pombo() { "$BINARY" --data "$FAMILY/$1" "${@:2}"; }
until_true() { local end=$((SECONDS + 120)); until "$@"; do [ $SECONDS -lt $end ] || return 1; sleep 0.3; done; }

mkdir "$D/avd"
cp -r --reflink=auto "$AVD_HOME/$AVD.avd" "$D/avd/"
rm -rf "$D/avd/$AVD.avd"/{*.lock,userdata*,snapshots}
sed -i '/^disk.dataPartition.size/d; $a disk.dataPartition.size=40G' "$D/avd/$AVD.avd/config.ini"
sed "s|^path=.*|path=$D/avd/$AVD.avd|" "$AVD_HOME/$AVD.ini" >"$D/avd/$AVD.ini"

booted() { [ "$(adb shell getprop sys.boot_completed 2>/dev/null | tr -d '\r')" = 1 ]; }
answers() { (exec 3<>"/dev/tcp/127.0.0.1/$PR") 2>/dev/null && pombo n family status >/dev/null && adb shell grep -q "'relay listening'" "$THERE/log"; }
power_on() {
  ANDROID_AVD_HOME="$D/avd" "$SDK/emulator/emulator" -avd "$AVD" -port $PORT -no-window -no-audio -no-boot-anim \
    "$@" -no-snapshot -gpu swiftshader_indirect >"$D/emulator.log" 2>&1 &
  local starter=$!
  until_true booted || { echo "the emulator did not start: $(tail -n3 "$D/emulator.log")"; exit 2; }
  MACHINE=$(pgrep -P "$starter" -f "qemu-system.*-port $PORT" || echo "$starter")
}
relay_on() {
  adb forward "tcp:$PR" "tcp:$PR" >/dev/null
  adb shell "cd $THERE && (./pombo-relay --not-announced --dir relay --port $PR --listen 127.0.0.1 >log 2>&1 &)"
  until_true answers || { fail "the relay did not start: $(adb shell cat $THERE/log)"; exit 1; }
}
power_off() {
  adb shell "echo unsynced >$THERE/unsynced-$1"
  kill -9 "$MACHINE"
  until_true gone
}
gone() { ! kill -0 "$MACHINE" 2>/dev/null; }

FAMILY=$(KEEP=1 scripts/family.sh | tee "$D/family.log" | grep -m1 '^/var/tmp/pombo-family')
grep -q '^ALL GOOD' "$D/family.log" && [ -d "$FAMILY/relay" ] || { echo "the family was not made"; exit 2; }
PR=$(pombo n family status | grep -oE 'Relay: 127.0.0.1:[0-9]+' | grep -oE '[0-9]+$')
NUM_A=$(pombo a identity | sed -n 's/^Safety number: //p')
rm -rf "$FAMILY/a/received"

power_on -wipe-data
adb shell "rm -rf $THERE && mkdir $THERE"
adb push "$RELAY" "$THERE/pombo-relay" >/dev/null && adb push "$FAMILY/relay" "$THERE/relay" >/dev/null
adb shell "chmod 700 $THERE/pombo-relay && sync"
relay_on

leave() {
  local n=0
  while [ ! -e "$D/stop" ]; do
    n=$((n + 1))
    head -c $((1500000 + RANDOM * 100)) /dev/urandom >"$D/sent/$1-$n.bin"
    pombo n send "$D/sent/$1-$n.bin" "$NUM_A" >"$D/send.log" 2>&1 && echo "$1-$n.bin" >>"$D/kept"
  done
}
mkdir "$D/sent"
: >"$D/kept"
kept() { wc -l <"$D/kept"; }
for cut in $(seq "$CUTS"); do
  before=$(kept)
  enough() { [ "$(kept)" -ge $((before + 2 + cut)) ]; }
  leave "$cut" & leaving=$!
  background+=($leaving)
  until_true enough || fail "the files are not being kept: $(tail -n1 "$D/send.log")"
  sleep "0.$((RANDOM % 9))"
  power_off "$cut"
  touch "$D/stop"
  pkill -P "$leaving" 2>/dev/null
  wait "$leaving" 2>/dev/null
  rm "$D/stop"
  told=$(kept)
  power_on
  [ -z "$(adb shell "cat $THERE/unsynced-$cut 2>/dev/null")" ] && pass "cut $cut lost what was not synced" || fail "cut $cut lost nothing: it proves nothing"
  relay_on
  pass "cut $cut: the relay starts again, with $told files said to be kept so far"
done

"$BINARY" --data "$FAMILY/a" receive --port 0 >"$D/a.log" 2>&1 & background+=($!)
all_here() { while read -r f; do [ -f "$FAMILY/a/received/$f" ] || return 1; done <"$D/kept"; }
until_true all_here && pass "every file said to be kept arrived" || fail "lost: $(while read -r f; do [ -f "$FAMILY/a/received/$f" ] || echo -n "$f "; done <"$D/kept")"
wrong=$(for f in "$FAMILY"/a/received/*.bin; do cmp -s "$f" "$D/sent/${f##*/}" || echo -n "${f##*/} "; done)
[ -z "$wrong" ] && pass "all $(ls "$FAMILY/a/received" | wc -l) files here are byte for byte what was sent" || fail "different from what was sent: $wrong"

echo
[ $failures = 0 ] && echo "ALL GOOD" || echo "$failures checks failed"
[ $failures = 0 ]
