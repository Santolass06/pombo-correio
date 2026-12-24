#!/usr/bin/env bash
if [ "${1:-}" = --help ] || [ "${1:-}" = -h ]; then
  cat <<'HELP'
The family's relay with the real Android app, on an emulator or a device
driven by `adb`. This computer is the relay and the admin; the app joins the
family, sends to the admin while it is off, and collects at its next start
what was sent to it while it was closed. Then the notices, receiving with the app
swiped away, a notice when somebody may come to lead the family, and whether
the app knows it is on mobile data, and what happens when the folder chosen for
the files can no longer be reached. On an emulator, also a folder chosen in the
system's own picker.

  scripts/android-relay.sh      # variables: BINARY, RELAY, PACKAGE, SERIAL,
                                # HERE (this computer's address, as the device
                                # reaches it), RELAY_PORT (one this computer's
                                # firewall lets a real device reach)

Starts from an empty app: **clears the data of PACKAGE**, which has to be a
test variant (it is refused otherwise).

Notes:
  - `adb forward` reaches the app, so an emulator behind its own network works.
  - Evaluates JavaScript in the app's WebView (only the test variant allows it).
  - A page that navigates or an app that starts has no DevTools for a moment:
    the evaluation is repeated until the condition holds.
  - Some makers refuse permissions given over adb: the run then waits, up to
    five minutes, for somebody to give them on the screen. The same ones refuse
    clearing an app, which is then emptied from inside.
  - Sharing asks for the photos' location, in a window that covers the app:
    the permission is given before.
  - Clearing the data also closes the app's task, and Android kills an app
    started meanwhile: the start is asked for again while there is no process.
HELP
  exit 0
fi
set -u

ROOT=$(cd "$(dirname "$0")/.." && pwd)
BINARY=${BINARY:-$ROOT/target/release/pombo}
RELAY=${RELAY:-$(dirname "$BINARY")/pombo-relay}
PACKAGE=${PACKAGE:-pt.pombo.correio.teste}
ADB=("${ADB:-${ANDROID_HOME:-$HOME/Android/Sdk}/platform-tools/adb}" ${SERIAL:+-s "$SERIAL"})
case $PACKAGE in *.test | *.teste) ;; *) echo "$PACKAGE is not a test variant: its data would be cleared"; exit 2 ;; esac
for program in "$BINARY" "$RELAY"; do [ -x "$program" ] || { echo "$program missing"; exit 2; }; done
"${ADB[@]}" shell pm list packages | tr -d '\r' | grep -qx "package:$PACKAGE" || { echo "$PACKAGE needs installing"; exit 2; }
HERE=${HERE:-$(ip -4 route get 192.0.2.1 | grep -oE 'src [0-9.]+' | cut -d' ' -f2)}

D=$(mktemp -d /var/tmp/pombo-android-relay.XXXXXX)
background=() failures=0
NAME=pombo-relay-test-$$.bin FOLDER=pombo-relay-test-$$
cleanup() {
  [ ${#background[@]} -gt 0 ] && kill "${background[@]}" 2>/dev/null
  "${ADB[@]}" shell "rm -f '/sdcard/Download/$NAME' '/sdcard/Download/shared-$NAME' '/sdcard/Download/asked-$NAME' '/sdcard/Download/swiped-$NAME' '/sdcard/Download/ask-$NAME' '/sdcard/Download/lead-$NAME' '/sdcard/Download/gone-$NAME' '/sdcard/Download/gone-closed-$NAME'; rm -rf '/sdcard/Documents/$FOLDER'" >/dev/null 2>&1
  "${ADB[@]}" forward --remove "tcp:$APP" >/dev/null 2>&1
  "${ADB[@]}" forward --remove "tcp:$TOOLS" >/dev/null 2>&1
  rm -rf "$D"
}
pass() { echo "  ok: $1"; }
fail() { echo "  FAILED: $1"; failures=$((failures + 1)); }
free_port() { python3 -I -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])'; }
pombo() { "$BINARY" --data "$D/admin" "$@"; }
until_true() { local end=$((SECONDS + 90)); until "$@"; do [ $SECONDS -lt $end ] || return 1; sleep 0.5; done; }
APP=$(free_port) TOOLS=$(free_port) PR=${RELAY_PORT:-$(free_port)} PA=$(free_port)
trap cleanup EXIT

dom() {
  local pid
  pid=$("${ADB[@]}" shell pidof "$PACKAGE" | tr -d '\r')
  [ -n "$pid" ] || return 1
  "${ADB[@]}" forward "tcp:$TOOLS" "localabstract:webview_devtools_remote_$pid" >/dev/null || return 1
  timeout 20 node --input-type=module -e '
    const pages = await (await fetch(`http://127.0.0.1:${process.argv[2]}/json`)).json();
    const ws = new WebSocket(pages.find((p) => p.type === "page").webSocketDebuggerUrl);
    await new Promise((r) => (ws.onopen = r));
    ws.send(JSON.stringify({ id: 1, method: "Runtime.evaluate",
      params: { expression: process.argv[1], returnByValue: true, awaitPromise: true } }));
    ws.onmessage = (m) => { const d = JSON.parse(m.data); if (d.id !== 1) return;
      console.log(d.result.result.value ?? ""); ws.close(); };
  ' "$1" "$TOOLS" 2>/dev/null
}
shows() { [ "$(dom "document.body.innerText.includes('$1')")" = true ]; }
press() { [ "$(dom "(() => { const b = [...document.querySelectorAll('button')].find(b => (b.innerText + ' ' + b.ariaLabel).includes('$1') && !b.disabled); b?.click(); return !!b; })()")" = true ]; }
screen() { dom 'document.body.innerText' || echo "no answer from the page; in front: $("${ADB[@]}" shell dumpsys window | grep -m1 -oE 'mCurrentFocus=.*')"; }
running() { [ -n "$("${ADB[@]}" shell pidof "$PACKAGE" | tr -d '\r')" ]; }
stopped() { ! running; }
listening() {
  curl -sf -m 2 -o /dev/null "http://127.0.0.1:$APP/v7/identity" && return
  running || "${ADB[@]}" shell am start -n "$PACKAGE/pt.pombo.correio.MainActivity" >/dev/null
  return 1
}
set_up() { [ "$(dom "document.querySelectorAll('nav button').length")" = 3 ] || { press "Use these"; false; }; }
start() {
  "${ADB[@]}" forward "tcp:$APP" tcp:53318 >/dev/null
  until_true listening || { echo "the app did not start listening"; exit 2; }
  until_true set_up || { echo "the app did not get past the setup"; exit 2; }
}
receive() { "$BINARY" --data "$D/admin" receive --port "$PA" >"$D/admin.log" 2>&1 & pid=$!; background+=("$pid"); }
both_keys() { [ "$(python3 -I -c 'import json, sys; print(len(json.load(open(sys.argv[1]))))' "$D/relay/keys.json" 2>/dev/null)" = 2 ]; }
nothing_left() { [ -z "$(find "$D/relay/deposits" -name sealed 2>/dev/null)" ]; }

echo "== the app joins a family that has a relay"
python3 -I "$ROOT/scripts/terminal.py" "$BINARY" --family "$D/admin" >/dev/null || { echo "could not create the family"; exit 2; }
CODE=$(pombo family status | sed -n 's/.*pombo-relay --family //p')
relay_on() { "$RELAY" --not-announced --dir "$D/relay" --port "$PR" --listen "$HERE" --family "$CODE" >"$D/relay.log" 2>&1 & relay=$!; background+=("$relay"); }
relay_on
until_true grep -q 'Safety number' "$D/relay.log" || { echo "the relay did not start: $(cat "$D/relay.log")"; exit 2; }
pombo family relay "$HERE:$PR" --confirm "$(sed -n 's/^ *Safety number: //p' "$D/relay.log")" >/dev/null || { echo "could not choose the relay"; exit 2; }
"${ADB[@]}" shell am force-stop "$PACKAGE"
until_true stopped
emptied() { [ -z "$("${ADB[@]}" shell "run-as $PACKAGE find . -name 'identity*' -o -name 'settings*' -o -name 'family*'" | tr -d '\r')" ]; }
"${ADB[@]}" shell pm clear "$PACKAGE" >/dev/null 2>&1 || "${ADB[@]}" shell "run-as $PACKAGE sh -c 'rm -rf ./* 2>/dev/null'"
emptied || { echo "the test app still has data from before"; exit 2; }
"${ADB[@]}" shell cmd locale set-app-locales "$PACKAGE" --locales en-US >/dev/null 2>&1
for permission in ACCESS_MEDIA_LOCATION POST_NOTIFICATIONS; do "${ADB[@]}" shell pm grant "$PACKAGE" "android.permission.$permission" >/dev/null 2>&1; done
granted() { "${ADB[@]}" shell dumpsys package "$PACKAGE" | grep -q "android.permission.$1: granted=true"; }
has_android_13() { [ "$("${ADB[@]}" shell getprop ro.build.version.sdk | tr -d '\r')" -ge 33 ]; }
start
if has_android_13 && ! granted POST_NOTIFICATIONS; then
  echo "  on the device: let the app show notifications (five minutes to do it)"
  asked_at=$SECONDS
  until granted POST_NOTIFICATIONS; do [ $((SECONDS - asked_at)) -lt 300 ] || { echo "the permission was not given"; exit 2; }; sleep 1; done
fi
NUMBER=$(pombo family enroll "127.0.0.1:$APP" | grep -oE '[0-9]{5}( [0-9]{5}){5}' | head -n1)
pombo family enroll "127.0.0.1:$APP" --confirm "$NUMBER" >"$D/enroll.log" 2>&1 && grep -q 'invitation was delivered' "$D/enroll.log" || { fail "the invitation was not delivered to «$NUMBER»: $(cat "$D/enroll.log")"; exit 1; }
until_true press 'It matches: join' || { fail "no invitation to accept on the screen: $(screen)"; exit 1; }
until_true shows "At $HERE:$PR." && pass "the app joined and learned the relay" || { fail "the app did not join: $(screen)"; exit 1; }
receive
until_true both_keys && pass "the app proved the relay and left its key there, over the encrypted link" || { fail "the app's key is not at the relay"; exit 1; }
kill "$pid"; wait "$pid" 2>/dev/null

echo "== the app sends to a computer that is off"
"${ADB[@]}" shell "run-as $PACKAGE sh -c 'head -c 3000000 /dev/urandom > from-app.bin'"
SENT=$("${ADB[@]}" shell "run-as $PACKAGE sha256sum from-app.bin" | cut -d' ' -f1)
press Send; until_true shows 'Away: the relay keeps it' || fail "the computer does not show as away"
dom "(async () => { const invoke = window.__TAURI_INTERNALS__.invoke; const all = await invoke('devices');
  await invoke('send_file', { file: '/data/data/$PACKAGE/from-app.bin', destination: all.find(d => d.away) }); return 'sent'; })()" >/dev/null
until_true shows 'Kept at the relay: this device may be switched off' && pass "kept at the relay, and the card says so" || fail "not kept: $(screen)"
"${ADB[@]}" shell am force-stop "$PACKAGE"
receive
arrived() { [ "$(sha256sum "$D/admin/received/from-app.bin" 2>/dev/null | cut -d' ' -f1)" = "$SENT" ]; }
until_true arrived && pass "the computer came back and collected it, byte for byte" || fail "it did not arrive: $(tail -n3 "$D/admin.log")"
kill "$pid"; wait "$pid" 2>/dev/null

echo "== a computer sends to the app while it is closed"
head -c 3000000 /dev/urandom >"$D/$NAME"
pombo send "$D/$NAME" "$NUMBER" >"$D/send.log" 2>&1 && grep -q 'kept at the relay' "$D/send.log" && pass "the app is closed: kept at the relay" || fail "not kept: $(tail -n3 "$D/send.log")"
start
until_true press "Yes, for ten minutes" && pass "the app opened and asked about what waited" || fail "it did not ask: $(screen)"
delivered() { [ "$("${ADB[@]}" shell "sha256sum '/sdcard/Download/$NAME' 2>/dev/null" | cut -d' ' -f1)" = "$(sha256sum <"$D/$NAME" | cut -d' ' -f1)" ]; }
until_true delivered && pass "after the yes it collected it into Downloads, byte for byte" || fail "it did not arrive on the device"
until_true press Files && until_true shows 'The other device collected it from the relay' && pass "the app, closed since it sent, says the computer collected it" || fail "the app does not say it was collected: $(screen)"
until_true nothing_left && pass "the relay deleted what was collected" || fail "the relay still holds sealed files"

echo "== the app is not on the screen"
behind() { [ "$(dom document.visibilityState)" = hidden ]; }
leave() { "${ADB[@]}" shell input keyevent KEYCODE_HOME; }
back() { "${ADB[@]}" shell am start -n "$PACKAGE/pt.pombo.correio.MainActivity" >/dev/null; }
noticed() { "${ADB[@]}" shell dumpsys notification --noredact | grep -A60 "pkg=$PACKAGE" | grep -q "$1"; }
unnoticed() { ! noticed "$1"; }
answers() { curl -sf -m 2 -o /dev/null "http://127.0.0.1:$APP/v7/identity"; }
silent() { ! answers; }
no_window() { ! "${ADB[@]}" shell dumpsys activity activities | grep -q "ActivityRecord.*$PACKAGE/"; }
whole() { [ "$("${ADB[@]}" shell "sha256sum '/sdcard/Download/$1' 2>/dev/null" | cut -d' ' -f1)" = "$(sha256sum <"$D/$1" | cut -d' ' -f1)" ]; }
swipe_away() { "${ADB[@]}" shell am stack remove "$("${ADB[@]}" shell am stack list | grep "$PACKAGE/" | grep -oE 'taskId=[0-9]+' | head -n1 | cut -d= -f2)"; }
"${ADB[@]}" shell am force-stop "$PACKAGE"
until_true stopped
start
for f in asked ask lead folder swiped; do head -c 400000 /dev/urandom >"$D/$f-$NAME"; done
until_true shows Files
leave
until_true behind || fail "the app did not leave the screen"
pombo send "$D/asked-$NAME" "127.0.0.1:$APP" >"$D/send.log" 2>&1 & sending=$!; background+=("$sending")
until_true noticed 'wants to send you a file' && pass "a notice says somebody wants to send a file" || fail "no notice: $(tail -n3 "$D/send.log")"
back
until_true press 'Yes, for ten minutes' || fail "the app does not ask: $(screen)"
wait "$sending" && until_true whole "asked-$NAME" && pass "the yes given in the app lets it arrive" || fail "it did not arrive: $(tail -n3 "$D/send.log")"
until_true unnoticed 'wants to send you a file' && pass "the notice goes once it is answered" || fail "the notice stayed"

[ "$(dom "(async () => { await window.__TAURI_INTERNALS__.invoke('family_ask'); return 'asked'; })()")" = asked ] || fail "the app could not ask to be an admin"
pombo send "$D/ask-$NAME" "127.0.0.1:$APP" >"$D/send.log" 2>&1 || fail "the lists were not exchanged: $(tail -n3 "$D/send.log")"
ASKER=$(pombo family status | sed -n 's/^  \(.*\) asks to be an admin.*/\1/p')
[ -n "$ASKER" ] && pombo family promote "$ASKER" >"$D/promote.log" 2>&1 && pass "the app asked to be an admin, and the computer said yes" || fail "it was not promoted: $(cat "$D/promote.log" 2>/dev/null; pombo family status)"
leave
until_true behind || fail "the app did not leave the screen"
pombo send "$D/lead-$NAME" "127.0.0.1:$APP" >"$D/send.log" 2>&1 || fail "the lists were not exchanged: $(tail -n3 "$D/send.log")"
until_true noticed 'may come to lead the family' && pass "a notice says who may come to lead the family" || fail "no notice about the family"
back
until_true press Settings
until_true shows 'an admin: applies in 4' && pass "and the app says so on every tab" || fail "the app says nothing: $(screen)"

tap() {
  local at
  at=$("${ADB[@]}" exec-out uiautomator dump /dev/tty 2>/dev/null | python3 -I -c '
import re, sys
for node in re.findall(r"<node [^>]*>", sys.stdin.read()):
    if re.search(rf"\b(text|content-desc)=\"{re.escape(sys.argv[1])}\"", node, re.I) and "enabled=\"true\"" in node:
        x, y, z, w = map(int, re.search(r"bounds=\"\[(\d+),(\d+)\]\[(\d+),(\d+)\]", node).groups())
        print((x + z) // 2, (y + w) // 2)
        break' "$1")
  [ -n "$at" ] && "${ADB[@]}" shell input tap $at
}
on_the_screen() { "${ADB[@]}" exec-out uiautomator dump /dev/tty 2>/dev/null | grep -oE '(text|content-desc)="[^"]+"' | tr '\n' ' '; }
if "${ADB[@]}" get-serialno | grep -q '^emulator-'; then
  "${ADB[@]}" shell mkdir -p "/sdcard/Documents/$FOLDER"
  "${ADB[@]}" shell pm clear "$("${ADB[@]}" shell pm list packages | tr -d '\r' | sed -n 's/^package:\(.*\.documentsui\)$/\1/p' | head -n1)" >/dev/null
  until_true press 'Choose a folder' || fail "no way to choose a folder: $(screen)"
  { until_true tap Documents \
    && until_true tap "$FOLDER" && until_true tap 'Use this folder' && until_true tap Allow; } || fail "the system's picker shows: $(on_the_screen)"
  until_true shows "$FOLDER" && pass "a folder chosen in the system's own picker shows in the app" || fail "the folder was not taken: $(screen)"
  in_the_folder() { [ "$("${ADB[@]}" shell "sha256sum '/sdcard/Documents/$FOLDER/folder-$NAME' 2>/dev/null" | cut -d' ' -f1)" = "$(sha256sum <"$D/folder-$NAME" | cut -d' ' -f1)" ]; }
  pombo send "$D/folder-$NAME" "127.0.0.1:$APP" >"$D/send.log" 2>&1 && until_true in_the_folder && pass "and what arrives goes there, byte for byte" || fail "it did not arrive in the folder: $(tail -n3 "$D/send.log")"
  until_true press Settings
  until_true press "$(sed -n '/^    folder: {/,/^    }/s/.*reset: "\(.*\)".*/\1/p' "$ROOT/ui/src/lib/texts.ts")" || fail "no way back to the usual folder: $(screen)"
fi

setting() { [ "$(dom "(async () => { await window.__TAURI_INTERNALS__.invoke('change_setting', { to: { kind: '$1', on: $2 } }); return 'done'; })()")" = done ]; }
speaks() { [ "$(dom "(async () => { await window.__TAURI_INTERNALS__.invoke('change_setting', { to: { kind: 'language', language: '$1' } }); return 'done'; })()")" = done ]; }
ARRIVED=$(sed -n 's/.*name="arrived">\(.*\)<.*/\1/p' "$ROOT/ui/src-tauri/gen/android/app/src/main/res/values-pt/strings.xml")
until_true speaks portuguese || fail "the language was not accepted"
until_true setting keep_receiving true || fail "the setting was not accepted"
swipe_away
until_true no_window || fail "the window is still there"
pombo send "$D/swiped-$NAME" "127.0.0.1:$APP" >"$D/send.log" 2>&1 && pass "swiped away, it still receives" || fail "swiped away it does not receive: $(tail -n3 "$D/send.log")"
until_true noticed "$ARRIVED" && pass "and a notice says the file arrived, in the language chosen in the app" || fail "no notice of the file"
until_true whole "swiped-$NAME" && no_window && pass "and the file is in Downloads without opening the app" || fail "the file is not in Downloads"
pombo send "$D/swiped-$NAME" "127.0.0.1:$APP" >"$D/send.log" 2>&1 || fail "it does not receive the same file again: $(tail -n3 "$D/send.log")"
back
one_page() { [ "$(curl -sf "http://127.0.0.1:$TOOLS/json" | python3 -I -c 'import json, sys; print(len(json.load(sys.stdin)))')" = 1 ]; }
until_true set_up && until_true one_page && pass "opened again, the same app is there, with one page" || { fail "it does not open again: $(screen)"; [ -n "${STOP_THERE:-}" ] && exit 1; }
[ "$("${ADB[@]}" shell ls /sdcard/Download | grep -c "swiped-${NAME%.*}")" = 1 ] && pass "and the same file sent again is not there twice" || fail "the same file is in Downloads twice"
until_true speaks english || fail "the language was not accepted"
until_true setting keep_receiving false || fail "the setting was not accepted"
swipe_away
until_true silent && pass "told not to, it stops receiving when swiped away" || fail "it goes on receiving"
start
until_true shows Files && pass "and it opens again" || fail "it does not open again: $(screen)"

if "${ADB[@]}" get-serialno | grep -q '^emulator-'; then
  on_mobile_data() { "${ADB[@]}" shell "run-as $PACKAGE ls on-mobile-data" >/dev/null 2>&1; }
  on_wifi() { ! on_mobile_data; }
  "${ADB[@]}" shell svc wifi disable
  until_true on_mobile_data && pass "without Wi-Fi the app knows it is on mobile data" || fail "the app does not know it is on mobile data"
  "${ADB[@]}" shell svc wifi enable
  until_true on_wifi && pass "and that Wi-Fi came back" || fail "the app still thinks it is on mobile data"
fi

echo "== the folder chosen for the files is no longer reachable"
settings_file() { "${ADB[@]}" shell "run-as $PACKAGE find . -name settings.json" | tr -d '\r' | head -n1; }
in_downloads() { "${ADB[@]}" shell ls /sdcard/Download | grep -q "$1"; }
kept_in_the_app() { [ "$("${ADB[@]}" shell "run-as $PACKAGE find . -name '$1' -path '*received*'" | tr -d '\r' | wc -l)" = 1 ]; }
usual_folder() { press "$(sed -n '/^    folder: {/,/^    }/s/.*reset: "\(.*\)".*/\1/p' "$ROOT/ui/src/lib/texts.ts")"; }
"${ADB[@]}" shell am force-stop "$PACKAGE"
until_true stopped
SETTINGS=$(settings_file)
[ -n "$SETTINGS" ] || fail "the app has no settings yet"
"${ADB[@]}" shell "run-as $PACKAGE cat '$SETTINGS'" | python3 -I -c '
import json, sys
kept = json.load(sys.stdin)
tree = "content://com.android.externalstorage.documents/tree/primary%3Apombo-gone"
place = json.dumps({"uri": tree + "/document/primary%3Apombo-gone", "documentTopTreeUri": tree})
kept["folder"] = {"place": place, "name": "pombo-gone"}
json.dump(kept, sys.stdout)' >"$D/settings.json"
"${ADB[@]}" shell "run-as $PACKAGE sh -c 'cat > \"$SETTINGS\"'" <"$D/settings.json"
start
until_true setting keep_receiving true || fail "the setting was not accepted"
for f in gone gone-closed; do head -c 400000 /dev/urandom >"$D/$f-$NAME"; done
until_true press Settings
until_true shows 'In pombo-gone' && pass "the app has the folder that cannot be reached" || fail "the folder is not in the settings: $(screen)"
pombo send "$D/gone-$NAME" "127.0.0.1:$APP" >"$D/send.log" 2>&1 & sending=$!; background+=("$sending")
until_true press 'Yes, for ten minutes' || fail "the app does not ask: $(screen)"
wait "$sending" || fail "it does not receive: $(tail -n3 "$D/send.log")"
until_true shows 'could not be put in its folder' && pass "with the app open, it says the file could not go to its folder" || fail "it says nothing: $(screen)"
kept_in_the_app "gone-$NAME" && ! in_downloads "gone-$NAME" && pass "the app keeps the file, and it is not in Downloads" || fail "the file is not where the app says"
swipe_away
until_true no_window || fail "the window is still there"
pombo send "$D/gone-closed-$NAME" "127.0.0.1:$APP" >"$D/send.log" 2>&1 || fail "swiped away it does not receive: $(tail -n3 "$D/send.log")"
no_request_left() { [ -z "$("${ADB[@]}" shell "run-as $PACKAGE find ./copies -type f" | tr -d '\r')" ]; }
until_true no_request_left
kept_in_the_app "gone-closed-$NAME" && ! in_downloads "gone-closed-$NAME" && pass "swiped away, the same" || fail "swiped away, the file is not where it should be"
back
until_true set_up
until_true press Settings
until_true usual_folder || fail "no way back to the usual folder: $(screen)"
"${ADB[@]}" shell am force-stop "$PACKAGE"
until_true stopped
start
for f in gone gone-closed; do
  until_true whole "$f-$NAME" && pass "with the usual folder again, $f goes to Downloads when the app opens, byte for byte" || fail "$f was not delivered: $("${ADB[@]}" shell "run-as $PACKAGE find . -path '*received*'")"
done
until_true setting keep_receiving false || fail "the setting was not accepted"

echo "== a file another app shared waits, and the app is closed"
kill "$relay"; wait "$relay" 2>/dev/null
SHARED=shared-$NAME
"${ADB[@]}" push -q "$D/$NAME" "/sdcard/Download/$SHARED"
"${ADB[@]}" shell content call --uri content://media --method scan_file --arg "/sdcard/Download/$SHARED" >/dev/null
leave
until_true behind || fail "the app did not leave the screen"
ID=$("${ADB[@]}" shell "content query --uri content://media/external/file --projection _id --where \"_display_name='$SHARED'\"" | grep -oE '_id=[0-9]+' | cut -d= -f2)
"${ADB[@]}" shell am start -a android.intent.action.SEND -t application/octet-stream --grant-read-uri-permission \
  -d "content://media/external/file/$ID" \
  --eu android.intent.extra.STREAM "content://media/external/file/$ID" -n "$PACKAGE/pt.pombo.correio.MainActivity" >/dev/null
until_true shows "$SHARED" || { fail "the shared file is not on the screen (id «$ID»): $(screen)"; exit 1; }
until_true press 'Send here' || fail "nowhere to send it: $(screen)"
press Files
until_true shows 'Neither the device nor the relay answers' && pass "it waits while nobody answers" || fail "it does not wait: $(screen)"
"${ADB[@]}" shell am force-stop "$PACKAGE"
until_true stopped
relay_on
start
until_true press Files
unreadable() { shows "$SHARED" && ! shows Waiting; }
until_true unreadable && pass "opened again: $(screen | grep -A3 -m1 "$SHARED" | tr '\n' ' ')" || fail "the card does not say what became of it: $(screen)"

echo
[ $failures = 0 ] && echo "ALL GOOD" || echo "$failures checks failed"
[ $failures = 0 ]
