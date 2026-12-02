#!/usr/bin/env bash
# Deste computador para um aparelho Android, por Wi-Fi. O `adb` (por USB) só
# comanda o aparelho e confere o que chegou; os ficheiros vão pela rede.
#
# Usa a variante de teste (`scripts/apk.sh --teste`), que convive com a app
# instalada. **Desliga o Wi-Fi do aparelho** durante um dos cenários e volta a
# ligá-lo. Só apaga os ficheiros que ele próprio enviou.
#
#   scripts/android.sh            # variáveis: BINARIO, PACOTE, MIB,
#                                 # SEM_CORTE_WIFI=1 (quando o `adb` é por Wi-Fi:
#                                 # desligá-lo cortava também o comando)
set -u

RAIZ=$(cd "$(dirname "$0")/.." && pwd)
BINARIO=${BINARIO:-$RAIZ/target/release/pombo}
PACOTE=${PACOTE:-pt.pombo.correio.teste}
MIB=${MIB:-200}
ADB=${ADB:-${ANDROID_HOME:-$HOME/Android/Sdk}/platform-tools/adb}
[ -x "$BINARIO" ] || { echo "falta $BINARIO — cargo build --release -p pombo-correio"; exit 2; }
"$ADB" get-state >/dev/null 2>&1 || { echo "sem aparelho no adb"; exit 2; }
"$ADB" shell pm list packages | tr -d '\r' | grep -qx "package:$PACOTE" || { echo "falta instalar $PACOTE"; exit 2; }

ip_do_aparelho() { "$ADB" shell ip -4 -o addr show wlan0 2>/dev/null | grep -oE 'inet [0-9.]+' | awk '{print $2}'; }
IP=$(ip_do_aparelho)
[ -n "$IP" ] || { echo "o aparelho não tem Wi-Fi ligado"; exit 2; }

D=$(mktemp -d /var/tmp/pombo-android.XXXXXX)
falhas=0 enviados=()
certo() { echo "  ok: $1"; }
errado() { echo "  FALHOU: $1"; falhas=$((falhas + 1)); }
# Corre um comando dentro da pasta de dados da app.
na_app() { "$ADB" shell "run-as $PACOTE sh -c \"$1\"" | tr -d '\r'; }

limpar() {
  "$ADB" shell svc wifi enable >/dev/null 2>&1
  "$ADB" shell input keyevent KEYCODE_WAKEUP >/dev/null 2>&1
  for f in "${enviados[@]}"; do na_app "rm -f 'recebidos/$f'"; done
  na_app 'rm -f recebidos/*.parcial'
  rm -rf "$D"
}
trap limpar EXIT

# As outras variantes ouvem na mesma porta: param-se (não se desinstalam).
para_as_outras() {
  for p in $("$ADB" shell pm list packages | tr -d '\r' | sed -n 's/^package:\(pt\.pombo\.correio.*\)/\1/p'); do
    [ "$p" = "$PACOTE" ] || "$ADB" shell am force-stop "$p"
  done
}
a_escutar() { curl -sf -m 2 -o /dev/null "http://$IP:53318/identidade"; }
arranca() {
  "$ADB" shell am start -n "$PACOTE/pt.pombo.correio.MainActivity" >/dev/null
  for _ in $(seq 60); do a_escutar && return; sleep 0.5; done
  echo "a app não ficou à escuta em $IP:53318"; exit 2
}

cria() { head -c "$2" /dev/urandom >"$D/$1"; enviados+=("$1"); }
envia() { "$BINARIO" --dados "$D/e" enviar "$D/$1" "$IP:53318" ${CONFIRMAR:+--confirmar "$CONFIRMAR"} >"$D/envio.log" 2>&1; }
compara() {
  local aqui la
  aqui=$(sha256sum <"$D/$1" | cut -d' ' -f1)
  la=$(na_app "sha256sum 'recebidos/${2:-$1}' 2>/dev/null" | cut -d' ' -f1)
  [ "$aqui" = "$la" ] && certo "idêntico: ${2:-$1}" || errado "diferente ou em falta: ${2:-$1}"
}
parcial() { local n; n=$(na_app 'stat -c %s recebidos/*.parcial 2>/dev/null'); echo "${n:-0}"; }
envia_ate() {
  "$BINARIO" --dados "$D/e" enviar "$D/$1" "$IP:53318" ${CONFIRMAR:+--confirmar "$CONFIRMAR"} >"$D/envio.log" 2>&1 &
  EPID=$!
  while kill -0 $EPID 2>/dev/null && [ "$(parcial)" -lt "$2" ]; do sleep 0.05; done
  kill -0 $EPID 2>/dev/null || errado "o envio acabou antes do corte: nada se testou"
}
metrica() { na_app 'cat metricas/eventos.jsonl 2>/dev/null' | grep -c "\"$1\""; }

para_as_outras
"$ADB" shell input keyevent KEYCODE_WAKEUP
arranca
# A app mostra o número nas Definições, fora do alcance do guião. Um envio
# sem ele não manda nada e diz qual é; o guião aceita-o, porque o que aqui
# se ensaia é a transferência, não a comparação.
CONFIRMAR=$("$BINARIO" --dados "$D/e" enviar "$0" "$IP:53318" | sed -n 's/.*--confirmar "\(.*\)"/\1/p')
[ -n "$CONFIRMAR" ] || { echo "a app não deu o número de segurança"; exit 2; }
# Avalia JavaScript na WebView da app (só a variante de teste o permite).
dom() {
  local pid
  pid=$("$ADB" shell pidof "$PACOTE" | tr -d '\r')
  "$ADB" forward tcp:9333 "localabstract:webview_devtools_remote_$pid" >/dev/null
  node --input-type=module -e '
    const paginas = await (await fetch("http://127.0.0.1:9333/json")).json();
    const ws = new WebSocket(paginas.find((p) => p.type === "page").webSocketDebuggerUrl);
    await new Promise((r) => (ws.onopen = r));
    ws.send(JSON.stringify({ id: 1, method: "Runtime.evaluate",
      params: { expression: process.argv[1], returnByValue: true, awaitPromise: true } }));
    ws.onmessage = (m) => { const d = JSON.parse(m.data); if (d.id !== 1) return;
      console.log(d.result.result.value ?? ""); ws.close(); };
  ' "$1"
}
echo "== aceitação na app"
# O primeiro envio é recusado e a app pergunta; aceita-se só se o cartão mostrar
# o número que este computador mostra.
NUM_E=$("$BINARIO" --dados "$D/e" identidade | sed -n 's/^Número de segurança: //p')
"$BINARIO" --dados "$D/e" enviar "$0" "$IP:53318" --confirmar "$CONFIRMAR" >"$D/envio.log" 2>&1; rc=$?
[ $rc = 4 ] && certo "recusado enquanto não foi aceite (4)" || errado "o envio de um desconhecido saiu com $rc"
r=$(dom "(async()=>{ for(let i=0;i<20;i++){ const c=[...document.querySelectorAll('[role=alert]')].find(c=>c.innerText.includes('Aceitar este aparelho')); if(c){ if(!c.innerText.includes('$NUM_E')) return 'outro número'; [...c.querySelectorAll('button')].find(b=>b.textContent.trim()==='Aceitar').click(); return 'aceite' } await new Promise(r=>setTimeout(r,500)) } return 'sem pedido' })()")
[ "$r" = aceite ] && certo "a app mostrou o pedido com o número deste computador, e aceitou-se" || { errado "aceitação na app: $r"; exit 1; }
sleep 1
GRANDE=$((MIB * 1048576))

echo "== descoberta"
"$BINARIO" --dados "$D/e" dispositivos >"$D/lista" 2>&1
grep -q "$IP:53318" "$D/lista" && certo "$(grep "$IP:53318" "$D/lista" | sed 's/^ *//')" || errado "o aparelho não apareceu na rede"

echo "== envio simples ($MIB MiB)"
cria pombo-teste-grande.bin $GRANDE
t0=$(date +%s.%N); envia pombo-teste-grande.bin; rc=$?; t1=$(date +%s.%N)
[ $rc = 0 ] && certo "$(awk "BEGIN{printf \"%.0f MB/s\", $GRANDE/1e6/($t1-$t0)}") (inclui o manifesto)" || errado "$(tail -n1 "$D/envio.log")"
compara pombo-teste-grande.bin

echo "== ficheiro vazio, e o mesmo nome duas vezes"
cria pombo-teste-vazio.bin 0
envia pombo-teste-vazio.bin; compara pombo-teste-vazio.bin
cria pombo-teste-nome.bin 100000; envia pombo-teste-nome.bin
primeiro=$(na_app "sha256sum recebidos/pombo-teste-nome.bin" | cut -d' ' -f1)
head -c 200000 /dev/urandom >"$D/pombo-teste-nome.bin"; envia pombo-teste-nome.bin
enviados+=("pombo-teste-nome (1).bin")
compara pombo-teste-nome.bin "pombo-teste-nome (1).bin"
[ "$(na_app "sha256sum recebidos/pombo-teste-nome.bin" | cut -d' ' -f1)" = "$primeiro" ] && certo "o primeiro ficou intacto" || errado "o primeiro mudou"

echo "== app em segundo plano e ecrã apagado"
"$ADB" shell input keyevent KEYCODE_HOME
"$ADB" shell input keyevent KEYCODE_SLEEP
sleep 20
cria pombo-teste-fundo.bin $((GRANDE / 2))
envia pombo-teste-fundo.bin && certo "recebeu com o ecrã apagado" || errado "$(tail -n1 "$D/envio.log")"
compara pombo-teste-fundo.bin
"$ADB" shell input keyevent KEYCODE_WAKEUP

echo "== app morta a meio, e retoma"
cria pombo-teste-morta.bin $GRANDE
envia_ate pombo-teste-morta.bin $((GRANDE / 3))
"$ADB" shell am force-stop "$PACOTE"
wait $EPID; rc=$?
[ $rc = 1 ] && certo "o emissor saiu com 1: $(grep -o 'Falhou.*' "$D/envio.log")" || errado "o emissor saiu com $rc"
arranca
envia pombo-teste-morta.bin
grep -q 'A retomar' "$D/envio.log" && certo "$(grep -o 'A retomar.*' "$D/envio.log" | head -1)" || errado "não retomou"
compara pombo-teste-morta.bin

if [ -z "${SEM_CORTE_WIFI:-}" ]; then
echo "== Wi-Fi do aparelho desligado a meio, e retoma"
cria pombo-teste-wifi.bin $GRANDE
antes=$(metrica rececao_falhou)
envia_ate pombo-teste-wifi.bin $((GRANDE / 3))
"$ADB" shell svc wifi disable
t0=$SECONDS
while kill -0 $EPID 2>/dev/null && [ $((SECONDS - t0)) -lt 100 ]; do sleep 1; done
if kill -0 $EPID 2>/dev/null; then errado "o emissor ficou preso"; kill -9 $EPID
else wait $EPID; rc=$?
  [ $rc = 1 ] && certo "o emissor desistiu ao fim de $((SECONDS - t0)) s: $(grep -o 'Falhou.*' "$D/envio.log")" || errado "o emissor saiu com $rc"
fi
sleep 3
[ "$(metrica rececao_falhou)" -gt "$antes" ] && certo "a app deu a receção por falhada" || errado "a app não deu pela falha"
"$ADB" shell svc wifi enable
for _ in $(seq 60); do IP=$(ip_do_aparelho); [ -n "$IP" ] && a_escutar && break; sleep 1; done
a_escutar && certo "a app voltou a responder com o Wi-Fi ligado" || errado "a app não voltou a responder"
envia pombo-teste-wifi.bin
grep -q 'A retomar' "$D/envio.log" && certo "$(grep -o 'A retomar.*' "$D/envio.log" | head -1)" || errado "não retomou: $(tail -n1 "$D/envio.log")"
compara pombo-teste-wifi.bin
else
  echo "== Wi-Fi do aparelho desligado a meio: saltado"
fi

echo
[ $falhas = 0 ] && echo "TUDO CERTO" || echo "$falhas verificações falharam"
[ $falhas = 0 ]
