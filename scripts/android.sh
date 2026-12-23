#!/usr/bin/env bash
if [ "${1:-}" = --help ] || [ "${1:-}" = -h ]; then
  cat <<'HELP'
From this computer to an Android device, over Wi-Fi. `adb` (over USB) only
drives the device and checks what arrived; the files go over the network.

Uses the test variant (`scripts/apk.sh --test`), which lives alongside the
installed app. **Turns the device's Wi-Fi off** during one of the scenarios
and back on. Only deletes the files it sent itself.
Received files are looked for in the device's Downloads, where a person finds them.

  scripts/android.sh            # variables: BINARY, PACKAGE, MIB,
                                # NO_WIFI_CUT=1 (when `adb` is over Wi-Fi:
                                # turning it off would also cut the control)

Notes:
  - Runs a command inside the app's data folder.
  - What arrived is handed over to Downloads just after the sender is told: the
    comparison waits for it, and the app's own copy has to be gone.
  - A file left in the app's folder (the app died before handing it over) is
    put in Downloads on the next start.
  - «Open» has to bring another app, or the system's list of apps, to the front.
  - The other variants listen on the same port: they are stopped (not uninstalled).
  - The app shows the number in Settings, out of the script's reach. A send
    without it sends nothing and says which it is; the script accepts it,
    because what is tested here is the transfer, not the comparison.
  - Evaluates JavaScript in the app's WebView (only the test variant allows it).
  - The first send is refused and the app asks; it is accepted only if the card
    shows the number this computer shows.
  - The computer is then chosen for the simple mode, so each transfer needs no answer.
HELP
  exit 0
fi
set -u

ROOT=$(cd "$(dirname "$0")/.." && pwd)
BINARY=${BINARY:-$ROOT/target/release/pombo}
PACKAGE=${PACKAGE:-pt.pombo.correio.test}
MIB=${MIB:-200}
ADB=${ADB:-${ANDROID_HOME:-$HOME/Android/Sdk}/platform-tools/adb}
[ -x "$BINARY" ] || { echo "$BINARY missing: cargo build --release -p pombo-correio"; exit 2; }
"$ADB" get-state >/dev/null 2>&1 || { echo "no device on adb"; exit 2; }
"$ADB" shell pm list packages | tr -d '\r' | grep -qx "package:$PACKAGE" || { echo "$PACKAGE needs installing"; exit 2; }

device_ip() { "$ADB" shell ip -4 -o addr show wlan0 2>/dev/null | grep -oE 'inet [0-9.]+' | awk '{print $2}'; }
IP=$(device_ip)
[ -n "$IP" ] || { echo "the device has no Wi-Fi on"; exit 2; }

D=$(mktemp -d /var/tmp/pombo-android.XXXXXX)
DOWNLOADS=/sdcard/Download
failures=0 sent=()
pass() { echo "  ok: $1"; }
fail() { echo "  FAILED: $1"; failures=$((failures + 1)); }
in_app() { "$ADB" shell "run-as $PACKAGE sh -c \"$1\"" | tr -d '\r'; }

cleanup() {
  "$ADB" shell svc wifi enable >/dev/null 2>&1
  "$ADB" shell input keyevent KEYCODE_WAKEUP >/dev/null 2>&1
  for f in "${sent[@]}"; do in_app "rm -f 'received/$f'"; "$ADB" shell "rm -f '$DOWNLOADS/$f'"; done
  in_app 'rm -f received/*.partial'
  rm -rf "$D"
}
trap cleanup EXIT

stop_others() {
  for p in $("$ADB" shell pm list packages | tr -d '\r' | sed -n 's/^package:\(pt\.pombo\.correio.*\)/\1/p'); do
    [ "$p" = "$PACKAGE" ] || "$ADB" shell am force-stop "$p"
  done
}
listening() { curl -sf -m 2 -o /dev/null "http://$IP:53318/v7/identity"; }
start() {
  "$ADB" shell am start -n "$PACKAGE/pt.pombo.correio.MainActivity" >/dev/null
  for _ in $(seq 60); do listening && return; sleep 0.5; done
  echo "the app did not start listening on $IP:53318"; exit 2
}

create() { head -c "$2" /dev/urandom >"$D/$1"; sent+=("$1"); }
send() { "$BINARY" --data "$D/e" send "$D/$1" "$IP:53318" ${CONFIRM:+--confirm "$CONFIRM"} >"$D/send.log" 2>&1; }
compare() {
  local here there
  here=$(sha256sum <"$D/$1" | cut -d' ' -f1)
  for _ in $(seq 60); do
    there=$(in_downloads "${2:-$1}")
    [ "$here" = "$there" ] && break
    sleep 0.5
  done
  [ "$here" = "$there" ] && pass "identical in Downloads: ${2:-$1}" || fail "different or missing: ${2:-$1}"
  [ -z "$(in_app "ls 'received/$1' 2>/dev/null")" ] && pass "no second copy in the app" || fail "the app kept a copy of $1"
}
in_downloads() { "$ADB" shell "sha256sum '$DOWNLOADS/$1' 2>/dev/null" | tr -d '\r' | cut -d' ' -f1; }
focus() { "$ADB" shell dumpsys window | tr -d '\r' | grep -m1 -oE 'mCurrentFocus=.*'; }
partial() { local n; n=$(in_app 'stat -c %s received/*.partial 2>/dev/null'); echo "${n:-0}"; }
send_until() {
  "$BINARY" --data "$D/e" send "$D/$1" "$IP:53318" ${CONFIRM:+--confirm "$CONFIRM"} >"$D/send.log" 2>&1 &
  SPID=$!
  while kill -0 $SPID 2>/dev/null && [ "$(partial)" -lt "$2" ]; do sleep 0.05; done
  kill -0 $SPID 2>/dev/null || fail "the send finished before the cut: nothing was tested"
}
metric() { in_app 'cat metrics/events.jsonl 2>/dev/null' | grep -c "\"$1\""; }

stop_others
"$ADB" shell input keyevent KEYCODE_WAKEUP
start
CONFIRM=$("$BINARY" --data "$D/e" send "$0" "$IP:53318" | sed -n 's/.*--confirm "\(.*\)"/\1/p')
[ -n "$CONFIRM" ] || { echo "the app did not give the safety number"; exit 2; }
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
dom "document.getElementById('use-these')?.click()" >/dev/null
echo "== acceptance in the app"
SENDER_NUM=$("$BINARY" --data "$D/e" identity | sed -n 's/^Safety number: //p')
"$BINARY" --data "$D/e" send "$0" "$IP:53318" --confirm "$CONFIRM" >"$D/send.log" 2>&1; rc=$?
[ $rc = 4 ] && pass "refused until accepted (4)" || fail "a stranger's send exited with $rc"
r=$(dom "(async()=>{ for(let i=0;i<20;i++){ const c=[...document.querySelectorAll('[role=alert]')].find(c=>c.innerText.includes('Accept this device')); if(c){ if(!c.innerText.includes('$SENDER_NUM')) return 'another number'; [...c.querySelectorAll('button')].find(b=>b.textContent.trim()==='Accept').click(); return 'accepted' } await new Promise(r=>setTimeout(r,500)) } return 'no request' })()")
[ "$(dom "(async()=>{ const invoke=window.__TAURI_INTERNALS__.invoke; const s=await invoke('settings'); for (const p of s.people) await invoke('change_setting',{to:{kind:'without_asking',fingerprint:p.fingerprint,on:true}}); await invoke('change_setting',{to:{kind:'simple_mode',on:true}}); return 'chosen' })()")" = chosen ] || fail "the sender could not be chosen for the simple mode"
[ "$r" = accepted ] && pass "the app showed the request with this computer's number, and it was accepted" || { fail "acceptance in the app: $r"; exit 1; }
sleep 1
LARGE=$((MIB * 1048576))

echo "== discovery"
"$BINARY" --data "$D/e" devices >"$D/list" 2>&1
grep -q "$IP:53318" "$D/list" && pass "$(grep "$IP:53318" "$D/list" | sed 's/^ *//')" || fail "the device did not show up on the network"

echo "== simple send ($MIB MiB)"
create pombo-test-large.bin $LARGE
t0=$(date +%s.%N); send pombo-test-large.bin; rc=$?; t1=$(date +%s.%N)
[ $rc = 0 ] && pass "$(awk "BEGIN{printf \"%.0f MB/s\", $LARGE/1e6/($t1-$t0)}") (manifest included)" || fail "$(tail -n1 "$D/send.log")"
compare pombo-test-large.bin

echo "== empty file, and the same name twice"
create pombo-test-empty.bin 0
send pombo-test-empty.bin; compare pombo-test-empty.bin
create pombo-test-name.bin 100000; send pombo-test-name.bin
compare pombo-test-name.bin; first=$(in_downloads pombo-test-name.bin)
head -c 200000 /dev/urandom >"$D/pombo-test-name.bin"; send pombo-test-name.bin
sent+=("pombo-test-name (1).bin")
compare pombo-test-name.bin "pombo-test-name (1).bin"
[ "$(in_downloads pombo-test-name.bin)" = "$first" ] && pass "the first stayed intact" || fail "the first changed"

send pombo-test-name.bin
sleep 3
[ -z "$("$ADB" shell "ls '$DOWNLOADS/pombo-test-name (2).bin' 2>/dev/null")" ] && pass "sending it again does not duplicate it" || { fail "a second copy appeared"; sent+=("pombo-test-name (2).bin"); }

echo "== source code, no extension, accents, and «Open»"
for f in pombo-test.cpp pombo-test-README "pombo-test Zürich Ångström.txt"; do
  create "$f" 60; send "$f"; compare "$f"
done
r=$(dom "(()=>{ const b=[...document.querySelectorAll('button')]; b.find(x=>x.textContent.trim().startsWith('Transfers'))?.click(); return new Promise(r=>setTimeout(()=>{ const o=document.querySelector('[aria-label=\"Open pombo-test Zürich Ångström.txt\"]'); o?.click(); r(o?'pressed':'no button') },500)) })()")
[ "$r" = pressed ] && pass "the card has «Open»" || fail "«Open»: $r"
for _ in $(seq 20); do focus | grep -q "$PACKAGE" || break; sleep 0.5; done
focus | grep -q "$PACKAGE" && fail "nothing opened" || pass "it opened outside the app: $(focus | grep -oE '[a-z.]+/[A-Za-z.]+' | head -1)"
"$ADB" shell input keyevent KEYCODE_BACK

echo "== a file the app had not handed over yet"
"$ADB" shell am force-stop "$PACKAGE"
create pombo-test-left.txt 5000
"$ADB" push "$D/pombo-test-left.txt" /data/local/tmp/ >/dev/null
in_app 'cp /data/local/tmp/pombo-test-left.txt received/'
"$ADB" shell rm /data/local/tmp/pombo-test-left.txt
start
compare pombo-test-left.txt

echo "== app in the background and screen off"
"$ADB" shell input keyevent KEYCODE_HOME
"$ADB" shell input keyevent KEYCODE_SLEEP
sleep 20
create pombo-test-background.bin $((LARGE / 2))
send pombo-test-background.bin && pass "received with the screen off" || fail "$(tail -n1 "$D/send.log")"
compare pombo-test-background.bin
"$ADB" shell input keyevent KEYCODE_WAKEUP

echo "== app killed halfway, and resume"
create pombo-test-killed.bin $LARGE
send_until pombo-test-killed.bin $((LARGE / 3))
"$ADB" shell am force-stop "$PACKAGE"
wait $SPID; rc=$?
[ $rc = 1 ] && pass "the sender exited with 1: $(grep -o 'Failed.*' "$D/send.log")" || fail "the sender exited with $rc"
start
send pombo-test-killed.bin
grep -q 'Resuming' "$D/send.log" && pass "$(grep -o 'Resuming.*' "$D/send.log" | head -1)" || fail "did not resume"
compare pombo-test-killed.bin

if [ -z "${NO_WIFI_CUT:-}" ]; then
echo "== device Wi-Fi turned off halfway, and resume"
create pombo-test-wifi.bin $LARGE
before=$(metric reception_failed)
send_until pombo-test-wifi.bin $((LARGE / 3))
"$ADB" shell svc wifi disable
t0=$SECONDS
while kill -0 $SPID 2>/dev/null && [ $((SECONDS - t0)) -lt 100 ]; do sleep 1; done
if kill -0 $SPID 2>/dev/null; then fail "the sender got stuck"; kill -9 $SPID
else wait $SPID; rc=$?
  [ $rc = 1 ] && pass "the sender gave up after $((SECONDS - t0)) s: $(grep -o 'Failed.*' "$D/send.log")" || fail "the sender exited with $rc"
fi
sleep 3
[ "$(metric reception_failed)" -gt "$before" ] && pass "the app reported the reception as failed" || fail "the app did not notice the failure"
"$ADB" shell svc wifi enable
for _ in $(seq 60); do IP=$(device_ip); [ -n "$IP" ] && listening && break; sleep 1; done
listening && pass "the app answers again with Wi-Fi on" || fail "the app did not answer again"
send pombo-test-wifi.bin
grep -q 'Resuming' "$D/send.log" && pass "$(grep -o 'Resuming.*' "$D/send.log" | head -1)" || fail "did not resume: $(tail -n1 "$D/send.log")"
compare pombo-test-wifi.bin
else
  echo "== device Wi-Fi turned off halfway: skipped"
fi

echo
[ $failures = 0 ] && echo "ALL GOOD" || echo "$failures checks failed"
[ $failures = 0 ]
