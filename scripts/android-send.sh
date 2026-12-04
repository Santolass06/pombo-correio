#!/usr/bin/env bash
# From an Android device to this computer: a photo and a video **with
# location**, chosen in the app's picker and shared from the «Ficheiros»
# (Files) app. Each must arrive byte for byte.
#
# Needs: the test variant installed (`scripts/apk.sh --test`), with the
# «photos and videos» permission granted; the device unlocked, over USB; the
# port open in this computer's firewall; `magick`, `ffmpeg` and Node 22+.
# The test files have made-up coordinates and are deleted at the end. The
# picker shows personal files: the script only reads and prints the test's
# nodes.
#
#   scripts/android-send.sh      # variables: BINARY, PACKAGE, PORT
#   REMOTE=host ADDRESS=ip scripts/android-send.sh   # receives on another
#                                 # Linux machine (SSH), instead of this computer
#   NO_PERMISSION=1 scripts/android-send.sh   # with the permission refused: each
#                                 # send must show the alert (and arrives
#                                 # altered, which is the defect the alert warns about)
set -u

ROOT=$(cd "$(dirname "$0")/.." && pwd)
BINARY=${BINARY:-$ROOT/target/release/pombo}
PACKAGE=${PACKAGE:-pt.pombo.correio.teste}
LABEL=${LABEL:-Pombo (teste)}
PORT=${PORT:-53911}
ADB=${ADB:-${ANDROID_HOME:-$HOME/Android/Sdk}/platform-tools/adb}
[ -x "$BINARY" ] || { echo "$BINARY missing: cargo build --release -p pombo-correio"; exit 2; }
"$ADB" get-state >/dev/null 2>&1 || { echo "no device on adb"; exit 2; }
NO_PERMISSION=${NO_PERMISSION:-}
WANT=$([ -n "$NO_PERMISSION" ] && echo false || echo true)
"$ADB" shell dumpsys package "$PACKAGE" | grep -q "ACCESS_MEDIA_LOCATION: granted=$WANT" ||
  { echo "expected the media location permission with granted=$WANT"; exit 2; }
"$ADB" shell dumpsys window | grep -q 'isKeyguardShowing=false' || { echo "unlock the device"; exit 2; }
DEVICE_IP=$("$ADB" shell ip -4 -o addr show wlan0 | grep -oE 'inet [0-9.]+' | awk '{print $2}')
REMOTE=${REMOTE:-}
if [ -n "$REMOTE" ]; then
  HERE=${ADDRESS:?REMOTE needs ADDRESS}
else
  HERE=$(ip -4 route get "$DEVICE_IP" | grep -oE 'src [0-9.]+' | awk '{print $2}')
fi

D=$(mktemp -d /var/tmp/pombo-envia.XXXXXX)
ON_DEVICE=/sdcard/DCIM/pombo-teste-auto
BEFORE=$("$ADB" shell settings get global stay_on_while_plugged_in | tr -d '\r')
failures=0 RPID='' R=''
SSH=(-o BatchMode=yes -o ConnectTimeout=20 -o ControlMaster=auto
     -o "ControlPath=$D/ssh" -o ControlPersist=120)
# A bash script on the receiving side, when it is another machine.
there() { ssh "${SSH[@]}" "$REMOTE" bash -s <<<"$1"; }
pass() { echo "  ok: $1"; }
fail() { echo "  FAILED: $1"; failures=$((failures + 1)); }
cleanup() {
  [ -n "$RPID" ] && kill $RPID 2>/dev/null
  if [ -n "$R" ]; then
    there "kill \$(cat '$R/pid') 2>/dev/null; rm -rf '$R'"
    ssh "${SSH[@]}" -O exit "$REMOTE" 2>/dev/null
  fi
  "$ADB" shell rm -rf "$ON_DEVICE"
  "$ADB" shell content call --uri content://media --method scan_volume --arg external_primary >/dev/null 2>&1
  "$ADB" shell am force-stop "$PACKAGE"
  "$ADB" shell settings put global stay_on_while_plugged_in "$BEFORE"
  "$ADB" forward --remove tcp:9333 >/dev/null 2>&1
  rm -rf "$D"
}
trap cleanup EXIT
"$ADB" shell svc power stayon usb

# --- test files ---------------------------------------------------------------
magick -size 640x480 gradient:navy-orange "$D/base.jpg"
ffmpeg -v error -y -f lavfi -i testsrc=size=320x240:rate=15 -t 2 -pix_fmt yuv420p "$D/base.mp4"
# Made-up coordinates, in the format cameras use: EXIF GPS in the photo and the
# `©xyz` atom in the video.
python3 -I - "$D" <<'EOF'
import struct, sys, time
d = sys.argv[1]
stamp = str(int(time.time()))
def ifd(entries, offset):
    head = struct.pack("<H", len(entries)); data = b""; body = b""
    end = offset + 2 + 12 * len(entries) + 4
    for tag, kind, n, val in entries:
        if len(val) <= 4: field = val.ljust(4, b"\0")
        else: field = struct.pack("<I", end + len(data)); data += val
        body += struct.pack("<HHI", tag, kind, n) + field
    return head + body + struct.pack("<I", 0) + data
rat = lambda *v: b"".join(struct.pack("<II", x, 1) for x in v)
tiff = (b"II*\0" + struct.pack("<I", 8) + ifd([(0x8825, 4, 1, struct.pack("<I", 26))], 8)
        + ifd([(1, 2, 2, b"N\0"), (2, 5, 3, rat(12, 34, 56)), (3, 2, 2, b"W\0"), (4, 5, 3, rat(98, 7, 6))], 26))
app1 = b"Exif\0\0" + tiff
base = open(d + "/base.jpg", "rb").read()
com = b"\xff\xfe" + struct.pack(">H", len(stamp) + 2) + stamp.encode()  # unique content on each run
open(d + "/pombo-auto-foto.jpg", "wb").write(
    base[:2] + b"\xff\xe1" + struct.pack(">H", len(app1) + 2) + app1 + com + base[2:])

v = bytearray(open(d + "/base.mp4", "rb").read())
def boxes(i, end):
    while i + 8 <= end:
        n, t = struct.unpack(">I4s", v[i:i+8]); yield i, n, t; i += n
mi, mn = next((i, n) for i, n, t in boxes(0, len(v)) if t == b"moov")
assert mi + mn == len(v), "moov must be the last box"
s = b"+12.5824-098.1183/"
xyz = struct.pack(">I4sHH", 12 + len(s), b"\xa9xyz", len(s), 0x15c7) + s
new = struct.pack(">I4s", 8 + len(xyz), b"udta") + xyz
rest = b"".join(bytes(v[i:i+n]) for i, n, t in boxes(mi + 8, mi + mn) if t != b"udta") + new
v[mi:] = struct.pack(">I4s", 8 + len(rest), b"moov") + rest
v += struct.pack(">I4s", 8 + len(stamp), b"free") + stamp.encode()
open(d + "/pombo-auto-video.mp4", "wb").write(v)
EOF
"$ADB" shell mkdir -p "$ON_DEVICE"
for f in pombo-auto-foto.jpg pombo-auto-video.mp4; do
  "$ADB" push -q "$D/$f" "$ON_DEVICE/"
  "$ADB" shell content call --uri content://media --method scan_file --arg "$ON_DEVICE/$f" >/dev/null
done

# --- driving the device -------------------------------------------------------
# center ATTRIBUTE VALUE [n]: coordinates of the n-th node whose attribute is VALUE.
center() {
  "$ADB" shell uiautomator dump /sdcard/pombo-ui.xml >/dev/null 2>&1
  "$ADB" pull -q /sdcard/pombo-ui.xml "$D/ui.xml" 2>/dev/null
  "$ADB" shell rm -f /sdcard/pombo-ui.xml
  python3 -I - "$D/ui.xml" "$1" "$2" "${3:-1}" <<'EOF'
import re, sys, xml.etree.ElementTree as ET
path, attribute, value, n = sys.argv[1:]
found = [x for x in ET.parse(path).iter("node")
         if (x.get(attribute) or "").endswith(value) and x.get("class") != "android.widget.AutoCompleteTextView"]
if len(found) >= int(n):
    a, b, c, d = map(int, re.findall(r"\d+", found[int(n) - 1].get("bounds")))
    print((a + c) // 2, (b + d) // 2)
EOF
  rm -f "$D/ui.xml"
}
tap() { # tap ATTRIBUTE VALUE [n], with a few attempts
  local p
  for _ in 1 2 3 4 5 6; do
    p=$(center "$@")
    [ -n "$p" ] && { "$ADB" shell input tap $p; return 0; }
    sleep 1
  done
  return 1
}
# The send button for **this** computer: there may be other destinations in
# the list, and the picker only opens with a real tap.
tap_send() {
  local p
  for _ in 1 2 3 4 5 6; do
    "$ADB" shell uiautomator dump /sdcard/pombo-ui.xml >/dev/null 2>&1
    "$ADB" pull -q /sdcard/pombo-ui.xml "$D/ui.xml" 2>/dev/null
    "$ADB" shell rm -f /sdcard/pombo-ui.xml
    p=$(python3 -I -c '
import re, sys, xml.etree.ElementTree as ET
nodes = list(ET.parse(sys.argv[1]).iter("node"))
box = lambda n: tuple(map(int, re.findall(r"\d+", n.get("bounds"))))
address = [box(n) for n in nodes if n.get("text") == sys.argv[2]]
if address:
    below = [box(n) for n in nodes
             if n.get("text") == "Enviar ficheiro" and box(n)[3] >= address[0][1]]
    if below:
        a, b, c, d = min(below, key=lambda x: abs(x[1] - address[0][1]))
        print((a + c) // 2, (b + d) // 2)
' "$D/ui.xml" "$HERE:$PORT" 2>/dev/null)
    rm -f "$D/ui.xml"
    [ -n "$p" ] && { "$ADB" shell input tap $p; return 0; }
    sleep 1
  done
  return 1
}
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
BUTTON="[...document.querySelectorAll('button')].find(b=>b.textContent.trim()==="
# Without the permission, the app asks for it again on each start: the dialog
# is closed without choosing anything, as the decision is the person's.
close_request() {
  "$ADB" shell dumpsys activity activities 2>/dev/null | grep -q 'topResumedActivity.*ermission' &&
    { "$ADB" shell input keyevent KEYCODE_BACK; sleep 1; }
  return 0
}
open_app() {
  "$ADB" shell input keyevent KEYCODE_WAKEUP
  "$ADB" shell am start -n "$PACKAGE/pt.pombo.correio.MainActivity" >/dev/null 2>&1
  sleep 3
  close_request
}
wait_destination() {
  [ "$(dom "(async()=>{ ${BUTTON}'Dispositivos').click(); for(let i=0;i<15;i++){ if(document.body.innerText.includes('$HERE:$PORT')) return 'yes'; ${BUTTON}'Procurar')?.click(); await new Promise(r=>setTimeout(r,2000)) } return 'no' })()")" = yes ]
}
# The number the app shows in Settings.
app_number() {
  dom "(async()=>{ ${BUTTON}'Definições').click(); for(let i=0;i<20;i++){ const n=document.querySelector('.safety-number')?.innerText.trim(); if(n) return n; await new Promise(r=>setTimeout(r,250)) } return '' })()"
}
# On the first send the app asks to compare the destination's number: «São
# iguais» is pressed only if the card shows the number the receiver shows.
# Says «confirmed», «other» (different number) or «none» (did not ask).
confirm_destination() {
  dom "(async()=>{ for(let i=0;i<16;i++){ const c=[...document.querySelectorAll('[role=alert]')].find(c=>c.querySelector('.safety-number')); if(c){ if(!c.innerText.includes('$RECEIVER_NUM')) return 'other'; [...c.querySelectorAll('button')].find(b=>b.textContent.includes('São iguais')).click(); return 'confirmed' } await new Promise(r=>setTimeout(r,500)) } return 'none' })()"
}
received_hash() { # SHA-256 of what arrived, empty if it did not
  if [ -n "$REMOTE" ]; then
    there "sha256sum '$R/dados/recebidos/$1' 2>/dev/null" | cut -d' ' -f1
  else
    sha256sum "$D/r/recebidos/$1" 2>/dev/null | cut -d' ' -f1
  fi
}
receiver_log() {
  if [ -n "$REMOTE" ]; then there "tail -n2 '$R/log'"; else tail -n2 "$D/r.log"; fi
}
verify() { # verify FILE LABEL
  local arrived=''
  for _ in $(seq 40); do arrived=$(received_hash "$1"); [ -n "$arrived" ] && break; sleep 0.5; done
  if [ -z "$arrived" ]; then fail "$2: did not arrive"
    # What each side saw (the app starts afresh in each case: only the test's is there).
    echo "    app: $(dom "document.body.innerText.replace(/\\n+/g,' / ').slice(0,400)")"
    echo "    focus: $("$ADB" shell dumpsys activity activities | grep -m1 -oE 'topResumedActivity=.*' | awk '{print $3}')"
    echo "    receiver: $(receiver_log | tr '\n' ' ')"
  else
    local same=no alert
    [ "$arrived" = "$(sha256sum "$D/$1" | cut -d' ' -f1)" ] && same=yes
    alert=$(dom "document.querySelector('[role=alert]')?.innerText.includes('retirar a localização') ? 'yes' : 'no'")
    if [ -z "$NO_PERMISSION" ]; then
      [ $same = yes ] && [ "$alert" = no ] && pass "$2: identical, with the location, no alert" \
        || fail "$2: identical=$same, alert=$alert"
    else
      [ $same = no ] && [ "$alert" = yes ] && pass "$2: Android altered it, and the app warned" \
        || fail "$2: identical=$same, alert=$alert"
    fi
  fi
  if [ -n "$REMOTE" ]; then there "rm -f '$R/dados/recebidos/$1'"; else rm -f "$D/r/recebidos/$1"; fi
}

# The receiver accepts the app by the number it shows, as a person would.
"$ADB" shell am force-stop "$PACKAGE"
open_app
APP_NUM=$(app_number)
[ -n "$APP_NUM" ] || { echo "could not read the app's number"; exit 2; }
if [ -n "$REMOTE" ]; then
  R=$(there 'mktemp -d /var/tmp/pombo-envia.XXXXXX') || { echo "no SSH to $REMOTE"; exit 2; }
  scp -q "${SSH[@]}" "$BINARY" "$REMOTE:$R/pombo" || { echo "could not copy the binary"; exit 2; }
  RECEIVER_NUM=$(there "'$R/pombo' --dados '$R/dados' identidade" | sed -n 's/^Número de segurança: //p')
  there "nohup '$R/pombo' --dados '$R/dados' receber --porta $PORT --aceitar '$APP_NUM' >'$R/log' 2>&1 </dev/null &
      echo \$! >'$R/pid'"
else
  RECEIVER_NUM=$("$BINARY" --dados "$D/r" identidade | sed -n 's/^Número de segurança: //p')
  "$BINARY" --dados "$D/r" receber --porta "$PORT" --aceitar "$APP_NUM" >"$D/r.log" 2>&1 &
  RPID=$!
fi
FIRST=1
"$ADB" shell am force-stop "$PACKAGE"

echo "== the app's file picker"
for f in pombo-auto-foto.jpg pombo-auto-video.mp4; do
  # Each case starts with the app closed: after a send there is a banner over
  # the list, the cards move down, and the tap would use old positions.
  "$ADB" shell am force-stop "$PACKAGE"
  open_app
  wait_destination || { fail "the app does not see this computer"; break; }
  tap_send || { fail "no send button for this computer"; continue; }
  sleep 2
  tap resource-id option_menu_search || { fail "no search in the picker"; continue; }
  sleep 1
  "$ADB" shell input text "$f"; "$ADB" shell input keyevent KEYCODE_ENTER; sleep 1
  tap text "$f" || { fail "$f does not show in the picker"; "$ADB" shell am force-stop "$PACKAGE"; continue; }
  if [ -n "$FIRST" ]; then
    FIRST=''
    c=$(confirm_destination)
    [ "$c" = confirmed ] && pass "the app asked to compare the destination's number, and it was its own" \
      || fail "destination confirmation: $c"
  fi
  verify "$f" "$f"
done

echo "== share from the «Ficheiros» app"
for f in pombo-auto-foto.jpg pombo-auto-video.mp4; do
  "$ADB" shell am force-stop "$PACKAGE"
  "$ADB" shell am force-stop com.google.android.documentsui
  # Only the test folder is opened: the app's search would show personal files.
  "$ADB" shell am start -a android.intent.action.VIEW -t vnd.android.document/directory \
    -d "content://com.android.externalstorage.documents/document/primary%3ADCIM%2F${ON_DEVICE##*/}" >/dev/null 2>&1
  sleep 3
  p=$(center text "$f"); [ -n "$p" ] || { fail "$f does not show in «Ficheiros»"; continue; }
  "$ADB" shell input swipe $p $p 900 # long press: selects
  sleep 1
  tap resource-id action_menu_share || { fail "no share button"; continue; }
  sleep 2
  tap text "$LABEL" || { fail "«$LABEL» is not in the share sheet"; continue; }
  sleep 3
  close_request
  wait_destination || { fail "the app does not see this computer"; continue; }
  # With shared files, the button sends them without opening a picker.
  # It is pressed only once the button already says «Enviar aqui»: before that
  # the interface does not yet know what was shared, and would open the picker.
  [ "$(dom "(async()=>{ for(let i=0;i<40;i++){ const c=[...document.querySelectorAll('.list .card')].find(c=>c.innerText.includes('$HERE:$PORT')); const b=c?.querySelector('button'); if(b?.textContent.trim()==='Enviar aqui'){ ${BUTTON}'Dispositivos').click(); b.click(); return 'yes' } await new Promise(r=>setTimeout(r,500)) } return 'no' })()")" = yes ] || { fail "the app did not receive the shared file"; continue; }
  verify "$f" "$f through the share sheet"
done

echo
[ $failures = 0 ] && echo "ALL GOOD" || echo "$failures checks failed"
[ $failures = 0 ]
