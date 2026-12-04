#!/usr/bin/env bash
# Rede que falha a sério, numa só máquina: emissor e recetor em dois espaços de
# rede separados, ligados por um par virtual, com atraso, perdas e cortes
# silenciosos (sem `FIN` nem `RST`, como um Wi-Fi que desaparece). Não precisa
# de privilégios; só Linux, com `unshare`, `ip` e `tc netem`.
#
# É uma rede **simulada**: não substitui a validação entre máquinas.
#
#   scripts/simulated-network.sh        # demora cerca de três minutos
set -u

if [ -z "${DENTRO:-}" ]; then
  RAIZ=$(cd "$(dirname "$0")/.." && pwd)
  BINARIO=${BINARIO:-$RAIZ/target/release/pombo}
  [ -x "$BINARIO" ] || { echo "falta $BINARIO — cargo build --release -p pombo-correio"; exit 2; }
  exec unshare -rnm env DENTRO=1 BINARIO="$BINARIO" bash "$0"
fi

set -e # a montagem da rede tem de dar certo por inteiro
mount -t tmpfs nenhum /run
mkdir -p /run/netns
ip link set lo up
ip netns add outro
ip link add vaqui type veth peer name vali
ip link set vali netns outro
ip addr add 10.9.9.1/24 dev vaqui
ip link set vaqui up
ip -n outro addr add 10.9.9.2/24 dev vali
ip -n outro link set vali up
ip -n outro link set lo up
set +e

D=$(mktemp -d /var/tmp/pombo-rede.XXXXXX)
RPID='' falhas=0
trap '[ -n "$RPID" ] && kill -9 $RPID 2>/dev/null; rm -rf "$D"' EXIT

certo() { echo "  ok: $1"; }
errado() { echo "  FALHOU: $1"; falhas=$((falhas + 1)); }

qdisc() {
  tc qdisc replace dev vaqui root netem "$@" &&
    ip netns exec outro tc qdisc replace dev vali root netem "$@" || { echo "sem netem"; exit 2; }
}
# Atraso, perdas e largura de banda nos dois sentidos.
CONDICOES=(delay 1ms)
condicoes() { CONDICOES=("$@"); qdisc "$@"; }
# Cortar é perder tudo: nenhum lado recebe erro nenhum, só silêncio. (Desligar a
# interface daria um erro imediato do próprio sistema, que é o caso fácil.)
corta() { qdisc loss 100%; }
repoe() { qdisc "${CONDICOES[@]}"; }

# O recetor aceita o emissor pelo número que ele mostra.
NUM_E=$("$BINARIO" --dados "$D/e" identidade | sed -n 's/^Número de segurança: //p')
ip netns exec outro "$BINARIO" --dados "$D/r" receber --porta 53911 --aceitar "$NUM_E" >"$D/r.log" 2>&1 &
RPID=$!
for _ in $(seq 100); do ip netns exec outro ss -ltn | grep -q ':53911 ' && break; sleep 0.1; done
# O número que o recetor mostra: é o que uma pessoa compararia.
CONFIRMAR=$("$BINARIO" --dados "$D/r" identidade | sed -n 's/^Número de segurança: //p')

envia() { "$BINARIO" --dados "$D/e" enviar "$D/$1" 10.9.9.2:53911 ${CONFIRMAR:+--confirmar "$CONFIRMAR"} >"$D/envio.log" 2>&1; }
parcial() { stat -c %s "$D"/r/recebidos/*.parcial 2>/dev/null || echo 0; }
compara() { cmp -s "$D/$1" "$D/r/recebidos/$1" && certo "idêntico: $1" || errado "diferente ou em falta: $1"; }
falhas_do_recetor() { grep -c 'Falhou' "$D/r.log"; }
# Um corte só prova alguma coisa se o envio ainda ia a meio.
espera_parcial() {
  while kill -0 $EPID 2>/dev/null && [ "$(parcial)" -lt "$1" ]; do sleep 0.05; done
  kill -0 $EPID 2>/dev/null && [ "$(parcial)" -ge "$1" ] || errado "o corte não apanhou o envio a meio"
}

echo "== ligação lenta e com perdas (40 ms de ida e volta, 1% perdido, 200 Mbit/s)"
condicoes delay 20ms loss 1% rate 200mbit
head -c 60000000 /dev/urandom >"$D/perdas.bin"
t0=$SECONDS
envia perdas.bin && certo "chegou em $((SECONDS - t0)) s" || errado "$(tail -n1 "$D/envio.log")"
compara perdas.bin

echo "== corte curto (5 s): o envio sobrevive"
condicoes delay 5ms rate 100mbit
head -c 150000000 /dev/urandom >"$D/curto.bin"
antes=$(falhas_do_recetor)
envia curto.bin &
EPID=$!
espera_parcial 30000000
corta; sleep 5; repoe
wait $EPID; rc=$?
[ $rc = 0 ] && certo "o envio acabou bem" || errado "código $rc — $(tail -n1 "$D/envio.log")"
[ "$(falhas_do_recetor)" = "$antes" ] && certo "o recetor não deu falha" || errado "o recetor deu falha"
compara curto.bin

echo "== corte longo e silencioso: os dois lados desistem, e retoma"
head -c 150000000 /dev/urandom >"$D/longo.bin"
antes=$(falhas_do_recetor)
"$BINARIO" --dados "$D/e" enviar "$D/longo.bin" 10.9.9.2:53911 ${CONFIRMAR:+--confirmar "$CONFIRMAR"} >"$D/envio.log" 2>&1 &
EPID=$!
espera_parcial 50000000
corta
t0=$SECONDS recetor='' emissor=''
while [ $((SECONDS - t0)) -lt 150 ]; do
  [ -z "$recetor" ] && [ "$(falhas_do_recetor)" -gt "$antes" ] && recetor=$((SECONDS - t0))
  [ -z "$emissor" ] && ! kill -0 $EPID 2>/dev/null && emissor=$((SECONDS - t0))
  [ -n "$recetor" ] && [ -n "$emissor" ] && break
  sleep 0.5
done
[ -n "$recetor" ] && certo "o recetor deu falha ao fim de $recetor s" || errado "o recetor ficou à espera"
if [ -n "$emissor" ]; then
  wait $EPID; rc=$?
  [ $rc = 1 ] && grep -q 'Falhou' "$D/envio.log" \
    && certo "o emissor desistiu ao fim de $emissor s: $(grep -o 'Falhou.*' "$D/envio.log")" \
    || errado "o emissor saiu com $rc — $(tail -n1 "$D/envio.log")"
else
  errado "o emissor ficou preso"; kill -9 $EPID
fi
repoe; sleep 1
envia longo.bin
grep -q 'A retomar' "$D/envio.log" && certo "$(grep -o 'A retomar.*' "$D/envio.log" | head -1)" || errado "não retomou: $(tail -n1 "$D/envio.log")"
compara longo.bin

echo "== destino inalcançável desde o início"
corta
t0=$SECONDS
envia perdas.bin; rc=$?
d=$((SECONDS - t0))
[ $rc = 1 ] && [ $d -ge 3 ] && [ $d -le 20 ] && certo "desistiu ao fim de $d s (prazo de ligação)" || errado "código $rc ao fim de $d s"
repoe

echo
[ $falhas = 0 ] && echo "TUDO CERTO" || echo "$falhas verificações falharam"
[ $falhas = 0 ]
