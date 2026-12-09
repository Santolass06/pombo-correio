#!/usr/bin/env bash
if [ "${1:-}" = --help ] || [ "${1:-}" = -h ]; then
  cat <<'HELP'
A network that really fails, on a single machine: sender and receiver in two
separate network namespaces, joined by a virtual pair, with delay, loss and
silent cuts (no `FIN` or `RST`, like a Wi-Fi that vanishes). Needs no
privileges; Linux only, with `unshare`, `ip` and `tc netem`.

It is a **simulated** network: it does not replace validation across machines.

  scripts/simulated-network.sh        # takes about three minutes

Notes:
  - setting up the network must succeed in full
  - Delay, loss and bandwidth in both directions.
  - Cutting is losing everything: neither side gets any error, only silence.
    (Bringing the interface down would give an immediate error from the system
    itself, which is the easy case.)
  - The receiver accepts the sender by the number it shows.
  - The number the receiver shows: the one a person would compare.
  - A cut only proves something if the send was still halfway.
HELP
  exit 0
fi
set -u

if [ -z "${INSIDE:-}" ]; then
  ROOT=$(cd "$(dirname "$0")/.." && pwd)
  BINARY=${BINARY:-$ROOT/target/release/pombo}
  [ -x "$BINARY" ] || { echo "$BINARY missing: cargo build --release -p pombo-correio"; exit 2; }
  exec unshare -rnm env INSIDE=1 BINARY="$BINARY" bash "$0"
fi

set -e
mount -t tmpfs none /run
mkdir -p /run/netns
ip link set lo up
ip netns add other
ip link add vhere type veth peer name vthere
ip link set vthere netns other
ip addr add 10.9.9.1/24 dev vhere
ip link set vhere up
ip -n other addr add 10.9.9.2/24 dev vthere
ip -n other link set vthere up
ip -n other link set lo up
set +e

D=$(mktemp -d /var/tmp/pombo-rede.XXXXXX)
RPID='' failures=0
trap '[ -n "$RPID" ] && kill -9 $RPID 2>/dev/null; rm -rf "$D"' EXIT

pass() { echo "  ok: $1"; }
fail() { echo "  FAILED: $1"; failures=$((failures + 1)); }

qdisc() {
  tc qdisc replace dev vhere root netem "$@" &&
    ip netns exec other tc qdisc replace dev vthere root netem "$@" || { echo "no netem"; exit 2; }
}
CONDITIONS=(delay 1ms)
conditions() { CONDITIONS=("$@"); qdisc "$@"; }
cut_link() { qdisc loss 100%; }
restore_link() { qdisc "${CONDITIONS[@]}"; }

SENDER_NUM=$("$BINARY" --data "$D/e" identity | sed -n 's/^Safety number: //p')
ip netns exec other "$BINARY" --data "$D/r" receive --port 53911 --accept "$SENDER_NUM" >"$D/r.log" 2>&1 &
RPID=$!
for _ in $(seq 100); do ip netns exec other ss -ltn | grep -q ':53911 ' && break; sleep 0.1; done
CONFIRM=$("$BINARY" --data "$D/r" identity | sed -n 's/^Safety number: //p')

send() { "$BINARY" --data "$D/e" send "$D/$1" 10.9.9.2:53911 ${CONFIRM:+--confirm "$CONFIRM"} >"$D/send.log" 2>&1; }
partial() { stat -c %s "$D"/r/received/*.partial 2>/dev/null || echo 0; }
compare() { cmp -s "$D/$1" "$D/r/received/$1" && pass "identical: $1" || fail "different or missing: $1"; }
receiver_failures() { grep -c 'Failed' "$D/r.log"; }
wait_partial() {
  while kill -0 $SPID 2>/dev/null && [ "$(partial)" -lt "$1" ]; do sleep 0.05; done
  kill -0 $SPID 2>/dev/null && [ "$(partial)" -ge "$1" ] || fail "the cut did not catch the send halfway"
}

echo "== slow, lossy link (40 ms round trip, 1% lost, 200 Mbit/s)"
conditions delay 20ms loss 1% rate 200mbit
head -c 60000000 /dev/urandom >"$D/perdas.bin"
t0=$SECONDS
send perdas.bin && pass "arrived in $((SECONDS - t0)) s" || fail "$(tail -n1 "$D/send.log")"
compare perdas.bin

echo "== short cut (5 s): the send survives"
conditions delay 5ms rate 100mbit
head -c 150000000 /dev/urandom >"$D/curto.bin"
before=$(receiver_failures)
send curto.bin &
SPID=$!
wait_partial 30000000
cut_link; sleep 5; restore_link
wait $SPID; rc=$?
[ $rc = 0 ] && pass "the send finished fine" || fail "code $rc: $(tail -n1 "$D/send.log")"
[ "$(receiver_failures)" = "$before" ] && pass "the receiver reported no failure" || fail "the receiver reported a failure"
compare curto.bin

echo "== long, silent cut: both sides give up, and resume"
head -c 150000000 /dev/urandom >"$D/longo.bin"
before=$(receiver_failures)
"$BINARY" --data "$D/e" send "$D/longo.bin" 10.9.9.2:53911 ${CONFIRM:+--confirm "$CONFIRM"} >"$D/send.log" 2>&1 &
SPID=$!
wait_partial 50000000
cut_link
t0=$SECONDS receiver='' sender=''
while [ $((SECONDS - t0)) -lt 150 ]; do
  [ -z "$receiver" ] && [ "$(receiver_failures)" -gt "$before" ] && receiver=$((SECONDS - t0))
  [ -z "$sender" ] && ! kill -0 $SPID 2>/dev/null && sender=$((SECONDS - t0))
  [ -n "$receiver" ] && [ -n "$sender" ] && break
  sleep 0.5
done
[ -n "$receiver" ] && pass "the receiver reported failure after $receiver s" || fail "the receiver kept waiting"
if [ -n "$sender" ]; then
  wait $SPID; rc=$?
  [ $rc = 1 ] && grep -q 'Failed' "$D/send.log" \
    && pass "the sender gave up after $sender s: $(grep -o 'Failed.*' "$D/send.log")" \
    || fail "the sender exited with $rc: $(tail -n1 "$D/send.log")"
else
  fail "the sender got stuck"; kill -9 $SPID
fi
restore_link; sleep 1
send longo.bin
grep -q 'Resuming' "$D/send.log" && pass "$(grep -o 'Resuming.*' "$D/send.log" | head -1)" || fail "did not resume: $(tail -n1 "$D/send.log")"
compare longo.bin

echo "== destination unreachable from the start"
cut_link
t0=$SECONDS
send perdas.bin; rc=$?
d=$((SECONDS - t0))
[ $rc = 1 ] && [ $d -ge 3 ] && [ $d -le 20 ] && pass "gave up after $d s (connect deadline)" || fail "code $rc after $d s"
restore_link

echo
[ $failures = 0 ] && echo "ALL GOOD" || echo "$failures checks failed"
[ $failures = 0 ]
