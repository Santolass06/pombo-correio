#!/usr/bin/env bash
if [ "${1:-}" = --help ] || [ "${1:-}" = -h ]; then
  cat <<'HELP'
The relay on another computer, such as a Raspberry Pi at home, and two devices
here that never talk to each other: one leaves a file while the other is off,
and the other collects it. Then the relay moves to another port with nobody
told, and the devices find it by the public list.

  scripts/relay-remote.sh USER@HOST ADDRESS    # variables: BINARY, RELAY, MIB,
                                             # P1 and P2 (ports its firewall lets in)

ADDRESS is that computer's address as the devices reach it. SSH only drives
it; the files go over the network. Its folder in /var/tmp is deleted at the
end. RELAY is the program for that computer (the ARM64 one by default, made by
scripts/relay-builds.sh).

Notes:
  - Every command there runs in bash, whatever shell the user has (fish, on one).
  - The last step publishes that computer's addresses in BitTorrent's public
    list, encrypted for this test's family alone, as the real relay does.
HELP
  exit 0
fi
set -u
REMOTE=${1:?USER@HOST missing} HOST=${2:?ADDRESS missing}
cd "$(dirname "$0")/.." || exit 2
export BINARY=${BINARY:-$PWD/target/release/pombo}
RELAY=${RELAY:-$PWD/target/relay/pombo-relay-aarch64} MIB=${MIB:-200}
for program in "$BINARY" "$RELAY"; do [ -x "$program" ] || { echo "$program missing"; exit 2; }; done

D=$(mktemp -d /var/tmp/pombo-relay-remote.XXXXXX)
FAMILY='' THERE='' background=() failures=0
there() { ssh -o BatchMode=yes -o ConnectTimeout=10 -o ControlMaster=auto -o ControlPath="$D/ssh" -o ControlPersist=60 "$REMOTE" "bash -c $(printf %q "$*")"; }
relay_off() { there "kill \$(cat $THERE/pid) 2>/dev/null; while kill -0 \$(cat $THERE/pid) 2>/dev/null; do sleep 0.1; done"; }
cleanup() {
  [ ${#background[@]} -gt 0 ] && kill "${background[@]}" 2>/dev/null
  [ -n "$THERE" ] && { relay_off; there "rm -rf $THERE"; }
  ssh -o ControlPath="$D/ssh" -O exit "$REMOTE" 2>/dev/null
  rm -rf "$D" ${FAMILY:+"$FAMILY"}
}
trap cleanup EXIT
trap 'exit 130' INT TERM
pass() { echo "  ok: $1"; }
fail() { echo "  FAILED: $1"; failures=$((failures + 1)); }
pombo() { "$BINARY" --data "$FAMILY/$1" "${@:2}"; }
until_true() { local end=$((SECONDS + ${PATIENCE:-90})); until "$@"; do [ $SECONDS -lt $end ] || return 1; sleep 0.3; done; }
free_port() { python3 -I -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])'; }
receive() { "$BINARY" --data "$FAMILY/$1" receive --port "$2" >"$D/$1.log" 2>&1 & pid=$!; background+=("$pid"); }
off() { kill "$1"; wait "$1" 2>/dev/null; }
arrived() { cmp -s "$D/$1" "$FAMILY/a/received/$1"; }
relay_on() {
  there "cd $THERE && { nohup ./pombo-relay --dir relay --port $1 --family $CODE ${*:2} >log 2>&1 & echo \$! >pid; }"
  until_true there "grep -qs 'Safety number' $THERE/log" || { fail "the relay did not start: $(there "cat $THERE/log")"; exit 1; }
}

FAMILY=$(KEEP=1 scripts/family.sh | tee "$D/family.log" | grep -m1 '^/var/tmp/pombo-family')
grep -q '^ALL GOOD' "$D/family.log" && [ -d "$FAMILY/a" ] || { echo "the family was not made"; exit 2; }
rm -rf "$FAMILY/a/received"
CODE=$(pombo a family status | sed -n 's/.*pombo-relay --family //p')
NUM_A=$(pombo a identity | sed -n 's/^Safety number: //p')
PA=$(free_port) PN=$(free_port) P1=${P1:-53922} P2=${P2:-53933}

echo "== the relay on $(there uname -nm), the devices here"
THERE=$(there 'mktemp -d /var/tmp/pombo-relay-remote.XXXXXX') || { echo "no SSH to $REMOTE"; exit 2; }
there "cat >$THERE/pombo-relay && chmod 700 $THERE/pombo-relay" <"$RELAY"
relay_on $P1 --not-announced
NUM_R=$(there "sed -n 's/^ *Safety number: //p' $THERE/log")
grep -q 'uses the relay' <<<"$(pombo a family relay "$HOST:$P1" --confirm "$NUM_R")" && pass "the admin chose it" || { fail "could not choose the relay"; exit 1; }
receive a "$PA"; pid_a=$pid
receive n "$PN"; pid_n=$pid
head -c 1000 /dev/urandom >"$D/hello.bin"
until_true pombo n send "$D/hello.bin" "127.0.0.1:$PA" >/dev/null 2>&1
knows() { grep -q "Relay: $HOST:$P1" <<<"$(pombo n family status)"; }
until_true knows && pass "the other device learned it from the list" || fail "the other device does not know the relay"
both() { [ -s "$FAMILY/a/relay-beacons.json" ] && [ -s "$FAMILY/n/relay-beacons.json" ]; }
until_true both && pass "both proved themselves and were given the beacon" || fail "no beacon: $(ls "$FAMILY/a" "$FAMILY/n")"
off "$pid_a"

head -c $((MIB << 20)) /dev/urandom >"$D/away.bin"
t=$SECONDS
pombo n send "$D/away.bin" "$NUM_A" >"$D/send.log" 2>&1 && grep -q 'kept at the relay' "$D/send.log" && pass "$MIB MiB kept at the relay in $((SECONDS - t)) s, with the other device off" || fail "not kept: $(tail -n1 "$D/send.log")"
t=$SECONDS
receive a "$PA"; pid_a=$pid
until_true arrived away.bin && pass "collected in $((SECONDS - t)) s, byte for byte" || fail "it did not arrive: $(tail -n2 "$D/a.log")"
nothing_left() { [ -z "$(there "find $THERE/relay/deposits -name sealed")" ]; }
until_true nothing_left && pass "the relay deleted it" || fail "the relay still holds it"
off "$pid_a"; off "$pid_n"

echo "== the relay moves to another port and nobody is told"
relay_off
relay_on $P2
until_true there "grep -q 'Can be found' $THERE/log" && pass "it left its addresses in the public list" || fail "not in the list: $(there "tail -n1 $THERE/log")"
t=$SECONDS
receive a "$PA"; pid_a=$pid
receive n "$PN"; pid_n=$pid
found() { grep -q ":$P2" "$FAMILY/$1/relay-beacons.json"; }
PATIENCE=240 until_true found a && pass "one device found it after $((SECONDS - t)) s" || fail "not found"
PATIENCE=240 until_true found n && pass "the other one after $((SECONDS - t)) s" || fail "not found by the other"
off "$pid_a"
head -c 5000000 /dev/urandom >"$D/moved.bin"
pombo n send "$D/moved.bin" "$NUM_A" >"$D/send.log" 2>&1 && grep -q 'kept at the relay' "$D/send.log" && pass "a file is kept at the new address" || fail "not kept: $(tail -n1 "$D/send.log")"
receive a "$PA"
until_true arrived moved.bin && pass "and collected, byte for byte" || fail "it did not arrive: $(tail -n2 "$D/a.log")"

echo
[ $failures = 0 ] && echo "ALL GOOD" || echo "$failures checks failed"
[ $failures = 0 ]
