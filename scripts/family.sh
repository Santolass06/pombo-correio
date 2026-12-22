#!/usr/bin/env bash
if [ "${1:-}" = --help ] || [ "${1:-}" = -h ]; then
  cat <<'HELP'
`pombo family` with the real binary, driven like a person: reads the code
it shows, answers the groups it asks for, picks passwords, recovers the root
from paper and from the file. Exits with 1 if any check fails.

  scripts/family.sh          # needs target/release/pombo (BINARY changes it) and pombo-relay beside it
  KEEP=1 scripts/family.sh   # leaves the run's folder, to look at it

Notes:
  - The background receivers die with the run, however it goes.
  - Reads the background process's output until the pattern shows up (the
    questions do not end in a newline, so it reads in chunks). Everything stays
    in $output.
  - Answers and forgets what was already read: the next question is another one.
  - The 14-group code the process showed, in order.
  - A wrong group does not pass and the same one is asked again.
  - A whole smudged group is put back by the parity; four groups smudged are refused.
  - Unable to write a single byte, the process dies halfway through saving: the
    final name must not appear, not even empty.
  - The other admin's key, as `status` shows it.
  - Waits for a background process to write the pattern to its log.
  - The binary, not the function: $! must be the listening process's.
  - a changes the validity; n learns it after sending a file to it.
  - Two entries: the validity and the presence it signed when starting the receiver.
HELP
  exit 0
fi
set -u

ROOT=$(cd "$(dirname "$0")/.." && pwd)
BINARY=${BINARY:-$ROOT/target/release/pombo}
[ -x "$BINARY" ] || { echo "$BINARY missing: cargo build --release -p pombo-correio"; exit 2; }
RELAY=${RELAY:-$(dirname "$BINARY")/pombo-relay}
[ -x "$RELAY" ] || { echo "$RELAY missing: cargo build --release -p pombo-relay"; exit 2; }

D=$(mktemp -d /var/tmp/pombo-family.XXXXXX)
background=()
trap '[ ${#background[@]} -gt 0 ] && kill "${background[@]}" 2>/dev/null; [ -n "${KEEP:-}" ] && echo "$D" || rm -rf "$D"' EXIT
failures=0
pass() { echo "  ok: $1"; }
fail() { echo "  FAILED: $1"; failures=$((failures + 1)); }
pombo() { "$BINARY" --data "$D/$1" "${@:2}"; }

output=''
expect() {
  local chunk end=$((SECONDS + 30))
  until [[ $output =~ $1 ]]; do
    [ $SECONDS -lt $end ] || { echo "  (waiting for «$1», got:)"; echo "$output" | tail -n5; return 1; }
    chunk=''
    IFS= read -r -t 0.2 -N 4096 chunk <&"${P[0]}"
    output+=$chunk
  done
}
answer() { output=''; printf '%s\n' "$1" >&"${P[1]}"; }
QUESTION='type group ([0-9]+) \(empty gives up\): $'
SUGGESTION=$'away from the file\\):\n +([a-z-]+)\n'

code() { grep -oE '^ +[0-9]+ [0-9A-Z]{5}( |$).*' <<<"$output" | grep -oE '[0-9A-Z]{5}' | head -n14 | tr '\n' ' '; }

echo "== create the family, confirming the paper and saving the file"
coproc P { pombo a family create --file "$D/root.pombo" 2>&1; }
pid=$P_PID
expect "$QUESTION" || fail "did not ask for the first group"
read -ra GROUPS_ <<<"$(code)"
[ ${#GROUPS_[@]} = 14 ] && pass "showed 14 groups" || fail "showed ${#GROUPS_[@]} groups"
n=${BASH_REMATCH[1]}
answer "${GROUPS_[$(( n % 14 ))]}"
expect "It does not match group $n.*group $n \\(empty gives up\\): \$" && pass "wrong group refused" || fail "accepted a wrong group"
answer "$(tr 'A-Z' 'a-z' <<<"${GROUPS_[$((n - 1))]}")"
expect "$QUESTION" || fail "did not ask for the second group"
n=${BASH_REMATCH[1]}
answer "${GROUPS_[$((n - 1))]}"
expect "$SUGGESTION" || fail "did not suggest a password"
SUGGESTED=${BASH_REMATCH[1]}
expect 'Enter to use the suggested one\): $' && answer ''
expect 'again: $' && answer "$SUGGESTED"
expect 'Family created' && pass "family created" || fail "did not create the family"
wait $pid; rc=$?
[ $rc = 0 ] && pass "exited with 0" || fail "exited with $rc"
for f in a/family.json a/admin-key root.pombo; do
  [ "$(stat -c %a "$D/$f" 2>/dev/null)" = 600 ] && pass "$f owner-only" || fail "$f: $(stat -c %a "$D/$f" 2>&1)"
done
CODE="${GROUPS_[*]}"

echo "== status"
pombo a family status | grep -q 'Admins' && pass "shows the family" || fail "status: $(pombo a family status)"
pombo a family create </dev/null >/dev/null 2>&1 && fail "created a second family" || pass "does not create over it"

echo "== the root from paper"
pombo a family root <<<"$CODE" | grep -q 'It matches' && pass "the paper checks out" || fail "the paper did not check out"
SMUDGED=$(sed "s/${GROUPS_[4]}/QQQQQ/" <<<"$CODE")
pombo a family root <<<"$SMUDGED" | grep -q 'It matches' && pass "a smudged group put back" || fail "a smudged group was not put back"
WORSE=$(sed -e "s/${GROUPS_[3]}/QQQQQ/" -e "s/${GROUPS_[4]}/QQQQQ/" -e "s/${GROUPS_[5]}/QQQQQ/" -e "s/${GROUPS_[6]}/QQQQQ/" <<<"$CODE")
err=$(pombo a family root <<<"$WORSE" 2>&1); rc=$?
[ $rc != 0 ] && grep -q 'too many letters are wrong' <<<"$err" && pass "four smudged groups refused" || fail "four smudged groups: $rc $err"

echo "== the root from the file, and exporting"
printf 'wrong-entirely\n' | pombo a family root --file "$D/root.pombo" 2>&1 | grep -q 'wrong password' \
  && pass "wrong password refused" || fail "wrong password got through"
NEW='abacus zoology mantis drizzle pouch'
printf '%s\n' "$SUGGESTED" "short" "$NEW" "$NEW" \
  | pombo a family root --file "$D/root.pombo" --export "$D/other.pombo" >"$D/exp.log" 2>&1
grep -q 'That one will not do' "$D/exp.log" && pass "weak password refused" || fail "accepted a weak one"
grep -q 'root saved in' "$D/exp.log" && pass "exported" || fail "export: $(tail -n2 "$D/exp.log")"
printf '%s\n' "$NEW" | pombo a family root --file "$D/other.pombo" | grep -q 'It matches' \
  && pass "the export opens with the new password" || fail "the export does not open"
before=$(sha256sum "$D/root.pombo")
printf '%s\n' "$NEW" "$NEW" | pombo a family root --file "$D/other.pombo" --export "$D/root.pombo" >/dev/null 2>&1 \
  && fail "exported over a file" || pass "does not export over a file"
[ "$(sha256sum "$D/root.pombo")" = "$before" ] && pass "the old file stayed intact" || fail "the old file changed"

echo "== another family, and giving up"
coproc P { pombo b family create 2>&1; }
pid=$P_PID
expect "$QUESTION" && answer ''
wait $pid; rc=$?
[ $rc != 0 ] && [ ! -e "$D/b/family.json" ] && [ ! -e "$D/b/admin-key" ] \
  && pass "giving up saves nothing" || fail "giving up: $rc"
output=''
coproc P { pombo b family create 2>&1; }
pid=$P_PID
expect "$QUESTION"
read -ra OTHERS <<<"$(code)"
answer "${OTHERS[$((BASH_REMATCH[1] - 1))]}"
expect "$QUESTION"
answer "${OTHERS[$((BASH_REMATCH[1] - 1))]}"
expect 'Family created' || fail "did not create the second family"
wait $pid
pombo b family root --file "$D/root.pombo" </dev/null 2>&1 | grep -q 'another family' \
  && pass "another family's file refused without asking for a password" || fail "accepted another family's file"
pombo b family root <<<"$CODE" 2>&1 | grep -q 'another family' \
  && pass "another family's paper refused" || fail "accepted another family's paper"

echo "== broken files, FIFO and interrupted write"
mkdir -p "$D/z" && echo junk >"$D/z/family.json"
pombo z family create --file "$D/z.pombo" </dev/null >/dev/null 2>&1
[ ! -e "$D/z.pombo" ] && [ ! -e "$D/z/admin-key" ] \
  && pass "with a broken family.json it neither shows nor saves a root" || fail "saved the root of a family that does not exist"
mkfifo "$D/fifo.pombo"
timeout 5 "$BINARY" --data "$D/a" family root --file "$D/fifo.pombo" </dev/null >/dev/null 2>&1; rc=$?
[ $rc != 124 ] && [ $rc != 0 ] && pass "a FIFO in place of the file is refused without hanging" || fail "FIFO: $rc"
{ printf '%s\n' "$NEW" "$NEW" "$NEW" \
  | (ulimit -f 0 -c 0; "$BINARY" --data "$D/a" family root --file "$D/other.pombo" --export "$D/cortado.pombo") >/dev/null 2>&1; } 2>/dev/null
[ ! -e "$D/cortado.pombo" ] && pass "an interrupted write does not leave an empty backup" || fail "$(stat -c %s "$D/cortado.pombo") bytes left under the final name"

echo "== admins (the list goes from one device to the other by copy; the exchange belongs to the enrollment branch)"
copy() { mkdir -p "$D/$2" && cp "$D/$1/family.json" "$D/$2/family.json"; }
other_key() { pombo "$1" family status | awk '/Admins:/{f=1;next} /^  [^ ]/{f=0} f && !/this device/ {print $NF}' | head -n1; }
ME=$(pombo a family status | awk '/this device/ {print $(NF-2); exit}')
pombo a family remove "$ME" 2>&1 | grep -q 'last admin' && pass "the last one is not removed" || fail "removed the last one"
pombo a family appoint <<<"$CODE" 2>&1 | grep -q 'already an admin' && pass "does not appoint one who already is" || fail "appointed again"
copy a c
pombo c family appoint <<<"$CODE" | grep -q 'is an admin' && pass "the other device appoints itself with the root" || fail "appointing failed"
copy c a
C=$(other_key a)
[ -n "$C" ] && pass "two admins" || fail "cannot see the second admin"
pombo a family remove "$C" | grep -q '48 h' && pass "removal request" || fail "request failed"
pombo a family remove "$C" 2>&1 | grep -q 'already a request' && pass "repeated request refused" || fail "repeated the request"
pombo a family status | grep -q 'applies in 48 h' && pass "status shows the wait" || fail "status: $(pombo a family status)"
copy a c
pombo c family status | grep -q 'It is against this device' && pass "the target sees the request" || fail "the target does not see it"
pombo c family cancel | grep -q 'Cancelled' && pass "the target cancels" || fail "cancelling failed"
pombo c family status | grep -q ': cancelled' && pass "it stays cancelled" || fail "did not stay cancelled"
copy c a
pombo a family remove "$C" --root <<<"$CODE" | grep -q 'is no longer an admin' \
  && pass "the root removes at once" || fail "the root did not remove"
[ -z "$(other_key a)" ] && pass "only one admin left" || fail "the removed one is still there"

echo "== revoke, validity and log"
pombo a family revoke nobody 2>&1 | grep -q 'there is no member' && pass "revoking a non-member is refused" || fail "revoked an unknown one"
pombo a family validity 7 2>&1 | grep -q 'the validity is 30, 90, 365' && pass "validity outside the options is refused" || fail "accepted 7 days"
pombo a family validity 365 | grep -q 'Validity changed' && pass "validity changed" || fail "validity failed"
pombo a family validity 365 2>&1 | grep -qi 'already' && pass "the same validity again is refused" || fail "repeated the validity"
LOG=$(pombo a family log)
head -n1 <<<"$LOG" | grep -q 'changed the validity to 365 days' && pass "the log starts with the most recent" || fail "log: $LOG"
grep -q 'the root removed' <<<"$LOG" && grep -q 'cancelled the request against' <<<"$LOG" \
  && pass "the log has the removal and the cancellation" || fail "log: $LOG"
grep -qE '^[0-9]{4}-[0-9]{2}-[0-9]{2}  ' <<<"$LOG" && pass "each line has the date" || fail "log without dates"

echo "== FIFO as family.json, and repair"
mkdir -p "$D/f" && "$BINARY" --data "$D/f" identity >/dev/null && mkfifo "$D/f/family.json"
timeout 5 "$BINARY" --data "$D/f" family status >/dev/null 2>&1; rc=$?
[ $rc != 124 ] && pass "a FIFO as family.json does not hang" || fail "stuck on the FIFO"
copy a r
python3 -I - "$D/r/family.json" <<'PY'
import json, sys
p = sys.argv[1]
g = json.load(open(p))
a = next(a for a in g["list"]["entries"] if '"validity"' in a["body"])
a["signature"] = ("1" if a["signature"][0] == "0" else "0") + a["signature"][1:]
json.dump(g, open(p, "w"))
PY
pombo r family status 2>&1 | grep -q 'pombo family repair' && pass "the warning says how to repair" || fail "the warning does not say the way out"
pombo r family repair | grep -q 'Repaired' && ls "$D/r"/family.json.broken-* >/dev/null 2>&1 \
  && pass "repair keeps the copy and saves what is valid" || fail "repair failed"
! pombo r family status 2>&1 | grep -q 'do not apply' && pass "after repairing there is no warning" || fail "the warning remains"
pombo r family repair 2>&1 | grep -q 'nothing to repair' && pass "repairing again does nothing" || fail "repaired twice"

echo "== enroll by invitation and exchange the list (two pombo on loopback)"
free_port() { python3 -I -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])'; }
number() { pombo "$1" identity | sed -n 's/^Safety number: //p'; }
in_log() { for _ in $(seq 100); do grep -q "$2" "$1" && return 0; sleep 0.1; done; return 1; }
NUM_A=$(number a); NUM_N=$(number n)
PN=$(free_port)
"$BINARY" --data "$D/n" receive --port "$PN" --join "$NUM_A" >"$D/n.log" 2>&1 & pid_n=$!; background+=($pid_n)
in_log "$D/n.log" 'Listening' || fail "n's receiver did not start"
pombo a family enroll "127.0.0.1:$PN" >"$D/i.log" 2>&1; rc=$?
[ $rc = 3 ] && grep -q -- "--confirm \"$NUM_N\"" "$D/i.log" \
  && pass "without confirming the number, it shows it and does not enroll" || fail "enroll without confirming: rc=$rc $(tail -n2 "$D/i.log")"
pombo a family enroll "127.0.0.1:$PN" --confirm "$NUM_N" >"$D/i.log" 2>&1
grep -q 'invitation was delivered' "$D/i.log" \
  && pass "enrolled and invited" || fail "the invitation did not go out"
in_log "$D/n.log" 'Joined family' && pass "n accepted the invitation by a's number" || fail "n did not join: $(tail -n3 "$D/n.log")"
[ -f "$D/n/family-root" ] && pass "n pinned the root" || fail "no family-root in n"
pombo a family enroll "127.0.0.1:$PN" --confirm "$NUM_N" >/dev/null 2>&1; rc=$?
[ $rc = 5 ] && pass "another invitation: already in a family" || fail "repeated invitation: rc=$rc"
kill $pid_n; wait $pid_n 2>/dev/null
pombo a family validity 90 >/dev/null
PA=$(free_port)
"$BINARY" --data "$D/a" receive --port "$PA" >"$D/a.log" 2>&1 & pid_a=$!; background+=($pid_a)
in_log "$D/a.log" 'Listening' || fail "a's receiver did not start"
head -c 100000 /dev/urandom >"$D/um.bin"
pombo n send "$D/um.bin" "127.0.0.1:$PA" --confirm "$NUM_A" >"$D/e.log" 2>&1 \
  && pass "n, a member, sends to a without accepting it by hand" || fail "the send failed: $(tail -n2 "$D/e.log")"
grep -q 'Family list: 2 new acts' "$D/e.log" && pass "the exchange brought the new validity and the presence" || fail "no exchange: $(tail -n2 "$D/e.log")"
LOG=$(pombo n family log)
head -n1 <<<"$LOG" | grep -q 'validity to 90 days' && pass "n's log already has it" || fail "n does not have the new validity"
kill $pid_a; wait $pid_a 2>/dev/null

echo "== the family's relay: n leaves a file for a, which is off"
PR=$(free_port)
CODE=$(pombo a family status | sed -n 's/.*pombo-relay --family //p')
"$RELAY" --not-announced --dir "$D/relay" --port "$PR" --listen 127.0.0.1 --family "$CODE" >"$D/relay.log" 2>&1 & background+=($!)
in_log "$D/relay.log" 'Safety number' || fail "the relay did not start: $(tail -n2 "$D/relay.log")"
NUM_R=$(sed -n 's/^ *Safety number: //p' "$D/relay.log")
pombo a family relay "127.0.0.1:$PR" >"$D/c.log" 2>&1; rc=$?
[ $rc = 3 ] && grep -qF "$NUM_R" "$D/c.log" && pass "without confirming the relay's number, it shows it and changes nothing" || fail "relay without confirming: rc=$rc"
grep -q 'uses the relay' <<<"$(pombo a family relay "127.0.0.1:$PR" --confirm "$NUM_R")" && pass "a chose the relay" || fail "a could not choose the relay"
"$BINARY" --data "$D/a" receive --port "$PA" >"$D/a.log" 2>&1 & pid_a=$!; background+=($pid_a)
in_log "$D/a.log" 'Listening' || fail "a's receiver did not start again"
pombo n send "$D/um.bin" "127.0.0.1:$PA" >/dev/null 2>&1
grep -q "Relay: 127.0.0.1:$PR" <<<"$(pombo n family status)" && pass "n learned the relay from the list" || fail "n does not know the relay"
in_log "$D/relay/keys.json" 'identity' && pass "the relay took a's key: it knows the family" || fail "a's key never reached the relay"
kill $pid_a; wait $pid_a 2>/dev/null
head -c 700000 /dev/urandom >"$D/away.bin"
pombo n send "$D/away.bin" "$NUM_A" >"$D/e.log" 2>&1; rc=$?
[ $rc = 0 ] && grep -q 'Leaving it at the relay' "$D/e.log" && pass "a is off: n left the file at the relay, with no address and no question" || fail "not left at the relay: rc=$rc $(tail -n3 "$D/e.log")"
"$BINARY" --data "$D/a" receive --port "$PA" >"$D/a.log" 2>&1 & background+=($!)
in_log "$D/a.log" 'away.bin' && for _ in $(seq 100); do [ -f "$D/a/received/away.bin" ] && break; sleep 0.1; done
cmp -s "$D/away.bin" "$D/a/received/away.bin" && pass "a came back and collected it, byte for byte" || fail "the file did not arrive: $(tail -n3 "$D/a.log")"

echo
[ $failures = 0 ] && echo "ALL GOOD" || echo "$failures checks failed"
[ $failures = 0 ]
