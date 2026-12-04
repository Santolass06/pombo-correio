#!/usr/bin/env bash
# From this computer to an Android device, over Wi-Fi. `adb` (over USB) only
# drives the device and checks what arrived; the files go over the network.
#
# Uses the test variant (`scripts/apk.sh --test`), which lives alongside the
# installed app. **Turns the device's Wi-Fi off** during one of the scenarios
# and back on. Only deletes the files it sent itself.
#
#   scripts/android.sh            # variables: BINARY, PACKAGE, MIB,
#                                 # NO_WIFI_CUT=1 (when `adb` is over Wi-Fi:
#                                 # turning it off would also cut the control)
set -u

ROOT=$(cd "$(dirname "$0")/.." && pwd)
BINARY=${BINARY:-$ROOT/target/release/pombo}
PACKAGE=${PACKAGE:-pt.pombo.correio.teste}
MIB=${MIB:-200}
ADB=${ADB:-${ANDROID_HOME:-$HOME/Android/Sdk}/platform-tools/adb}
[ -x "$BINARY" ] || { echo "$BINARY missing: cargo build --release -p pombo-correio"; exit 2; }
"$ADB" get-state >/dev/null 2>&1 || { echo "no device on adb"; exit 2; }
"$ADB" shell pm list packages | tr -d '\r' | grep -qx "package:$PACKAGE" || { echo "$PACKAGE needs installing"; exit 2; }

device_ip() { "$ADB" shell ip -4 -o addr show wlan0 2>/dev/null | grep -oE 'inet [0-9.]+' | awk '{print $2}'; }
IP=$(device_ip)
[ -n "$IP" ] || { echo "the device has no Wi-Fi on"; exit 2; }

D=$(mktemp -d /var/tmp/pombo-android.XXXXXX)
failures=0 sent=()
pass() { echo "  ok: $1"; }
fail() { echo "  FAILED: $1"; failures=$((failures + 1)); }
# Runs a command inside the app's data folder.
in_app() { "$ADB" shell "run-as $PACKAGE sh -c \"$1\"" | tr -d '\r'; }

cleanup() {
  "$ADB" shell svc wifi enable >/dev/null 2>&1
  "$ADB" shell input keyevent KEYCODE_WAKEUP >/dev/null 2>&1
  for f in "${sent[@]}"; do in_app "rm -f 'recebidos/$f'"; done
  in_app 'rm -f recebidos/*.parcial'
  rm -rf "$D"
}
trap cleanup EXIT

# The other variants listen on the same port: they are stopped (not uninstalled).
stop_others() {
  for p in $("$ADB" shell pm list packages | tr -d '\r' | sed -n 's/^package:\(pt\.pombo\.correio.*\)/\1/p'); do
    [ "$p" = "$PACKAGE" ] || "$ADB" shell am force-stop "$p"
  done
}
listening() { curl -sf -m 2 -o /dev/null "http://$IP:53318/identidade"; }
start() {
  "$ADB" shell am start -n "$PACKAGE/pt.pombo.correio.MainActivity" >/dev/null
  for _ in $(seq 60); do listening && return; sleep 0.5; done
  echo "the app did not start listening on $IP:53318"; exit 2
}

create() { head -c "$2" /dev/urandom >"$D/$1"; sent+=("$1"); }
send() { "$BINARY" --dados "$D/e" enviar "$D/$1" "$IP:53318" ${CONFIRM:+--confirmar "$CONFIRM"} >"$D/send.log" 2>&1; }
compare() {
  local here there
  here=$(sha256sum <"$D/$1" | cut -d' ' -f1)
  there=$(in_app "sha256sum 'recebidos/${2:-$1}' 2>/dev/null" | cut -d' ' -f1)
  [ "$here" = "$there" ] && pass "identical: ${2:-$1}" || fail "different or missing: ${2:-$1}"
}
partial() { local n; n=$(in_app 'stat -c %s recebidos/*.parcial 2>/dev/null'); echo "${n:-0}"; }
send_until() {
  "$BINARY" --dados "$D/e" enviar "$D/$1" "$IP:53318" ${CONFIRM:+--confirmar "$CONFIRM"} >"$D/send.log" 2>&1 &
  SPID=$!
  while kill -0 $SPID 2>/dev/null && [ "$(partial)" -lt "$2" ]; do sleep 0.05; done
  kill -0 $SPID 2>/dev/null || fail "the send finished before the cut: nothing was tested"
}
metric() { in_app 'cat metricas/eventos.jsonl 2>/dev/null' | grep -c "\"$1\""; }

stop_others
"$ADB" shell input keyevent KEYCODE_WAKEUP
start
# The app shows the number in Settings, out of the script's reach. A send
# without it sends nothing and says which it is; the script accepts it,
# because what is tested here is the transfer, not the comparison.
CONFIRM=$("$BINARY" --dados "$D/e" enviar "$0" "$IP:53318" | sed -n 's/.*--confirmar "\(.*\)"/\1/p')
[ -n "$CONFIRM" ] || { echo "the app did not give the safety number"; exit 2; }
# Evaluates JavaScript in the app's WebView (only the test variant allows it).
dom() {
  local pid
  pid=$("$ADB" shell pidof "$PACKAGE" | tr -d '\r')
  "$ADB" forward tcp:9333 "localabstract:webview_devtools_remote_$pid" >/dev/null
  node --input-type=module -e '
    const pages = await (await fetch("http://127.0.0.1:9333/json")).json();
    const ws = new WebSocket(pages.find((p) => p.type === "page").webSocketDebuggerUrl);
    await new Promise((r) => (ws.onopen = r));
    ws.send(JSON.stringify({ id: 1, method: "Runtime.evaluate",
      params: { expression: process.argv[1], returnByValue: true, awaitPromise: true } }));
    ws.onmessage = (m) => { const d = JSON.parse(m.data); if (d.id !== 1) return;
      console.log(d.result.result.value ?? ""); ws.close(); };
  ' "$1"
}
echo "== acceptance in the app"
# The first send is refused and the app asks; it is accepted only if the card
# shows the number this computer shows.
SENDER_NUM=$("$BINARY" --dados "$D/e" identidade | sed -n 's/^Número de segurança: //p')
"$BINARY" --dados "$D/e" enviar "$0" "$IP:53318" --confirmar "$CONFIRM" >"$D/send.log" 2>&1; rc=$?
[ $rc = 4 ] && pass "refused until accepted (4)" || fail "a stranger's send exited with $rc"
r=$(dom "(async()=>{ for(let i=0;i<20;i++){ const c=[...document.querySelectorAll('[role=alert]')].find(c=>c.innerText.includes('Aceitar este aparelho')); if(c){ if(!c.innerText.includes('$SENDER_NUM')) return 'another number'; [...c.querySelectorAll('button')].find(b=>b.textContent.trim()==='Aceitar').click(); return 'accepted' } await new Promise(r=>setTimeout(r,500)) } return 'no request' })()")
[ "$r" = accepted ] && pass "the app showed the request with this computer's number, and it was accepted" || { fail "acceptance in the app: $r"; exit 1; }
sleep 1
LARGE=$((MIB * 1048576))

echo "== discovery"
"$BINARY" --dados "$D/e" dispositivos >"$D/list" 2>&1
grep -q "$IP:53318" "$D/list" && pass "$(grep "$IP:53318" "$D/list" | sed 's/^ *//')" || fail "the device did not show up on the network"

echo "== simple send ($MIB MiB)"
create pombo-teste-grande.bin $LARGE
t0=$(date +%s.%N); send pombo-teste-grande.bin; rc=$?; t1=$(date +%s.%N)
[ $rc = 0 ] && pass "$(awk "BEGIN{printf \"%.0f MB/s\", $LARGE/1e6/($t1-$t0)}") (manifest included)" || fail "$(tail -n1 "$D/send.log")"
compare pombo-teste-grande.bin

echo "== empty file, and the same name twice"
create pombo-teste-vazio.bin 0
send pombo-teste-vazio.bin; compare pombo-teste-vazio.bin
create pombo-teste-nome.bin 100000; send pombo-teste-nome.bin
first=$(in_app "sha256sum recebidos/pombo-teste-nome.bin" | cut -d' ' -f1)
head -c 200000 /dev/urandom >"$D/pombo-teste-nome.bin"; send pombo-teste-nome.bin
sent+=("pombo-teste-nome (1).bin")
compare pombo-teste-nome.bin "pombo-teste-nome (1).bin"
[ "$(in_app "sha256sum recebidos/pombo-teste-nome.bin" | cut -d' ' -f1)" = "$first" ] && pass "the first stayed intact" || fail "the first changed"

echo "== app in the background and screen off"
"$ADB" shell input keyevent KEYCODE_HOME
"$ADB" shell input keyevent KEYCODE_SLEEP
sleep 20
create pombo-teste-fundo.bin $((LARGE / 2))
send pombo-teste-fundo.bin && pass "received with the screen off" || fail "$(tail -n1 "$D/send.log")"
compare pombo-teste-fundo.bin
"$ADB" shell input keyevent KEYCODE_WAKEUP

echo "== app killed halfway, and resume"
create pombo-teste-morta.bin $LARGE
send_until pombo-teste-morta.bin $((LARGE / 3))
"$ADB" shell am force-stop "$PACKAGE"
wait $SPID; rc=$?
[ $rc = 1 ] && pass "the sender exited with 1: $(grep -o 'Falhou.*' "$D/send.log")" || fail "the sender exited with $rc"
start
send pombo-teste-morta.bin
grep -q 'A retomar' "$D/send.log" && pass "$(grep -o 'A retomar.*' "$D/send.log" | head -1)" || fail "did not resume"
compare pombo-teste-morta.bin

if [ -z "${NO_WIFI_CUT:-}" ]; then
echo "== device Wi-Fi turned off halfway, and resume"
create pombo-teste-wifi.bin $LARGE
before=$(metric rececao_falhou)
send_until pombo-teste-wifi.bin $((LARGE / 3))
"$ADB" shell svc wifi disable
t0=$SECONDS
while kill -0 $SPID 2>/dev/null && [ $((SECONDS - t0)) -lt 100 ]; do sleep 1; done
if kill -0 $SPID 2>/dev/null; then fail "the sender got stuck"; kill -9 $SPID
else wait $SPID; rc=$?
  [ $rc = 1 ] && pass "the sender gave up after $((SECONDS - t0)) s: $(grep -o 'Falhou.*' "$D/send.log")" || fail "the sender exited with $rc"
fi
sleep 3
[ "$(metric rececao_falhou)" -gt "$before" ] && pass "the app reported the reception as failed" || fail "the app did not notice the failure"
"$ADB" shell svc wifi enable
for _ in $(seq 60); do IP=$(device_ip); [ -n "$IP" ] && listening && break; sleep 1; done
listening && pass "the app answers again with Wi-Fi on" || fail "the app did not answer again"
send pombo-teste-wifi.bin
grep -q 'A retomar' "$D/send.log" && pass "$(grep -o 'A retomar.*' "$D/send.log" | head -1)" || fail "did not resume: $(tail -n1 "$D/send.log")"
compare pombo-teste-wifi.bin
else
  echo "== device Wi-Fi turned off halfway: skipped"
fi

echo
[ $failures = 0 ] && echo "ALL GOOD" || echo "$failures checks failed"
[ $failures = 0 ]
