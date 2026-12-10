#!/usr/bin/env bash
if [ "${1:-}" = --help ] || [ "${1:-}" = -h ]; then
  cat <<'HELP'
Transfers with real processes: sending, `kill -9` on each side in a loop,
resuming, simultaneous sends and exit codes. Each file is compared by the
SHA-256 on both sides. Exits with 1 if any check fails.

  scripts/processes.sh                          # everything on this machine
  scripts/processes.sh --remote HOST ADDRESS    # receiver on HOST, over SSH

HOST is the name for `ssh`; ADDRESS is the IP through which the sender
reaches it. The local binary is copied over, so both machines must have the
same architecture. Variables: BINARY, PORT (on this machine the receiver picks a
free one, read from its log; with --remote 53911, the port the firewall there
opens), MIB (size of the large file),
NO_DISCOVERY=1 (where there is no multicast, as over Tailscale).

Notes:
  - A single SSH connection, reused: opening hundreds in a row fails now and then.
  - Runs a bash script on the receiving side (the other side may have another
    login shell, so the script goes through the input of `bash -s`).
  - The receiver accepts the sender by the number it shows.
  - Up to 30 s: on a new receiver, saving the identity waits for the disk,
    and right after building (hundreds of MB still to write) 5 s has been seen.
  - Sends in the background and waits until the partial passes $2 bytes. `SPID`
    is the sender itself (not a subshell), so `kill -9` hits it.
  - The number the receiver shows: the one a person would compare.
HELP
  exit 0
fi
set -u

REMOTE='' ADDRESS=127.0.0.1
if [ "${1:-}" = --remote ]; then
  REMOTE=${2:?HOST missing} ADDRESS=${3:?ADDRESS missing}
fi
ROOT=$(cd "$(dirname "$0")/.." && pwd)
BINARY=${BINARY:-$ROOT/target/release/pombo}
PORT=${PORT:-$([ -n "$REMOTE" ] && echo 53911)}
MIB=${MIB:-$([ -n "$REMOTE" ] && echo 100 || echo 200)}
[ -x "$BINARY" ] || { echo "$BINARY missing: cargo build --release -p pombo-correio"; exit 2; }

D=$(mktemp -d /var/tmp/pombo-processes.XXXXXX)
failures=0
SSH=(-o BatchMode=yes -o ConnectTimeout=20 -o ControlMaster=auto
     -o "ControlPath=$D/ssh" -o ControlPersist=120)

there() {
  if [ -n "$REMOTE" ]; then
    ssh "${SSH[@]}" "$REMOTE" bash -s <<<"$1"
  else
    bash -c "$1"
  fi
}

if [ -n "$REMOTE" ]; then
  R=$(there 'mktemp -d /var/tmp/pombo-processes.XXXXXX') || { echo "no SSH to $REMOTE"; rm -rf "$D"; exit 2; }
  scp -q "${SSH[@]}" "$BINARY" "$REMOTE:$R/pombo" || { echo "could not copy the binary"; exit 2; }
  PR=$R/pombo
else
  R=$D/r PR=$BINARY
fi

cleanup() {
  there "[ -f '$R/pid' ] && kill -9 \$(cat '$R/pid') 2>/dev/null; rm -rf '$R'"
  [ -n "$REMOTE" ] && ssh "${SSH[@]}" -O exit "$REMOTE" 2>/dev/null
  rm -rf "$D"
}
trap cleanup EXIT

pass() { echo "  ok: $1"; }
fail() { echo "  FAILED: $1"; failures=$((failures + 1)); }

SENDER_NUM=$("$BINARY" --data "$D/e" identity | sed -n 's/^Safety number: //p')
start() {
  there "mkdir -p '$R'
      nohup '$PR' --data '$R/data' receive --port ${PORT:-0} --accept '$SENDER_NUM' >>'$R/log' 2>&1 </dev/null &
      echo \$! >'$R/pid'
      for _ in \$(seq 600); do
        if [ -n '$PORT' ]; then ss -ltn | grep -q ':$PORT ' && exit 0
        else grep -q 'Listening on port' '$R/log' && exit 0; fi
        sleep 0.05
      done
      exit 1" || { echo "the receiver did not start"; exit 2; }
  [ -n "$PORT" ] || PORT=$(there "sed -n 's/.*Listening on port \([0-9]*\).*/\1/p' '$R/log' | head -n1")
}
kill_receiver() { there "kill -9 \$(cat '$R/pid') 2>/dev/null; while kill -0 \$(cat '$R/pid') 2>/dev/null; do sleep 0.05; done"; }
partial() { there "stat -c %s '$R'/data/received/*.partial 2>/dev/null || echo 0" | head -n1; }
receiver_log() { there "cat '$R/log'"; }
delete_received() { there "rm -f '$R/data/received/$1'"; }

compare() {
  local here there_
  here=$(sha256sum <"$D/$1")
  there_=$(there "sha256sum <'$R/data/received/$1' 2>/dev/null")
  [ "$here" = "$there_" ] && pass "identical: $1" || fail "different or missing: $1"
}

send() { "$BINARY" --data "$D/e" send "$D/$1" "$ADDRESS:$PORT" ${CONFIRM:+--confirm "$CONFIRM"} >"$D/send.log" 2>&1; }

send_until() {
  "$BINARY" --data "$D/e" send "$D/$1" "$ADDRESS:$PORT" ${CONFIRM:+--confirm "$CONFIRM"} >"$D/send.log" 2>&1 &
  SPID=$!
  while kill -0 $SPID 2>/dev/null && [ "$(partial)" -lt "$2" ]; do sleep 0.01; done
}

LARGE=$((MIB * 1048576))
head -c $LARGE /dev/urandom >"$D/large.bin"
start
CONFIRM=$(there "'$PR' --data '$R/data' identity" | sed -n 's/^Safety number: //p')

echo "== simple send ($MIB MiB)"
t0=$(date +%s.%N)
send large.bin; rc=$?
t1=$(date +%s.%N)
[ $rc = 0 ] && pass "$(awk "BEGIN{printf \"%.0f MB/s\", $LARGE/1e6/($t1-$t0)}") (manifest included)" || fail "code $rc"
compare large.bin
delete_received large.bin

echo "== kill -9 of the receiver, in a loop, and resume"
for round in 1 2 3 4 5; do
  send_until large.bin $((round * LARGE / 7))
  kill_receiver
  wait $SPID; rc=$?
  b=$(partial)
  [ $rc = 1 ] && pass "round $round: partial with $b bytes, sender exited with 1" \
    || fail "round $round: the sender exited with $rc: $(tail -n1 "$D/send.log")"
  start
done
send large.bin
grep -q 'Resuming' "$D/send.log" && pass "$(grep 'Resuming' "$D/send.log" | head -1 | sed 's/^ *//')" || fail "did not resume"
compare large.bin
delete_received large.bin

echo "== resume over a corrupted partial"
send_until large.bin $((LARGE / 2))
kill_receiver; wait $SPID
there "f=\$(echo '$R'/data/received/*.partial); printf 'XX' | dd of=\"\$f\" bs=1 seek=3000000 conv=notrunc status=none; head -c 12345 /dev/urandom >>\"\$f\""
start
send large.bin
compare large.bin
delete_received large.bin

echo "== kill -9 of the sender and resume"
send_until large.bin $((LARGE / 3))
kill -9 $SPID; wait $SPID 2>/dev/null; rc=$?
[ $rc = 137 ] || fail "the sender had already finished ($rc): the cut was not tested"
dropped=''
for _ in $(seq 300); do receiver_log | grep -q 'Failed: the connection to the sender dropped' && { dropped=1; break; }; sleep 0.1; done
[ -n "$dropped" ] && pass "the receiver said the connection dropped" || fail "the receiver did not notice the drop"
send large.bin
compare large.bin

echo "== two simultaneous sends, and the same name twice"
head -c 30000000 /dev/urandom >"$D/a file.bin"
head -c 30000000 /dev/urandom >"$D/other: 23:04.bin"
send "a file.bin" & A=$!
send "other: 23:04.bin" & B=$!
wait $A $B
compare "a file.bin"
compare "other: 23:04.bin"
there "sha256sum <'$R/data/received/a file.bin'" >"$D/first"
head -c 1000000 /dev/urandom >"$D/a file.bin"
send "a file.bin"
[ "$(there "sha256sum <'$R/data/received/a file.bin'")" = "$(cat "$D/first")" ] \
  && [ "$(there "sha256sum <'$R/data/received/a file (1).bin'")" = "$(sha256sum <"$D/a file.bin")" ] \
  && pass "the second became «(1)» and the first stayed intact" || fail "same name"

echo "== exit codes"
"$BINARY" --data "$D/e" send "$D/large.bin" "$ADDRESS:1" ${CONFIRM:+--confirm "$CONFIRM"} >/dev/null 2>&1; rc=$?
[ $rc = 1 ] && pass "closed port: 1" || fail "closed port: $rc"

if [ -z "${NO_DISCOVERY:-}" ]; then
  echo "== local network discovery and send by name"
  NAME=$(there 'cat /etc/hostname')
  head -c 1000000 /dev/urandom >"$D/by-name.bin"
  "$BINARY" --data "$D/e" send "$D/by-name.bin" "$NAME" ${CONFIRM:+--confirm "$CONFIRM"} >"$D/send.log" 2>&1; rc=$?
  [ $rc = 0 ] && compare by-name.bin || fail "send by name: $(tail -n1 "$D/send.log")"
  there "'$PR' --data '$R/data' devices" | grep -F "$NAME" | grep -q ":$PORT" && fail "it listed itself" || pass "it does not list itself"
fi

echo
[ $failures = 0 ] && echo "ALL GOOD" || echo "$failures checks failed"
[ $failures = 0 ]
