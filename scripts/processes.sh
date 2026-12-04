#!/usr/bin/env bash
# Transfers with real processes: sending, `kill -9` on each side in a loop,
# resuming, simultaneous sends and exit codes. Each file is compared by the
# SHA-256 on both sides. Exits with 1 if any check fails.
#
#   scripts/processes.sh                          # everything on this machine
#   scripts/processes.sh --remote HOST ADDRESS    # receiver on HOST, over SSH
#
# HOST is the name for `ssh`; ADDRESS is the IP through which the sender
# reaches it. The local binary is copied over, so both machines must have the
# same architecture. Variables: BINARY, PORT, MIB (size of the large file),
# NO_DISCOVERY=1 (where there is no multicast, as over Tailscale).
set -u

REMOTE='' ADDRESS=127.0.0.1
if [ "${1:-}" = --remote ]; then
  REMOTE=${2:?HOST missing} ADDRESS=${3:?ADDRESS missing}
fi
ROOT=$(cd "$(dirname "$0")/.." && pwd)
BINARY=${BINARY:-$ROOT/target/release/pombo}
PORT=${PORT:-53911}
MIB=${MIB:-$([ -n "$REMOTE" ] && echo 100 || echo 400)}
[ -x "$BINARY" ] || { echo "$BINARY missing: cargo build --release -p pombo-correio"; exit 2; }

D=$(mktemp -d /var/tmp/pombo-processos.XXXXXX)
failures=0
# A single SSH connection, reused: opening hundreds in a row fails now and then.
SSH=(-o BatchMode=yes -o ConnectTimeout=20 -o ControlMaster=auto
     -o "ControlPath=$D/ssh" -o ControlPersist=120)

# Runs a bash script on the receiving side (the other side may have another
# login shell, so the script goes through the input of `bash -s`).
there() {
  if [ -n "$REMOTE" ]; then
    ssh "${SSH[@]}" "$REMOTE" bash -s <<<"$1"
  else
    bash -c "$1"
  fi
}

if [ -n "$REMOTE" ]; then
  R=$(there 'mktemp -d /var/tmp/pombo-processos.XXXXXX') || { echo "no SSH to $REMOTE"; rm -rf "$D"; exit 2; }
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

# The receiver accepts the sender by the number it shows.
SENDER_NUM=$("$BINARY" --dados "$D/e" identidade | sed -n 's/^Número de segurança: //p')
start() {
  there "mkdir -p '$R'
      nohup '$PR' --dados '$R/dados' receber --porta $PORT --aceitar '$SENDER_NUM' >>'$R/log' 2>&1 </dev/null &
      echo \$! >'$R/pid'
      # Up to 30 s: on a new receiver, saving the identity waits for the disk,
      # and right after building (hundreds of MB still to write) 5 s has been seen.
      for _ in \$(seq 600); do ss -ltn | grep -q ':$PORT ' && exit 0; sleep 0.05; done
      exit 1" || { echo "the receiver did not start"; exit 2; }
}
kill_receiver() { there "kill -9 \$(cat '$R/pid') 2>/dev/null; while kill -0 \$(cat '$R/pid') 2>/dev/null; do sleep 0.05; done"; }
partial() { there "stat -c %s '$R'/dados/recebidos/*.parcial 2>/dev/null || echo 0" | head -n1; }
receiver_log() { there "cat '$R/log'"; }
delete_received() { there "rm -f '$R/dados/recebidos/$1'"; }

compare() {
  local here there_
  here=$(sha256sum <"$D/$1")
  there_=$(there "sha256sum <'$R/dados/recebidos/$1' 2>/dev/null")
  [ "$here" = "$there_" ] && pass "identical: $1" || fail "different or missing: $1"
}

send() { "$BINARY" --dados "$D/e" enviar "$D/$1" "$ADDRESS:$PORT" ${CONFIRM:+--confirmar "$CONFIRM"} >"$D/send.log" 2>&1; }

# Sends in the background and waits until the partial passes $2 bytes. `SPID`
# is the sender itself (not a subshell), so `kill -9` hits it.
send_until() {
  "$BINARY" --dados "$D/e" enviar "$D/$1" "$ADDRESS:$PORT" ${CONFIRM:+--confirmar "$CONFIRM"} >"$D/send.log" 2>&1 &
  SPID=$!
  while kill -0 $SPID 2>/dev/null && [ "$(partial)" -lt "$2" ]; do sleep 0.01; done
}

LARGE=$((MIB * 1048576))
head -c $LARGE /dev/urandom >"$D/grande.bin"
start
# The number the receiver shows: the one a person would compare.
CONFIRM=$(there "'$PR' --dados '$R/dados' identidade" | sed -n 's/^Número de segurança: //p')

echo "== simple send ($MIB MiB)"
t0=$(date +%s.%N)
send grande.bin; rc=$?
t1=$(date +%s.%N)
[ $rc = 0 ] && pass "$(awk "BEGIN{printf \"%.0f MB/s\", $LARGE/1e6/($t1-$t0)}") (manifest included)" || fail "code $rc"
compare grande.bin
delete_received grande.bin

echo "== kill -9 of the receiver, in a loop, and resume"
for round in 1 2 3 4 5; do
  send_until grande.bin $((round * LARGE / 7))
  kill_receiver
  wait $SPID; rc=$?
  b=$(partial)
  [ $rc = 1 ] && pass "round $round: partial with $b bytes, sender exited with 1" \
    || fail "round $round: the sender exited with $rc: $(tail -n1 "$D/send.log")"
  start
done
send grande.bin
grep -q 'A retomar' "$D/send.log" && pass "$(grep 'A retomar' "$D/send.log" | head -1 | sed 's/^ *//')" || fail "did not resume"
compare grande.bin
delete_received grande.bin

echo "== resume over a corrupted partial"
send_until grande.bin $((LARGE / 2))
kill_receiver; wait $SPID
there "f=\$(echo '$R'/dados/recebidos/*.parcial); printf 'XX' | dd of=\"\$f\" bs=1 seek=3000000 conv=notrunc status=none; head -c 12345 /dev/urandom >>\"\$f\""
start
send grande.bin
compare grande.bin
delete_received grande.bin

echo "== kill -9 of the sender and resume"
send_until grande.bin $((LARGE / 3))
kill -9 $SPID; wait $SPID 2>/dev/null; rc=$?
[ $rc = 137 ] || fail "the sender had already finished ($rc): the cut was not tested"
sleep 4
receiver_log | grep -q 'Falhou: a ligação a quem enviava caiu' && pass "the receiver said the connection dropped" || fail "the receiver did not notice the drop"
send grande.bin
compare grande.bin

echo "== two simultaneous sends, and the same name twice"
head -c 30000000 /dev/urandom >"$D/um ficheiro.bin"
head -c 30000000 /dev/urandom >"$D/outro: 23:04.bin"
send "um ficheiro.bin" & A=$!
send "outro: 23:04.bin" & B=$!
wait $A $B
compare "um ficheiro.bin"
compare "outro: 23:04.bin"
there "sha256sum <'$R/dados/recebidos/um ficheiro.bin'" >"$D/first"
head -c 1000000 /dev/urandom >"$D/um ficheiro.bin"
send "um ficheiro.bin"
[ "$(there "sha256sum <'$R/dados/recebidos/um ficheiro.bin'")" = "$(cat "$D/first")" ] \
  && [ "$(there "sha256sum <'$R/dados/recebidos/um ficheiro (1).bin'")" = "$(sha256sum <"$D/um ficheiro.bin")" ] \
  && pass "the second became «(1)» and the first stayed intact" || fail "same name"

echo "== exit codes"
"$BINARY" --dados "$D/e" enviar "$D/grande.bin" "$ADDRESS:1" ${CONFIRM:+--confirmar "$CONFIRM"} >/dev/null 2>&1; rc=$?
[ $rc = 1 ] && pass "closed port: 1" || fail "closed port: $rc"

if [ -z "${NO_DISCOVERY:-}" ]; then
  echo "== local network discovery and send by name"
  NAME=$(there 'cat /etc/hostname')
  head -c 1000000 /dev/urandom >"$D/por-nome.bin"
  "$BINARY" --dados "$D/e" enviar "$D/por-nome.bin" "$NAME" ${CONFIRM:+--confirmar "$CONFIRM"} >"$D/send.log" 2>&1; rc=$?
  [ $rc = 0 ] && compare por-nome.bin || fail "send by name: $(tail -n1 "$D/send.log")"
  there "'$PR' --dados '$R/dados' dispositivos" | grep -q ":$PORT" && fail "it listed itself" || pass "it does not list itself"
fi

echo
[ $failures = 0 ] && echo "ALL GOOD" || echo "$failures checks failed"
[ $failures = 0 ]
