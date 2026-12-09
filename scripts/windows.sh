#!/usr/bin/env bash
if [ "${1:-}" = --help ] || [ "${1:-}" = -h ]; then
  cat <<'HELP'
Between this computer (Linux) and a Windows machine on the same network, in
both directions. SSH only drives Windows; the files go over the local network.

  scripts/windows.sh USER@HOST WINDOWS_IP PATH/pombo.exe
  scripts/windows.sh USER@HOST WINDOWS_IP 'remote:C:\path\pombo.exe'

`pombo.exe` comes from the CI's `pombo-windows` artifact; with `remote:` one
already on Windows is used (for example in a folder excluded from the
antivirus), and it is neither copied nor deleted. The data goes into a
subfolder next to the program (or in %TEMP%, when it is copied), deleted at
the end. Variables: BINARY, PORT, MIB. Both firewalls must let PORT in.

Notes:
  - inside %TEMP%
  - Where the program and the data are, as PowerShell expressions.
  - A one-line PowerShell command, handed over through the input.
  - Only this test's processes: they are recognized by the data folder.
  - Each receiver accepts the sender by the number it shows.
  - Waits, on the Windows side, until the partial passes $1 bytes. The file has
    to be opened: the size given by the folder listing lags behind.
  - If this computer cannot reach Windows, the other direction is still proven.
  - The number the receiver shows: the one a person would compare.
HELP
  exit 0
fi
set -u

WIN=${1:?USER@HOST missing}
IP=${2:?Windows IP missing}
EXE=${3:?path to pombo.exe missing}
ROOT=$(cd "$(dirname "$0")/.." && pwd)
BINARY=${BINARY:-$ROOT/target/release/pombo}
PORT=${PORT:-53911}
MIB=${MIB:-600}
MY_IP=$(ip -4 route get "$IP" | grep -oE 'src [0-9.]+' | awk '{print $2}')
[ -x "$BINARY" ] || { echo "$BINARY missing"; exit 2; }

D=$(mktemp -d /var/tmp/pombo-windows.XXXXXX)
failures=0 RPID='' LPID=''
pass() { echo "  ok: $1"; }
fail() { echo "  FAILED: $1"; failures=$((failures + 1)); }

SSH=(-o BatchMode=yes -o ConnectTimeout=20 -o LogLevel=ERROR -o ControlMaster=auto
     -o "ControlPath=$D/ssh" -o ControlPersist=120)
FOLDER='pombo-test-automatic'
if [[ $EXE == remote:* ]]; then
  PROGRAM="'${EXE#remote:}'"
  BASE="(Split-Path '${EXE#remote:}')"
else
  PROGRAM="(Join-Path \$env:TEMP '$FOLDER\\pombo.exe')"
  BASE='$env:TEMP'
fi
ps_() {
  ssh "${SSH[@]}" "$WIN" 'powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command -' \
    <<<"\$ProgressPreference='SilentlyContinue'; \$p=Join-Path $BASE '$FOLDER'; $1" | tr -d '\r'
}
stop="Get-CimInstance Win32_Process -Filter \"Name='pombo.exe'\" | Where-Object { \$_.CommandLine -like '*$FOLDER*' } | ForEach-Object { Stop-Process -Id \$_.ProcessId -Force }"

cleanup() {
  ps_ "$stop; Start-Sleep -m 500; Remove-Item -Recurse -Force \$p -ErrorAction SilentlyContinue" >/dev/null
  [ -n "$RPID" ] && kill $RPID 2>/dev/null
  [ -n "$LPID" ] && kill $LPID 2>/dev/null
  ssh "${SSH[@]}" -O exit "$WIN" 2>/dev/null
  rm -rf "$D"
}
trap cleanup EXIT

ps_ "New-Item -ItemType Directory -Force \$p | Out-Null" || { echo "no SSH to $WIN"; exit 2; }
if [[ $EXE == remote:* ]]; then
  ps_ "Test-Path -LiteralPath $PROGRAM" | grep -q True || { echo "does not exist on Windows: ${EXE#remote:}"; exit 2; }
else
  scp -q "${SSH[@]}" "$EXE" "$WIN:AppData/Local/Temp/$FOLDER/pombo.exe" || { echo "could not copy"; exit 2; }
fi

SENDER_NUM=$("$BINARY" --data "$D/e" identity | sed -n 's/^Safety number: //p')
start() {
  ssh "${SSH[@]}" -o ControlPath=none "$WIN" \
    "powershell -NoProfile -NonInteractive -Command \"& $PROGRAM --data (Join-Path $BASE '$FOLDER\\r') receive --port $PORT --accept '$SENDER_NUM'\"" >>"$D/r.log" 2>&1 &
  RPID=$!
  for _ in $(seq 60); do curl -sf -m 1 -o /dev/null "http://$IP:$PORT/identity" && return; sleep 0.5; done
  fail "cannot reach $IP:$PORT (did the app start? is there another firewall, from an antivirus?)"
  tail -5 "$D/r.log"
  kill_receiver
  return 1
}
kill_receiver() { ps_ "$stop" >/dev/null; wait $RPID 2>/dev/null; sleep 1; }
send() { "$BINARY" --data "$D/e" send "$D/$1" "$IP:$PORT" ${CONFIRM:+--confirm "$CONFIRM"} >"$D/send.log" 2>&1; }
remote_hash() { ps_ "(Get-FileHash -LiteralPath \"\$p\\r\\received\\$1\" -Algorithm SHA256 -ErrorAction SilentlyContinue).Hash" | tr 'A-F' 'a-f'; }
compare() {
  local here
  here=$(sha256sum <"$D/$1" | cut -d' ' -f1)
  [ "$here" = "$(remote_hash "${2:-$1}")" ] && pass "identical: ${2:-$1}" || fail "different or missing: ${2:-$1}"
}
wait_remote() {
  ps_ "\$end=(Get-Date).AddSeconds(60); while((Get-Date) -lt \$end){ \$f=Get-ChildItem \"\$p\\r\\received\\*.partial\" -ErrorAction SilentlyContinue | Select-Object -First 1; if(\$f){ \$s=[IO.File]::Open(\$f.FullName,'Open','Read','ReadWrite,Delete'); \$n=\$s.Length; \$s.Close(); if(\$n -ge $1){ $2; 'reached'; break } }; Start-Sleep -m 10 }" | grep -q reached
}
create() { head -c "$2" /dev/urandom >"$D/$1"; }
LARGE=$((MIB * 1048576))

linux_to_windows() {
start || return
CONFIRM=$(ps_ "& $PROGRAM --data (Join-Path $BASE '$FOLDER\\r') identity" | sed -n 's/^N.*mero de seguran.*: //p')
"$BINARY" --data "$D/e" devices >"$D/list" 2>&1
grep -q "$IP:$PORT" "$D/list" && pass "discovered: $(grep "$IP:$PORT" "$D/list" | sed 's/^ *//')" || fail "Windows did not show up in discovery"
create grande.bin $LARGE
t0=$(date +%s.%N); send grande.bin; rc=$?; t1=$(date +%s.%N)
[ $rc = 0 ] && pass "$(awk "BEGIN{printf \"%.0f MB/s\", $LARGE/1e6/($t1-$t0)}") (manifest included)" || fail "$(tail -n1 "$D/send.log")"
compare grande.bin
ps_ "Remove-Item \"\$p\\r\\received\\grande.bin\"" >/dev/null

echo "== names Windows does not accept, empty file and repeated name"
create "gravacao 23:04.bin" 50000; send "gravacao 23:04.bin"; compare "gravacao 23:04.bin" "gravacao 23_04.bin"
create CON.txt 100; send CON.txt; compare CON.txt _CON.txt
create vazio.bin 0; send vazio.bin; compare vazio.bin
create nome.bin 1000; send nome.bin; first=$(remote_hash nome.bin)
create nome.bin 2000; send nome.bin; compare nome.bin "nome (1).bin"
[ "$(remote_hash nome.bin)" = "$first" ] && pass "the first stayed intact" || fail "the first changed"

echo "== receiver killed halfway, corrupted partial and resume"
send grande.bin & SPID=$!
wait_remote $((LARGE / 3)) "$stop" || fail "did not get halfway"
wait $SPID; rc=$?; wait $RPID 2>/dev/null
[ $rc = 1 ] && pass "the sender exited with 1: $(grep -ao 'Failed.*' "$D/send.log")" || fail "the sender exited with $rc"
ps_ "\$f=(Get-ChildItem \"\$p\\r\\received\\*.partial\").FullName; \$s=[IO.File]::Open(\$f,'Open','ReadWrite'); \$s.Position=3000000; \$s.WriteByte(88); \$s.WriteByte(89); \$s.Position=\$s.Length; \$s.Write((New-Object byte[] 12345),0,12345); \$s.Close()" >/dev/null
start
send grande.bin
grep -q 'Resuming' "$D/send.log" && pass "$(grep -ao 'Resuming.*' "$D/send.log" | head -1)" || fail "did not resume"
compare grande.bin
ps_ "Remove-Item \"\$p\\r\\received\\grande.bin\"" >/dev/null

echo "== sender killed halfway"
"$BINARY" --data "$D/e" send "$D/grande.bin" "$IP:$PORT" ${CONFIRM:+--confirm "$CONFIRM"} >"$D/send.log" 2>&1 & SPID=$!
wait_remote $((LARGE / 4)) "\$null" || fail "did not get halfway"
kill -9 $SPID 2>/dev/null; wait $SPID 2>/dev/null; rc=$?
[ $rc = 137 ] || fail "the sender had already finished ($rc)"
sleep 5
grep -aq 'Failed' <(tail -n3 "$D/r.log") && pass "Windows reported the reception as failed" || fail "Windows did not notice the drop"
send grande.bin; compare grande.bin
kill_receiver; RPID=''
}

echo "== Linux → Windows"
linux_to_windows

echo "== Windows → Linux"
WIN_NUM=$(ps_ "& $PROGRAM --data \"\$p\\e\" identity" | sed -n 's/^N.*mero de seguran.*: //p')
"$BINARY" --data "$D/here" receive --port "$PORT" --accept "$WIN_NUM" >"$D/here.log" 2>&1 & LPID=$!
for _ in $(seq 50); do ss -ltn | grep -q ":$PORT " && break; sleep 0.1; done
HERE_NUM=$("$BINARY" --data "$D/here" identity | sed -n 's/^Safety number: //p')
sum=$(ps_ "\$b=New-Object byte[] (200MB); (New-Object Random).NextBytes(\$b); [IO.File]::WriteAllBytes(\"\$p\\do-windows.bin\",\$b); (Get-FileHash \"\$p\\do-windows.bin\" -Algorithm SHA256).Hash" | tr 'A-F' 'a-f')
rc=$(ps_ "\$t=Measure-Command { & $PROGRAM --data \"\$p\\e\" send \"\$p\\do-windows.bin\" $MY_IP:$PORT --confirm '$HERE_NUM' | Out-Null }; \"\$LASTEXITCODE \$([math]::Round(200MB/1e6/\$t.TotalSeconds))\"")
[ "${rc%% *}" = 0 ] && pass "200 MiB sent at ${rc##* } MB/s" || fail "Windows exited with ${rc%% *}"
[ "$sum" = "$(sha256sum <"$D/here/received/do-windows.bin" 2>/dev/null | cut -d' ' -f1)" ] && pass "identical: do-windows.bin" || fail "different or missing: do-windows.bin"
ps_ "& $PROGRAM --data \"\$p\\e\" devices" >"$D/remote-list"
grep -aq "$MY_IP:$PORT" "$D/remote-list" && pass "Windows discovers this computer" || fail "Windows does not discover this computer: $(tail -n2 "$D/remote-list" | tr '\n' ' ')"
rc=$(ps_ "& $PROGRAM --data \"\$p\\e\" send \"\$p\\do-windows.bin\" ${MY_IP}:1 *>\$null; \$LASTEXITCODE")
[ "$rc" = 1 ] && pass "closed port: Windows exits with 1" || fail "closed port: $rc"

echo
[ $failures = 0 ] && echo "ALL GOOD" || echo "$failures checks failed"
[ $failures = 0 ]
