#!/usr/bin/env bash
# `pombo familia` with the real binary, driven like a person: reads the code
# it shows, answers the groups it asks for, picks passwords, recovers the root
# from paper and from the file. Exits with 1 if any check fails.
#
#   scripts/family.sh          # needs target/release/pombo (BINARY changes it)
#   KEEP=1 scripts/family.sh   # leaves the run's folder, to look at it
set -u

ROOT=$(cd "$(dirname "$0")/.." && pwd)
BINARY=${BINARY:-$ROOT/target/release/pombo}
[ -x "$BINARY" ] || { echo "$BINARY missing: cargo build --release -p pombo-correio"; exit 2; }

D=$(mktemp -d /var/tmp/pombo-familia.XXXXXX)
# The background receivers die with the run, however it goes.
background=()
trap '[ ${#background[@]} -gt 0 ] && kill "${background[@]}" 2>/dev/null; [ -n "${KEEP:-}" ] && echo "$D" || rm -rf "$D"' EXIT
failures=0
pass() { echo "  ok: $1"; }
fail() { echo "  FAILED: $1"; failures=$((failures + 1)); }
pombo() { "$BINARY" --dados "$D/$1" "${@:2}"; }

# Reads the background process's output until the pattern shows up (the
# questions do not end in a newline, so it reads in chunks). Everything stays
# in $output.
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
# Answers and forgets what was already read: the next question is another one.
answer() { output=''; printf '%s\n' "$1" >&"${P[1]}"; }
QUESTION='escreve o grupo ([0-9]+) \(vazio desiste\): $'
SUGGESTION=$'longe do ficheiro\\):\n +([a-z-]+)\n'

# The 14-group code the process showed, in order.
code() { grep -oE '^ +[0-9]+ [0-9A-Z]{5}( |$).*' <<<"$output" | grep -oE '[0-9A-Z]{5}' | head -n14 | tr '\n' ' '; }

echo "== create the family, confirming the paper and saving the file"
coproc P { pombo a familia criar --ficheiro "$D/raiz.pombo" 2>&1; }
pid=$P_PID
expect "$QUESTION" || fail "did not ask for the first group"
read -ra GROUPS_ <<<"$(code)"
[ ${#GROUPS_[@]} = 14 ] && pass "showed 14 groups" || fail "showed ${#GROUPS_[@]} groups"
n=${BASH_REMATCH[1]}
# A wrong group does not pass and the same one is asked again.
answer "${GROUPS_[$(( n % 14 ))]}"
expect "Não confere com o grupo $n.*grupo $n \\(vazio desiste\\): \$" && pass "wrong group refused" || fail "accepted a wrong group"
answer "$(tr 'A-Z' 'a-z' <<<"${GROUPS_[$((n - 1))]}")"
expect "$QUESTION" || fail "did not ask for the second group"
n=${BASH_REMATCH[1]}
answer "${GROUPS_[$((n - 1))]}"
expect "$SUGGESTION" || fail "did not suggest a password"
SUGGESTED=${BASH_REMATCH[1]}
expect 'Enter para usar a sugerida\): $' && answer ''
expect 'outra vez: $' && answer "$SUGGESTED"
expect 'Família criada' && pass "family created" || fail "did not create the family"
wait $pid; rc=$?
[ $rc = 0 ] && pass "exited with 0" || fail "exited with $rc"
for f in a/familia.json a/administracao raiz.pombo; do
  [ "$(stat -c %a "$D/$f" 2>/dev/null)" = 600 ] && pass "$f owner-only" || fail "$f: $(stat -c %a "$D/$f" 2>&1)"
done
CODE="${GROUPS_[*]}"

echo "== status"
pombo a familia estado | grep -q 'Administradores' && pass "shows the family" || fail "status: $(pombo a familia estado)"
pombo a familia criar </dev/null >/dev/null 2>&1 && fail "created a second family" || pass "does not create over it"

echo "== the root from paper"
pombo a familia raiz <<<"$CODE" | grep -q 'Confere' && pass "the paper checks out" || fail "the paper did not check out"
# One swapped letter in group 5 names the group (or, 1 time in 32, says there is an error).
G5=${GROUPS_[4]}; T=$([ "${G5:0:1}" = A ] && echo B || echo A)${G5:1}
SWAPPED=$(sed "s/$G5/$T/" <<<"$CODE")
err=$(pombo a familia raiz <<<"$SWAPPED" 2>&1); rc=$?
[ $rc != 0 ] && grep -qE 'grupo 5|mais de uma' <<<"$err" && pass "swapped letter caught" || fail "swapped letter: $rc $err"

echo "== the root from the file, and exporting"
printf 'errada-de-todo\n' | pombo a familia raiz --ficheiro "$D/raiz.pombo" 2>&1 | grep -q 'palavra-passe errada' \
  && pass "wrong password refused" || fail "wrong password got through"
NEW='abacus zoology mantis drizzle pouch'
printf '%s\n' "$SUGGESTED" "curta" "$NEW" "$NEW" \
  | pombo a familia raiz --ficheiro "$D/raiz.pombo" --exportar "$D/outra.pombo" >"$D/exp.log" 2>&1
grep -q 'Essa não serve' "$D/exp.log" && pass "weak password refused" || fail "accepted a weak one"
grep -q 'gravada' "$D/exp.log" && pass "exported" || fail "export: $(tail -n2 "$D/exp.log")"
printf '%s\n' "$NEW" | pombo a familia raiz --ficheiro "$D/outra.pombo" | grep -q 'Confere' \
  && pass "the export opens with the new password" || fail "the export does not open"
before=$(sha256sum "$D/raiz.pombo")
printf '%s\n' "$NEW" "$NEW" | pombo a familia raiz --ficheiro "$D/outra.pombo" --exportar "$D/raiz.pombo" >/dev/null 2>&1 \
  && fail "exported over a file" || pass "does not export over a file"
[ "$(sha256sum "$D/raiz.pombo")" = "$before" ] && pass "the old file stayed intact" || fail "the old file changed"

echo "== another family, and giving up"
coproc P { pombo b familia criar 2>&1; }
pid=$P_PID
expect "$QUESTION" && answer ''
wait $pid; rc=$?
[ $rc != 0 ] && [ ! -e "$D/b/familia.json" ] && [ ! -e "$D/b/administracao" ] \
  && pass "giving up saves nothing" || fail "giving up: $rc"
output=''
coproc P { pombo b familia criar 2>&1; }
pid=$P_PID
expect "$QUESTION"
read -ra OTHERS <<<"$(code)"
answer "${OTHERS[$((BASH_REMATCH[1] - 1))]}"
expect "$QUESTION"
answer "${OTHERS[$((BASH_REMATCH[1] - 1))]}"
expect 'Família criada' || fail "did not create the second family"
wait $pid
pombo b familia raiz --ficheiro "$D/raiz.pombo" </dev/null 2>&1 | grep -q 'outra família' \
  && pass "another family's file refused without asking for a password" || fail "accepted another family's file"
pombo b familia raiz <<<"$CODE" 2>&1 | grep -q 'outra família' \
  && pass "another family's paper refused" || fail "accepted another family's paper"

echo "== broken files, FIFO and interrupted write"
mkdir -p "$D/z" && echo lixo >"$D/z/familia.json"
pombo z familia criar --ficheiro "$D/z.pombo" </dev/null >/dev/null 2>&1
[ ! -e "$D/z.pombo" ] && [ ! -e "$D/z/administracao" ] \
  && pass "with a broken familia.json it neither shows nor saves a root" || fail "saved the root of a family that does not exist"
mkfifo "$D/fifo.pombo"
timeout 5 "$BINARY" --dados "$D/a" familia raiz --ficheiro "$D/fifo.pombo" </dev/null >/dev/null 2>&1; rc=$?
[ $rc != 124 ] && [ $rc != 0 ] && pass "a FIFO in place of the file is refused without hanging" || fail "FIFO: $rc"
# Unable to write a single byte, the process dies halfway through saving: the
# final name must not appear, not even empty.
{ printf '%s\n' "$NEW" "$NEW" "$NEW" \
  | (ulimit -f 0 -c 0; "$BINARY" --dados "$D/a" familia raiz --ficheiro "$D/outra.pombo" --exportar "$D/cortado.pombo") >/dev/null 2>&1; } 2>/dev/null
[ ! -e "$D/cortado.pombo" ] && pass "an interrupted write does not leave an empty backup" || fail "$(stat -c %s "$D/cortado.pombo") bytes left under the final name"

echo "== admins (the list goes from one device to the other by copy; the exchange belongs to the enrollment branch)"
copy() { mkdir -p "$D/$2" && cp "$D/$1/familia.json" "$D/$2/familia.json"; }
# The other admin's key, as `estado` shows it.
other_key() { pombo "$1" familia estado | awk '/Administradores:/{f=1;next} /^  [^ ]/{f=0} f && !/este aparelho/ {print $NF}' | head -n1; }
ME=$(pombo a familia estado | awk '/este aparelho/ {print $(NF-2); exit}')
pombo a familia retirar "$ME" 2>&1 | grep -q 'último' && pass "the last one is not removed" || fail "removed the last one"
pombo a familia nomear <<<"$CODE" 2>&1 | grep -q 'já é administrador' && pass "does not appoint one who already is" || fail "appointed again"
copy a c
pombo c familia nomear <<<"$CODE" | grep -q 'é administrador' && pass "the other device appoints itself with the root" || fail "appointing failed"
copy c a
C=$(other_key a)
[ -n "$C" ] && pass "two admins" || fail "cannot see the second admin"
pombo a familia retirar "$C" | grep -q '48 h' && pass "removal request" || fail "request failed"
pombo a familia retirar "$C" 2>&1 | grep -q 'já há um pedido' && pass "repeated request refused" || fail "repeated the request"
pombo a familia estado | grep -q 'vale daqui a 48 h' && pass "status shows the wait" || fail "status: $(pombo a familia estado)"
copy a c
pombo c familia estado | grep -q 'É contra este aparelho' && pass "the target sees the request" || fail "the target does not see it"
pombo c familia cancelar | grep -q 'Cancelado' && pass "the target cancels" || fail "cancelling failed"
pombo c familia estado | grep -q ': cancelado' && pass "it stays cancelled" || fail "did not stay cancelled"
copy c a
pombo a familia retirar "$C" --raiz <<<"$CODE" | grep -q 'deixou de ser administrador' \
  && pass "the root removes at once" || fail "the root did not remove"
[ -z "$(other_key a)" ] && pass "only one admin left" || fail "the removed one is still there"

echo "== revoke, validity and log"
pombo a familia revogar ninguem 2>&1 | grep -q 'não há nenhum membro' && pass "revoking a non-member is refused" || fail "revoked an unknown one"
pombo a familia validade 7 2>&1 | grep -q 'a validade é 30, 90, 365' && pass "validity outside the options is refused" || fail "accepted 7 days"
pombo a familia validade 365 | grep -q 'mudada' && pass "validity changed" || fail "validity failed"
pombo a familia validade 365 2>&1 | grep -qi 'já' && pass "the same validity again is refused" || fail "repeated the validity"
LOG=$(pombo a familia registo)
head -n1 <<<"$LOG" | grep -q 'mudou a validade para 365 dias' && pass "the log starts with the most recent" || fail "log: $LOG"
grep -q 'a raiz retirou' <<<"$LOG" && grep -q 'cancelou o pedido contra' <<<"$LOG" \
  && pass "the log has the removal and the cancellation" || fail "log: $LOG"
grep -qE '^[0-9]{4}-[0-9]{2}-[0-9]{2}  ' <<<"$LOG" && pass "each line has the date" || fail "log without dates"

echo "== FIFO as familia.json, and repair"
mkdir -p "$D/f" && mkfifo "$D/f/familia.json"
timeout 5 "$BINARY" --dados "$D/f" familia estado >/dev/null 2>&1; rc=$?
[ $rc != 124 ] && pass "a FIFO as familia.json does not hang" || fail "stuck on the FIFO"
copy a r
python3 -I - "$D/r/familia.json" <<'PY'
import json, sys
p = sys.argv[1]
g = json.load(open(p))
a = next(a for a in g["lista"]["atos"] if '"validade"' in a["corpo"])
a["assinatura"] = ("1" if a["assinatura"][0] == "0" else "0") + a["assinatura"][1:]
json.dump(g, open(p, "w"))
PY
pombo r familia estado 2>&1 | grep -q 'pombo familia reparar' && pass "the warning says how to repair" || fail "the warning does not say the way out"
pombo r familia reparar | grep -q 'Reparado' && ls "$D/r"/familia.json.estragado-* >/dev/null 2>&1 \
  && pass "repair keeps the copy and saves what is valid" || fail "repair failed"
! pombo r familia estado 2>&1 | grep -q 'não valem' && pass "after repairing there is no warning" || fail "the warning remains"
pombo r familia reparar 2>&1 | grep -q 'nada a reparar' && pass "repairing again does nothing" || fail "repaired twice"

echo "== enroll by invitation and exchange the list (two pombo on loopback)"
free_port() { python3 -I -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])'; }
number() { pombo "$1" identidade | sed -n 's/^Número de segurança: //p'; }
# Waits for a background process to write the pattern to its log.
in_log() { for _ in $(seq 100); do grep -q "$2" "$1" && return 0; sleep 0.1; done; return 1; }
NUM_A=$(number a); NUM_N=$(number n)
PN=$(free_port)
# The binary, not the function: $! must be the listening process's.
"$BINARY" --dados "$D/n" receber --porta "$PN" --entrar "$NUM_A" >"$D/n.log" 2>&1 & pid_n=$!; background+=($pid_n)
in_log "$D/n.log" 'A escutar' || fail "n's receiver did not start"
pombo a familia inscrever "127.0.0.1:$PN" >"$D/i.log" 2>&1; rc=$?
[ $rc = 3 ] && grep -q -- "--confirmar \"$NUM_N\"" "$D/i.log" \
  && pass "without confirming the number, it shows it and does not enroll" || fail "enroll without confirming: rc=$rc $(tail -n2 "$D/i.log")"
pombo a familia inscrever "127.0.0.1:$PN" --confirmar "$NUM_N" >"$D/i.log" 2>&1
grep -q 'convite foi entregue' "$D/i.log" \
  && pass "enrolled and invited" || fail "the invitation did not go out"
in_log "$D/n.log" 'Entrou na família' && pass "n accepted the invitation by a's number" || fail "n did not join: $(tail -n3 "$D/n.log")"
[ -f "$D/n/familia-raiz" ] && pass "n pinned the root" || fail "no familia-raiz in n"
pombo a familia inscrever "127.0.0.1:$PN" --confirmar "$NUM_N" >/dev/null 2>&1; rc=$?
[ $rc = 5 ] && pass "another invitation: already in a family" || fail "repeated invitation: rc=$rc"
kill $pid_n; wait $pid_n 2>/dev/null
# a changes the validity; n learns it after sending a file to it.
pombo a familia validade 90 >/dev/null
PA=$(free_port)
"$BINARY" --dados "$D/a" receber --porta "$PA" >"$D/a.log" 2>&1 & pid_a=$!; background+=($pid_a)
in_log "$D/a.log" 'A escutar' || fail "a's receiver did not start"
head -c 100000 /dev/urandom >"$D/um.bin"
pombo n enviar "$D/um.bin" "127.0.0.1:$PA" --confirmar "$NUM_A" >"$D/e.log" 2>&1 \
  && pass "n, a member, sends to a without accepting it by hand" || fail "the send failed: $(tail -n2 "$D/e.log")"
# Two entries: the validity and the presence it signed when starting the receiver.
grep -q 'Lista da família: 2 atos novos' "$D/e.log" && pass "the exchange brought the new validity and the presence" || fail "no exchange: $(tail -n2 "$D/e.log")"
LOG=$(pombo n familia registo)
head -n1 <<<"$LOG" | grep -q 'validade para 90 dias' && pass "n's log already has it" || fail "n does not have the new validity"
kill $pid_a; wait $pid_a 2>/dev/null

echo
[ $failures = 0 ] && echo "ALL GOOD" || echo "$failures checks failed"
[ $failures = 0 ]
