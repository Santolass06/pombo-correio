#!/usr/bin/env bash
# Entre este computador (Linux) e um Windows na mesma rede, nos dois sentidos.
# O SSH só comanda o Windows; os ficheiros vão pela rede local.
#
#   scripts/windows.sh UTILIZADOR@HOST IP_DO_WINDOWS CAMINHO/pombo.exe
#   scripts/windows.sh UTILIZADOR@HOST IP_DO_WINDOWS 'la:C:\caminho\pombo.exe'
#
# O `pombo.exe` vem do artefacto `pombo-windows` da integração contínua; com
# `la:` usa-se um que já está no Windows (por exemplo numa pasta excluída no
# antivírus), e não se copia nem apaga. Os dados vão para uma subpasta ao lado
# do programa (ou de %TEMP%, quando é copiado), apagada no fim. Variáveis: BINARIO,
# PORTA, MIB. As duas firewalls têm de deixar entrar a PORTA.
set -u

WIN=${1:?falta UTILIZADOR@HOST}
IP=${2:?falta o IP do Windows}
EXE=${3:?falta o caminho do pombo.exe}
RAIZ=$(cd "$(dirname "$0")/.." && pwd)
BINARIO=${BINARIO:-$RAIZ/target/release/pombo}
PORTA=${PORTA:-53911}
MIB=${MIB:-600}
MEU_IP=$(ip -4 route get "$IP" | grep -oE 'src [0-9.]+' | awk '{print $2}')
[ -x "$BINARIO" ] || { echo "falta $BINARIO"; exit 2; }

D=$(mktemp -d /var/tmp/pombo-windows.XXXXXX)
falhas=0 RPID='' LPID=''
certo() { echo "  ok: $1"; }
errado() { echo "  FALHOU: $1"; falhas=$((falhas + 1)); }

SSH=(-o BatchMode=yes -o ConnectTimeout=20 -o LogLevel=ERROR -o ControlMaster=auto
     -o "ControlPath=$D/ssh" -o ControlPersist=120)
PASTA='pombo-teste-automatico' # dentro de %TEMP%
# Onde estão o programa e os dados, como expressões PowerShell.
if [[ $EXE == la:* ]]; then
  PROGRAMA="'${EXE#la:}'"
  BASE="(Split-Path '${EXE#la:}')"
else
  PROGRAMA="(Join-Path \$env:TEMP '$PASTA\\pombo.exe')"
  BASE='$env:TEMP'
fi
# Um comando PowerShell de uma linha, entregue pela entrada.
ps_() {
  ssh "${SSH[@]}" "$WIN" 'powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command -' \
    <<<"\$ProgressPreference='SilentlyContinue'; \$p=Join-Path $BASE '$PASTA'; $1" | tr -d '\r'
}
# Só os processos deste teste: reconhecem-se pela pasta de dados.
parar="Get-CimInstance Win32_Process -Filter \"Name='pombo.exe'\" | Where-Object { \$_.CommandLine -like '*$PASTA*' } | ForEach-Object { Stop-Process -Id \$_.ProcessId -Force }"

limpar() {
  ps_ "$parar; Start-Sleep -m 500; Remove-Item -Recurse -Force \$p -ErrorAction SilentlyContinue" >/dev/null
  [ -n "$RPID" ] && kill $RPID 2>/dev/null
  [ -n "$LPID" ] && kill $LPID 2>/dev/null
  ssh "${SSH[@]}" -O exit "$WIN" 2>/dev/null
  rm -rf "$D"
}
trap limpar EXIT

ps_ "New-Item -ItemType Directory -Force \$p | Out-Null" || { echo "sem SSH para $WIN"; exit 2; }
if [[ $EXE == la:* ]]; then
  ps_ "Test-Path -LiteralPath $PROGRAMA" | grep -q True || { echo "não existe no Windows: ${EXE#la:}"; exit 2; }
else
  scp -q "${SSH[@]}" "$EXE" "$WIN:AppData/Local/Temp/$PASTA/pombo.exe" || { echo "não consegui copiar"; exit 2; }
fi

# Cada recetor aceita o emissor pelo número que ele mostra.
NUM_E=$("$BINARIO" --dados "$D/e" identidade | sed -n 's/^Número de segurança: //p')
arranca() {
  ssh "${SSH[@]}" -o ControlPath=none "$WIN" \
    "powershell -NoProfile -NonInteractive -Command \"& $PROGRAMA --dados (Join-Path $BASE '$PASTA\\r') receber --porta $PORTA --aceitar '$NUM_E'\"" >>"$D/r.log" 2>&1 &
  RPID=$!
  for _ in $(seq 60); do curl -sf -m 1 -o /dev/null "http://$IP:$PORTA/identidade" && return; sleep 0.5; done
  errado "não chego a $IP:$PORTA (a app arrancou? há outra firewall, de um antivírus?)"
  tail -5 "$D/r.log"
  mata
  return 1
}
mata() { ps_ "$parar" >/dev/null; wait $RPID 2>/dev/null; sleep 1; }
envia() { "$BINARIO" --dados "$D/e" enviar "$D/$1" "$IP:$PORTA" ${CONFIRMAR:+--confirmar "$CONFIRMAR"} >"$D/envio.log" 2>&1; }
resumo_la() { ps_ "(Get-FileHash -LiteralPath \"\$p\\r\\recebidos\\$1\" -Algorithm SHA256 -ErrorAction SilentlyContinue).Hash" | tr 'A-F' 'a-f'; }
compara() {
  local aqui
  aqui=$(sha256sum <"$D/$1" | cut -d' ' -f1)
  [ "$aqui" = "$(resumo_la "${2:-$1}")" ] && certo "idêntico: ${2:-$1}" || errado "diferente ou em falta: ${2:-$1}"
}
# Espera, do lado do Windows, até o parcial passar de $1 bytes. O ficheiro
# tem de ser aberto: o tamanho dado pela listagem da pasta atrasa-se.
espera_la() {
  ps_ "\$fim=(Get-Date).AddSeconds(60); while((Get-Date) -lt \$fim){ \$f=Get-ChildItem \"\$p\\r\\recebidos\\*.parcial\" -ErrorAction SilentlyContinue | Select-Object -First 1; if(\$f){ \$s=[IO.File]::Open(\$f.FullName,'Open','Read','ReadWrite,Delete'); \$n=\$s.Length; \$s.Close(); if(\$n -ge $1){ $2; 'chegou'; break } }; Start-Sleep -m 10 }" | grep -q chegou
}
cria() { head -c "$2" /dev/urandom >"$D/$1"; }
GRANDE=$((MIB * 1048576))

# Se este computador não chegar ao Windows, o outro sentido prova-se na mesma.
linux_para_windows() {
arranca || return
# O número que o recetor mostra: é o que uma pessoa compararia.
CONFIRMAR=$(ps_ "& $PROGRAMA --dados (Join-Path $BASE '$PASTA\\r') identidade" | sed -n 's/^N.*mero de seguran.*: //p')
"$BINARIO" --dados "$D/e" dispositivos >"$D/lista" 2>&1
grep -q "$IP:$PORTA" "$D/lista" && certo "descoberto: $(grep "$IP:$PORTA" "$D/lista" | sed 's/^ *//')" || errado "o Windows não apareceu na descoberta"
cria grande.bin $GRANDE
t0=$(date +%s.%N); envia grande.bin; rc=$?; t1=$(date +%s.%N)
[ $rc = 0 ] && certo "$(awk "BEGIN{printf \"%.0f MB/s\", $GRANDE/1e6/($t1-$t0)}") (inclui o manifesto)" || errado "$(tail -n1 "$D/envio.log")"
compara grande.bin
ps_ "Remove-Item \"\$p\\r\\recebidos\\grande.bin\"" >/dev/null

echo "== nomes que o Windows não aceita, ficheiro vazio e nome repetido"
cria "gravacao 23:04.bin" 50000; envia "gravacao 23:04.bin"; compara "gravacao 23:04.bin" "gravacao 23_04.bin"
cria CON.txt 100; envia CON.txt; compara CON.txt _CON.txt
cria vazio.bin 0; envia vazio.bin; compara vazio.bin
cria nome.bin 1000; envia nome.bin; primeiro=$(resumo_la nome.bin)
cria nome.bin 2000; envia nome.bin; compara nome.bin "nome (1).bin"
[ "$(resumo_la nome.bin)" = "$primeiro" ] && certo "o primeiro ficou intacto" || errado "o primeiro mudou"

echo "== recetor morto a meio, parcial estragado e retoma"
envia grande.bin & EPID=$!
espera_la $((GRANDE / 3)) "$parar" || errado "não chegou a meio"
wait $EPID; rc=$?; wait $RPID 2>/dev/null
[ $rc = 1 ] && certo "o emissor saiu com 1: $(grep -ao 'Falhou.*' "$D/envio.log")" || errado "o emissor saiu com $rc"
ps_ "\$f=(Get-ChildItem \"\$p\\r\\recebidos\\*.parcial\").FullName; \$s=[IO.File]::Open(\$f,'Open','ReadWrite'); \$s.Position=3000000; \$s.WriteByte(88); \$s.WriteByte(89); \$s.Position=\$s.Length; \$s.Write((New-Object byte[] 12345),0,12345); \$s.Close()" >/dev/null
arranca
envia grande.bin
grep -q 'A retomar' "$D/envio.log" && certo "$(grep -ao 'A retomar.*' "$D/envio.log" | head -1)" || errado "não retomou"
compara grande.bin
ps_ "Remove-Item \"\$p\\r\\recebidos\\grande.bin\"" >/dev/null

echo "== emissor morto a meio"
"$BINARIO" --dados "$D/e" enviar "$D/grande.bin" "$IP:$PORTA" ${CONFIRMAR:+--confirmar "$CONFIRMAR"} >"$D/envio.log" 2>&1 & EPID=$!
espera_la $((GRANDE / 4)) "\$null" || errado "não chegou a meio"
kill -9 $EPID 2>/dev/null; wait $EPID 2>/dev/null; rc=$?
[ $rc = 137 ] || errado "o emissor já tinha acabado ($rc)"
sleep 5
grep -aq 'Falhou' <(tail -n3 "$D/r.log") && certo "o Windows deu a receção por falhada" || errado "o Windows não deu pela queda"
envia grande.bin; compara grande.bin
mata; RPID=''
}

echo "== Linux → Windows"
linux_para_windows

echo "== Windows → Linux"
NUM_WIN=$(ps_ "& $PROGRAMA --dados \"\$p\\e\" identidade" | sed -n 's/^N.*mero de seguran.*: //p')
"$BINARIO" --dados "$D/aqui" receber --porta "$PORTA" --aceitar "$NUM_WIN" >"$D/aqui.log" 2>&1 & LPID=$!
for _ in $(seq 50); do ss -ltn | grep -q ":$PORTA " && break; sleep 0.1; done
NUMERO_AQUI=$("$BINARIO" --dados "$D/aqui" identidade | sed -n 's/^Número de segurança: //p')
soma=$(ps_ "\$b=New-Object byte[] (200MB); (New-Object Random).NextBytes(\$b); [IO.File]::WriteAllBytes(\"\$p\\do-windows.bin\",\$b); (Get-FileHash \"\$p\\do-windows.bin\" -Algorithm SHA256).Hash" | tr 'A-F' 'a-f')
rc=$(ps_ "\$t=Measure-Command { & $PROGRAMA --dados \"\$p\\e\" enviar \"\$p\\do-windows.bin\" $MEU_IP:$PORTA --confirmar '$NUMERO_AQUI' | Out-Null }; \"\$LASTEXITCODE \$([math]::Round(200MB/1e6/\$t.TotalSeconds))\"")
[ "${rc%% *}" = 0 ] && certo "envio de 200 MiB a ${rc##* } MB/s" || errado "o Windows saiu com ${rc%% *}"
[ "$soma" = "$(sha256sum <"$D/aqui/recebidos/do-windows.bin" 2>/dev/null | cut -d' ' -f1)" ] && certo "idêntico: do-windows.bin" || errado "diferente ou em falta: do-windows.bin"
ps_ "& $PROGRAMA --dados \"\$p\\e\" dispositivos" >"$D/lista-la"
grep -aq "$MEU_IP:$PORTA" "$D/lista-la" && certo "o Windows descobre este computador" || errado "o Windows não descobre este computador: $(tail -n2 "$D/lista-la" | tr '\n' ' ')"
rc=$(ps_ "& $PROGRAMA --dados \"\$p\\e\" enviar \"\$p\\do-windows.bin\" ${MEU_IP}:1 *>\$null; \$LASTEXITCODE")
[ "$rc" = 1 ] && certo "porta fechada: o Windows sai com 1" || errado "porta fechada: $rc"

echo
[ $falhas = 0 ] && echo "TUDO CERTO" || echo "$falhas verificações falharam"
[ $falhas = 0 ]
