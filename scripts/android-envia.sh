#!/usr/bin/env bash
# De um aparelho Android para este computador: uma foto e um vídeo **com
# localização**, escolhidos no seletor da app e partilhados a partir da app
# «Ficheiros». Cada um tem de chegar byte a byte.
#
# Precisa de: a variante de teste instalada (`scripts/apk.sh --teste`), com a
# permissão de «fotos e vídeos» concedida; o aparelho desbloqueado, por USB; a
# porta aberta na firewall deste computador; `magick`, `ffmpeg` e Node 22+.
# Os ficheiros de teste têm coordenadas inventadas e apagam-se no fim. O seletor
# mostra ficheiros pessoais: o guião só lê e imprime os nós do teste.
#
#   scripts/android-envia.sh      # variáveis: BINARIO, PACOTE, PORTA
#   REMOTO=host ENDERECO=ip scripts/android-envia.sh   # recebe noutra máquina
#                                 # Linux (SSH), em vez deste computador
#   SEM_PERMISSAO=1 scripts/android-envia.sh   # com a permissão recusada: cada
#                                 # envio tem de mostrar o alerta (e chega
#                                 # alterado, que é o defeito que o alerta avisa)
set -u

RAIZ=$(cd "$(dirname "$0")/.." && pwd)
BINARIO=${BINARIO:-$RAIZ/target/release/pombo}
PACOTE=${PACOTE:-pt.pombo.correio.teste}
ROTULO=${ROTULO:-Pombo (teste)}
PORTA=${PORTA:-53911}
ADB=${ADB:-${ANDROID_HOME:-$HOME/Android/Sdk}/platform-tools/adb}
[ -x "$BINARIO" ] || { echo "falta $BINARIO — cargo build --release -p pombo-correio"; exit 2; }
"$ADB" get-state >/dev/null 2>&1 || { echo "sem aparelho no adb"; exit 2; }
SEM_PERMISSAO=${SEM_PERMISSAO:-}
QUERO=$([ -n "$SEM_PERMISSAO" ] && echo false || echo true)
"$ADB" shell dumpsys package "$PACOTE" | grep -q "ACCESS_MEDIA_LOCATION: granted=$QUERO" ||
  { echo "esperava a permissão de localização de multimédia com granted=$QUERO"; exit 2; }
"$ADB" shell dumpsys window | grep -q 'isKeyguardShowing=false' || { echo "desbloqueia o aparelho"; exit 2; }
IP_APARELHO=$("$ADB" shell ip -4 -o addr show wlan0 | grep -oE 'inet [0-9.]+' | awk '{print $2}')
REMOTO=${REMOTO:-}
if [ -n "$REMOTO" ]; then
  AQUI=${ENDERECO:?com REMOTO é preciso ENDERECO}
else
  AQUI=$(ip -4 route get "$IP_APARELHO" | grep -oE 'src [0-9.]+' | awk '{print $2}')
fi

D=$(mktemp -d /var/tmp/pombo-envia.XXXXXX)
NO_APARELHO=/sdcard/DCIM/pombo-teste-auto
ANTES=$("$ADB" shell settings get global stay_on_while_plugged_in | tr -d '\r')
falhas=0 RPID='' R=''
SSH=(-o BatchMode=yes -o ConnectTimeout=20 -o ControlMaster=auto
     -o "ControlPath=$D/ssh" -o ControlPersist=120)
# Guião bash do lado de quem recebe, quando é outra máquina.
la() { ssh "${SSH[@]}" "$REMOTO" bash -s <<<"$1"; }
certo() { echo "  ok: $1"; }
errado() { echo "  FALHOU: $1"; falhas=$((falhas + 1)); }
limpar() {
  [ -n "$RPID" ] && kill $RPID 2>/dev/null
  if [ -n "$R" ]; then
    la "kill \$(cat '$R/pid') 2>/dev/null; rm -rf '$R'"
    ssh "${SSH[@]}" -O exit "$REMOTO" 2>/dev/null
  fi
  "$ADB" shell rm -rf "$NO_APARELHO"
  "$ADB" shell content call --uri content://media --method scan_volume --arg external_primary >/dev/null 2>&1
  "$ADB" shell am force-stop "$PACOTE"
  "$ADB" shell settings put global stay_on_while_plugged_in "$ANTES"
  "$ADB" forward --remove tcp:9333 >/dev/null 2>&1
  rm -rf "$D"
}
trap limpar EXIT
"$ADB" shell svc power stayon usb

# --- ficheiros de teste -------------------------------------------------------
magick -size 640x480 gradient:navy-orange "$D/base.jpg"
ffmpeg -v error -y -f lavfi -i testsrc=size=320x240:rate=15 -t 2 -pix_fmt yuv420p "$D/base.mp4"
# Coordenadas inventadas, no formato que as câmaras usam: EXIF GPS na foto e o
# átomo `©xyz` no vídeo.
python3 -I - "$D" <<'EOF'
import struct, sys, time
d = sys.argv[1]
marca = str(int(time.time()))
def ifd(entradas, offset):
    cab = struct.pack("<H", len(entradas)); dados = b""; corpo = b""
    fim = offset + 2 + 12 * len(entradas) + 4
    for tag, tipo, n, val in entradas:
        if len(val) <= 4: campo = val.ljust(4, b"\0")
        else: campo = struct.pack("<I", fim + len(dados)); dados += val
        corpo += struct.pack("<HHI", tag, tipo, n) + campo
    return cab + corpo + struct.pack("<I", 0) + dados
rac = lambda *v: b"".join(struct.pack("<II", x, 1) for x in v)
tiff = (b"II*\0" + struct.pack("<I", 8) + ifd([(0x8825, 4, 1, struct.pack("<I", 26))], 8)
        + ifd([(1, 2, 2, b"N\0"), (2, 5, 3, rac(12, 34, 56)), (3, 2, 2, b"W\0"), (4, 5, 3, rac(98, 7, 6))], 26))
app1 = b"Exif\0\0" + tiff
base = open(d + "/base.jpg", "rb").read()
com = b"\xff\xfe" + struct.pack(">H", len(marca) + 2) + marca.encode()  # conteúdo único em cada corrida
open(d + "/pombo-auto-foto.jpg", "wb").write(
    base[:2] + b"\xff\xe1" + struct.pack(">H", len(app1) + 2) + app1 + com + base[2:])

v = bytearray(open(d + "/base.mp4", "rb").read())
def caixas(i, fim):
    while i + 8 <= fim:
        n, t = struct.unpack(">I4s", v[i:i+8]); yield i, n, t; i += n
mi, mn = next((i, n) for i, n, t in caixas(0, len(v)) if t == b"moov")
assert mi + mn == len(v), "moov tem de ser a última caixa"
s = b"+12.5824-098.1183/"
xyz = struct.pack(">I4sHH", 12 + len(s), b"\xa9xyz", len(s), 0x15c7) + s
nova = struct.pack(">I4s", 8 + len(xyz), b"udta") + xyz
resto = b"".join(bytes(v[i:i+n]) for i, n, t in caixas(mi + 8, mi + mn) if t != b"udta") + nova
v[mi:] = struct.pack(">I4s", 8 + len(resto), b"moov") + resto
v += struct.pack(">I4s", 8 + len(marca), b"free") + marca.encode()
open(d + "/pombo-auto-video.mp4", "wb").write(v)
EOF
"$ADB" shell mkdir -p "$NO_APARELHO"
for f in pombo-auto-foto.jpg pombo-auto-video.mp4; do
  "$ADB" push -q "$D/$f" "$NO_APARELHO/"
  "$ADB" shell content call --uri content://media --method scan_file --arg "$NO_APARELHO/$f" >/dev/null
done

# --- conduzir o aparelho ------------------------------------------------------
# centro ATRIBUTO VALOR [n]: coordenadas do n-ésimo nó cujo atributo é VALOR.
centro() {
  "$ADB" shell uiautomator dump /sdcard/pombo-ui.xml >/dev/null 2>&1
  "$ADB" pull -q /sdcard/pombo-ui.xml "$D/ui.xml" 2>/dev/null
  "$ADB" shell rm -f /sdcard/pombo-ui.xml
  python3 -I - "$D/ui.xml" "$1" "$2" "${3:-1}" <<'EOF'
import re, sys, xml.etree.ElementTree as ET
ficheiro, atributo, valor, n = sys.argv[1:]
achados = [x for x in ET.parse(ficheiro).iter("node")
           if (x.get(atributo) or "").endswith(valor) and x.get("class") != "android.widget.AutoCompleteTextView"]
if len(achados) >= int(n):
    a, b, c, d = map(int, re.findall(r"\d+", achados[int(n) - 1].get("bounds")))
    print((a + c) // 2, (b + d) // 2)
EOF
  rm -f "$D/ui.xml"
}
toca() { # toca ATRIBUTO VALOR [n] — com algumas tentativas
  local p
  for _ in 1 2 3 4 5 6; do
    p=$(centro "$@")
    [ -n "$p" ] && { "$ADB" shell input tap $p; return 0; }
    sleep 1
  done
  return 1
}
# O botão de enviar **deste** computador: pode haver outros destinos na lista, e
# o seletor só abre com um toque a sério.
toca_enviar() {
  local p
  for _ in 1 2 3 4 5 6; do
    "$ADB" shell uiautomator dump /sdcard/pombo-ui.xml >/dev/null 2>&1
    "$ADB" pull -q /sdcard/pombo-ui.xml "$D/ui.xml" 2>/dev/null
    "$ADB" shell rm -f /sdcard/pombo-ui.xml
    p=$(python3 -I -c '
import re, sys, xml.etree.ElementTree as ET
nos = list(ET.parse(sys.argv[1]).iter("node"))
caixa = lambda n: tuple(map(int, re.findall(r"\d+", n.get("bounds"))))
morada = [caixa(n) for n in nos if n.get("text") == sys.argv[2]]
if morada:
    abaixo = [caixa(n) for n in nos
              if n.get("text") == "Enviar ficheiro" and caixa(n)[3] >= morada[0][1]]
    if abaixo:
        a, b, c, d = min(abaixo, key=lambda x: abs(x[1] - morada[0][1]))
        print((a + c) // 2, (b + d) // 2)
' "$D/ui.xml" "$AQUI:$PORTA" 2>/dev/null)
    rm -f "$D/ui.xml"
    [ -n "$p" ] && { "$ADB" shell input tap $p; return 0; }
    sleep 1
  done
  return 1
}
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
BOTAO="[...document.querySelectorAll('button')].find(b=>b.textContent.trim()==="
# Sem a permissão, a app volta a pedi-la a cada arranque: fecha-se o diálogo sem
# escolher nada, que a decisão é da pessoa.
fecha_pedido() {
  "$ADB" shell dumpsys activity activities 2>/dev/null | grep -q 'topResumedActivity.*ermission' &&
    { "$ADB" shell input keyevent KEYCODE_BACK; sleep 1; }
  return 0
}
abre_app() {
  "$ADB" shell input keyevent KEYCODE_WAKEUP
  "$ADB" shell am start -n "$PACOTE/pt.pombo.correio.MainActivity" >/dev/null 2>&1
  sleep 3
  fecha_pedido
}
espera_destino() {
  [ "$(dom "(async()=>{ ${BOTAO}'Dispositivos').click(); for(let i=0;i<15;i++){ if(document.body.innerText.includes('$AQUI:$PORTA')) return 'sim'; ${BOTAO}'Procurar')?.click(); await new Promise(r=>setTimeout(r,2000)) } return 'não' })()")" = sim ]
}
# O número que a app mostra nas Definições.
numero_da_app() {
  dom "(async()=>{ ${BOTAO}'Definições').click(); for(let i=0;i<20;i++){ const n=document.querySelector('.numero-seguranca')?.innerText.trim(); if(n) return n; await new Promise(r=>setTimeout(r,250)) } return '' })()"
}
# No primeiro envio a app pede para comparar o número do destino: só se carrega
# em «São iguais» se o cartão mostrar o número que o recetor mostra.
# Diz «confirmado», «outro» (número diferente) ou «nenhum» (não pediu).
confirma_destino() {
  dom "(async()=>{ for(let i=0;i<16;i++){ const c=[...document.querySelectorAll('[role=alert]')].find(c=>c.querySelector('.numero-seguranca')); if(c){ if(!c.innerText.includes('$NUM_R')) return 'outro'; [...c.querySelectorAll('button')].find(b=>b.textContent.includes('São iguais')).click(); return 'confirmado' } await new Promise(r=>setTimeout(r,500)) } return 'nenhum' })()"
}
resumo_recebido() { # SHA-256 do que chegou, vazio se não chegou
  if [ -n "$REMOTO" ]; then
    la "sha256sum '$R/dados/recebidos/$1' 2>/dev/null" | cut -d' ' -f1
  else
    sha256sum "$D/r/recebidos/$1" 2>/dev/null | cut -d' ' -f1
  fi
}
registo() {
  if [ -n "$REMOTO" ]; then la "tail -n2 '$R/log'"; else tail -n2 "$D/r.log"; fi
}
confere() { # confere ficheiro rótulo
  local chegou=''
  for _ in $(seq 40); do chegou=$(resumo_recebido "$1"); [ -n "$chegou" ] && break; sleep 0.5; done
  if [ -z "$chegou" ]; then errado "$2: não chegou"
    # O que cada lado viu (a app arranca de novo em cada caso: só há o do teste).
    echo "    app: $(dom "document.body.innerText.replace(/\\n+/g,' / ').slice(0,400)")"
    echo "    foco: $("$ADB" shell dumpsys activity activities | grep -m1 -oE 'topResumedActivity=.*' | awk '{print $3}')"
    echo "    recetor: $(registo | tr '\n' ' ')"
  else
    local igual=não alerta
    [ "$chegou" = "$(sha256sum "$D/$1" | cut -d' ' -f1)" ] && igual=sim
    alerta=$(dom "document.querySelector('[role=alert]')?.innerText.includes('retirar a localização') ? 'sim' : 'não'")
    if [ -z "$SEM_PERMISSAO" ]; then
      [ $igual = sim ] && [ "$alerta" = não ] && certo "$2: idêntico, com a localização, sem alerta" \
        || errado "$2: idêntico=$igual, alerta=$alerta"
    else
      [ $igual = não ] && [ "$alerta" = sim ] && certo "$2: o Android alterou-o, e a app avisou" \
        || errado "$2: idêntico=$igual, alerta=$alerta"
    fi
  fi
  if [ -n "$REMOTO" ]; then la "rm -f '$R/dados/recebidos/$1'"; else rm -f "$D/r/recebidos/$1"; fi
}

# O recetor aceita a app pelo número que ela mostra, como uma pessoa faria.
"$ADB" shell am force-stop "$PACOTE"
abre_app
NUM_APP=$(numero_da_app)
[ -n "$NUM_APP" ] || { echo "não consegui ler o número da app"; exit 2; }
if [ -n "$REMOTO" ]; then
  R=$(la 'mktemp -d /var/tmp/pombo-envia.XXXXXX') || { echo "sem SSH para $REMOTO"; exit 2; }
  scp -q "${SSH[@]}" "$BINARIO" "$REMOTO:$R/pombo" || { echo "não consegui copiar o binário"; exit 2; }
  NUM_R=$(la "'$R/pombo' --dados '$R/dados' identidade" | sed -n 's/^Número de segurança: //p')
  la "nohup '$R/pombo' --dados '$R/dados' receber --porta $PORTA --aceitar '$NUM_APP' >'$R/log' 2>&1 </dev/null &
      echo \$! >'$R/pid'"
else
  NUM_R=$("$BINARIO" --dados "$D/r" identidade | sed -n 's/^Número de segurança: //p')
  "$BINARIO" --dados "$D/r" receber --porta "$PORTA" --aceitar "$NUM_APP" >"$D/r.log" 2>&1 &
  RPID=$!
fi
PRIMEIRO=1
"$ADB" shell am force-stop "$PACOTE"

echo "== seletor de ficheiros da app"
for f in pombo-auto-foto.jpg pombo-auto-video.mp4; do
  # Cada caso começa com a app fechada: depois de um envio há uma faixa por cima
  # da lista, os cartões descem, e o toque usaria posições antigas.
  "$ADB" shell am force-stop "$PACOTE"
  abre_app
  espera_destino || { errado "a app não vê este computador"; break; }
  toca_enviar || { errado "sem o botão de enviar para este computador"; continue; }
  sleep 2
  toca resource-id option_menu_search || { errado "sem pesquisa no seletor"; continue; }
  sleep 1
  "$ADB" shell input text "$f"; "$ADB" shell input keyevent KEYCODE_ENTER; sleep 1
  toca text "$f" || { errado "$f não aparece no seletor"; "$ADB" shell am force-stop "$PACOTE"; continue; }
  if [ -n "$PRIMEIRO" ]; then
    PRIMEIRO=''
    c=$(confirma_destino)
    [ "$c" = confirmado ] && certo "a app pediu para comparar o número do destino, e era o dele" \
      || errado "confirmação do destino: $c"
  fi
  confere "$f" "$f"
done

echo "== partilhar a partir da app «Ficheiros»"
for f in pombo-auto-foto.jpg pombo-auto-video.mp4; do
  "$ADB" shell am force-stop "$PACOTE"
  "$ADB" shell am force-stop com.google.android.documentsui
  # Abre-se só a pasta de teste: a pesquisa da app mostraria ficheiros pessoais.
  "$ADB" shell am start -a android.intent.action.VIEW -t vnd.android.document/directory \
    -d "content://com.android.externalstorage.documents/document/primary%3ADCIM%2F${NO_APARELHO##*/}" >/dev/null 2>&1
  sleep 3
  p=$(centro text "$f"); [ -n "$p" ] || { errado "$f não aparece em «Ficheiros»"; continue; }
  "$ADB" shell input swipe $p $p 900 # toque longo: seleciona
  sleep 1
  toca resource-id action_menu_share || { errado "sem o botão de partilhar"; continue; }
  sleep 2
  toca text "$ROTULO" || { errado "«$ROTULO» não está na folha de partilha"; continue; }
  sleep 3
  fecha_pedido
  espera_destino || { errado "a app não vê este computador"; continue; }
  # Com ficheiros partilhados, o botão envia-os sem abrir seletor.
  # Só se carrega depois de o botão já dizer «Enviar aqui»: antes disso a
  # interface ainda não sabe o que foi partilhado, e abriria o seletor.
  [ "$(dom "(async()=>{ for(let i=0;i<40;i++){ const c=[...document.querySelectorAll('.lista .card')].find(c=>c.innerText.includes('$AQUI:$PORTA')); const b=c?.querySelector('button'); if(b?.textContent.trim()==='Enviar aqui'){ ${BOTAO}'Dispositivos').click(); b.click(); return 'sim' } await new Promise(r=>setTimeout(r,500)) } return 'não' })()")" = sim ] || { errado "a app não recebeu o ficheiro partilhado"; continue; }
  confere "$f" "$f pela folha de partilha"
done

echo
[ $falhas = 0 ] && echo "TUDO CERTO" || echo "$falhas verificações falharam"
[ $falhas = 0 ]
