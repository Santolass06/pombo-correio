#!/usr/bin/env bash
# Transferências com processos reais: envio, `kill -9` de cada lado em ciclo,
# retoma, envios em simultâneo e códigos de saída. Cada ficheiro compara-se pelo
# SHA-256 dos dois lados. Sai com 1 se alguma verificação falhar.
#
#   scripts/processos.sh                          # tudo nesta máquina
#   scripts/processos.sh --remoto HOST ENDERECO   # recetor em HOST, por SSH
#
# HOST é o nome para o `ssh`; ENDERECO é o IP por onde o emissor lhe chega. O
# binário local copia-se para lá, por isso as duas máquinas têm de ter a mesma
# arquitetura. Variáveis: BINARIO, PORTA, MIB (tamanho do ficheiro grande),
# SEM_DESCOBERTA=1 (onde não há multicast, como pelo Tailscale).
set -u

REMOTO='' ENDERECO=127.0.0.1
if [ "${1:-}" = --remoto ]; then
  REMOTO=${2:?falta o HOST} ENDERECO=${3:?falta o ENDERECO}
fi
RAIZ=$(cd "$(dirname "$0")/.." && pwd)
BINARIO=${BINARIO:-$RAIZ/target/release/pombo}
PORTA=${PORTA:-53911}
MIB=${MIB:-$([ -n "$REMOTO" ] && echo 100 || echo 400)}
[ -x "$BINARIO" ] || { echo "falta $BINARIO — cargo build --release -p pombo-correio"; exit 2; }

D=$(mktemp -d /var/tmp/pombo-processos.XXXXXX)
falhas=0
# Uma só ligação SSH, reutilizada: abrir centenas seguidas falha de vez em quando.
SSH=(-o BatchMode=yes -o ConnectTimeout=20 -o ControlMaster=auto
     -o "ControlPath=$D/ssh" -o ControlPersist=120)

# Corre um guião bash do lado de quem recebe (o outro lado pode ter outra
# `shell` de entrada, por isso o guião vai pela entrada do `bash -s`).
la() {
  if [ -n "$REMOTO" ]; then
    ssh "${SSH[@]}" "$REMOTO" bash -s <<<"$1"
  else
    bash -c "$1"
  fi
}

if [ -n "$REMOTO" ]; then
  R=$(la 'mktemp -d /var/tmp/pombo-processos.XXXXXX') || { echo "sem SSH para $REMOTO"; rm -rf "$D"; exit 2; }
  scp -q "${SSH[@]}" "$BINARIO" "$REMOTO:$R/pombo" || { echo "não consegui copiar o binário"; exit 2; }
  PR=$R/pombo
else
  R=$D/r PR=$BINARIO
fi

limpar() {
  la "[ -f '$R/pid' ] && kill -9 \$(cat '$R/pid') 2>/dev/null; rm -rf '$R'"
  [ -n "$REMOTO" ] && ssh "${SSH[@]}" -O exit "$REMOTO" 2>/dev/null
  rm -rf "$D"
}
trap limpar EXIT

certo() { echo "  ok: $1"; }
errado() { echo "  FALHOU: $1"; falhas=$((falhas + 1)); }

# O recetor aceita o emissor pelo número que ele mostra.
NUM_E=$("$BINARIO" --dados "$D/e" identidade | sed -n 's/^Número de segurança: //p')
arranca() {
  la "mkdir -p '$R'
      nohup '$PR' --dados '$R/dados' receber --porta $PORTA --aceitar '$NUM_E' >>'$R/log' 2>&1 </dev/null &
      echo \$! >'$R/pid'
      # Até 30 s: num recetor novo, gravar a identidade espera pelo disco, e
      # logo a seguir a compilar (centenas de MB por gravar) já se viu passar 5 s.
      for _ in \$(seq 600); do ss -ltn | grep -q ':$PORTA ' && exit 0; sleep 0.05; done
      exit 1" || { echo "o recetor não arrancou"; exit 2; }
}
mata() { la "kill -9 \$(cat '$R/pid') 2>/dev/null; while kill -0 \$(cat '$R/pid') 2>/dev/null; do sleep 0.05; done"; }
parcial() { la "stat -c %s '$R'/dados/recebidos/*.parcial 2>/dev/null || echo 0" | head -n1; }
registo() { la "cat '$R/log'"; }
apaga_recebido() { la "rm -f '$R/dados/recebidos/$1'"; }

compara() {
  local aqui la_
  aqui=$(sha256sum <"$D/$1")
  la_=$(la "sha256sum <'$R/dados/recebidos/$1' 2>/dev/null")
  [ "$aqui" = "$la_" ] && certo "idêntico: $1" || errado "diferente ou em falta: $1"
}

envia() { "$BINARIO" --dados "$D/e" enviar "$D/$1" "$ENDERECO:$PORTA" ${CONFIRMAR:+--confirmar "$CONFIRMAR"} >"$D/envio.log" 2>&1; }

# Envia em segundo plano e espera até o parcial passar de $2 bytes. `EPID` é o
# próprio emissor (não uma subshell), para o `kill -9` lhe acertar.
envia_ate() {
  "$BINARIO" --dados "$D/e" enviar "$D/$1" "$ENDERECO:$PORTA" ${CONFIRMAR:+--confirmar "$CONFIRMAR"} >"$D/envio.log" 2>&1 &
  EPID=$!
  while kill -0 $EPID 2>/dev/null && [ "$(parcial)" -lt "$2" ]; do sleep 0.01; done
}

GRANDE=$((MIB * 1048576))
head -c $GRANDE /dev/urandom >"$D/grande.bin"
arranca
# O número que o recetor mostra: é o que uma pessoa compararia.
CONFIRMAR=$(la "'$PR' --dados '$R/dados' identidade" | sed -n 's/^Número de segurança: //p')

echo "== envio simples ($MIB MiB)"
t0=$(date +%s.%N)
envia grande.bin; rc=$?
t1=$(date +%s.%N)
[ $rc = 0 ] && certo "$(awk "BEGIN{printf \"%.0f MB/s\", $GRANDE/1e6/($t1-$t0)}") (inclui o manifesto)" || errado "código $rc"
compara grande.bin
apaga_recebido grande.bin

echo "== kill -9 do recetor, em ciclo, e retoma"
for volta in 1 2 3 4 5; do
  envia_ate grande.bin $((volta * GRANDE / 7))
  mata
  wait $EPID; rc=$?
  b=$(parcial)
  [ $rc = 1 ] && certo "volta $volta: parcial com $b bytes, emissor saiu com 1" \
    || errado "volta $volta: o emissor saiu com $rc — $(tail -n1 "$D/envio.log")"
  arranca
done
envia grande.bin
grep -q 'A retomar' "$D/envio.log" && certo "$(grep 'A retomar' "$D/envio.log" | head -1 | sed 's/^ *//')" || errado "não retomou"
compara grande.bin
apaga_recebido grande.bin

echo "== retoma sobre um parcial estragado"
envia_ate grande.bin $((GRANDE / 2))
mata; wait $EPID
la "f=\$(echo '$R'/dados/recebidos/*.parcial); printf 'XX' | dd of=\"\$f\" bs=1 seek=3000000 conv=notrunc status=none; head -c 12345 /dev/urandom >>\"\$f\""
arranca
envia grande.bin
compara grande.bin
apaga_recebido grande.bin

echo "== kill -9 do emissor e retoma"
envia_ate grande.bin $((GRANDE / 3))
kill -9 $EPID; wait $EPID 2>/dev/null; rc=$?
[ $rc = 137 ] || errado "o emissor já tinha acabado ($rc): o corte não foi testado"
sleep 4
registo | grep -q 'Falhou: a ligação a quem enviava caiu' && certo "o recetor disse que a ligação caiu" || errado "o recetor não deu pela queda"
envia grande.bin
compara grande.bin

echo "== dois envios em simultâneo, e o mesmo nome duas vezes"
head -c 30000000 /dev/urandom >"$D/um ficheiro.bin"
head -c 30000000 /dev/urandom >"$D/outro: 23:04.bin"
envia "um ficheiro.bin" & A=$!
envia "outro: 23:04.bin" & B=$!
wait $A $B
compara "um ficheiro.bin"
compara "outro: 23:04.bin"
la "sha256sum <'$R/dados/recebidos/um ficheiro.bin'" >"$D/primeiro"
head -c 1000000 /dev/urandom >"$D/um ficheiro.bin"
envia "um ficheiro.bin"
[ "$(la "sha256sum <'$R/dados/recebidos/um ficheiro.bin'")" = "$(cat "$D/primeiro")" ] \
  && [ "$(la "sha256sum <'$R/dados/recebidos/um ficheiro (1).bin'")" = "$(sha256sum <"$D/um ficheiro.bin")" ] \
  && certo "o segundo ficou como «(1)» e o primeiro intacto" || errado "mesmo nome"

echo "== códigos de saída"
"$BINARIO" --dados "$D/e" enviar "$D/grande.bin" "$ENDERECO:1" ${CONFIRMAR:+--confirmar "$CONFIRMAR"} >/dev/null 2>&1; rc=$?
[ $rc = 1 ] && certo "porta fechada: 1" || errado "porta fechada: $rc"

if [ -z "${SEM_DESCOBERTA:-}" ]; then
  echo "== descoberta na rede local e envio por nome"
  NOME=$(la 'cat /etc/hostname')
  head -c 1000000 /dev/urandom >"$D/por-nome.bin"
  "$BINARIO" --dados "$D/e" enviar "$D/por-nome.bin" "$NOME" ${CONFIRMAR:+--confirmar "$CONFIRMAR"} >"$D/envio.log" 2>&1; rc=$?
  [ $rc = 0 ] && compara por-nome.bin || errado "envio por nome: $(tail -n1 "$D/envio.log")"
  la "'$PR' --dados '$R/dados' dispositivos" | grep -q ":$PORTA" && errado "listou-se a si próprio" || certo "não se lista a si próprio"
fi

echo
[ $falhas = 0 ] && echo "TUDO CERTO" || echo "$falhas verificações falharam"
[ $falhas = 0 ]
