#!/usr/bin/env bash
# `pombo familia` com o binário real, conduzido como uma pessoa: lê o código
# que ele mostra, responde aos grupos que ele pede, escolhe palavras-passe,
# recupera a raiz do papel e do ficheiro. Sai com 1 se alguma verificação falhar.
#
#   scripts/familia.sh          # precisa de target/release/pombo (BINARIO muda-o)
set -u

RAIZ=$(cd "$(dirname "$0")/.." && pwd)
BINARIO=${BINARIO:-$RAIZ/target/release/pombo}
[ -x "$BINARIO" ] || { echo "falta $BINARIO — cargo build --release -p pombo-correio"; exit 2; }

D=$(mktemp -d /var/tmp/pombo-familia.XXXXXX)
trap 'rm -rf "$D"' EXIT
falhas=0
certo() { echo "  ok: $1"; }
errado() { echo "  FALHOU: $1"; falhas=$((falhas + 1)); }
pombo() { "$BINARIO" --dados "$D/$1" "${@:2}"; }

# Lê a saída do processo em fundo até aparecer o padrão (as perguntas não
# acabam em fim de linha, por isso lê-se aos bocados). Fica tudo em $saida.
saida=''
espera() {
  local bocado fim=$((SECONDS + 30))
  until [[ $saida =~ $1 ]]; do
    [ $SECONDS -lt $fim ] || { echo "  (à espera de «$1», veio:)"; echo "$saida" | tail -n5; return 1; }
    bocado=''
    IFS= read -r -t 0.2 -N 4096 bocado <&"${P[0]}"
    saida+=$bocado
  done
}
# Responde e esquece o que já se leu: a pergunta seguinte é outra.
responde() { saida=''; printf '%s\n' "$1" >&"${P[1]}"; }
PERGUNTA='escreve o grupo ([0-9]+) \(vazio desiste\): $'
SUGESTAO=$'longe do ficheiro\\):\n +([a-z-]+)\n'

# O código de 14 grupos que o processo mostrou, por ordem.
codigo() { grep -oE '^ +[0-9]+ [0-9A-Z]{5}( |$).*' <<<"$saida" | grep -oE '[0-9A-Z]{5}' | head -n14 | tr '\n' ' '; }

echo "== criar a família, a confirmar o papel e a gravar o ficheiro"
coproc P { pombo a familia criar --ficheiro "$D/raiz.pombo" 2>&1; }
pid=$P_PID
espera "$PERGUNTA" || errado "não pediu o primeiro grupo"
read -ra GRUPOS <<<"$(codigo)"
[ ${#GRUPOS[@]} = 14 ] && certo "mostrou 14 grupos" || errado "mostrou ${#GRUPOS[@]} grupos"
n=${BASH_REMATCH[1]}
# Um grupo errado não passa e volta a perguntar o mesmo.
responde "${GRUPOS[$(( n % 14 ))]}"
espera "Não confere com o grupo $n.*grupo $n \\(vazio desiste\\): \$" && certo "grupo errado recusado" || errado "aceitou um grupo errado"
responde "$(tr 'A-Z' 'a-z' <<<"${GRUPOS[$((n - 1))]}")"
espera "$PERGUNTA" || errado "não pediu o segundo grupo"
n=${BASH_REMATCH[1]}
responde "${GRUPOS[$((n - 1))]}"
espera "$SUGESTAO" || errado "não sugeriu palavra-passe"
SUGERIDA=${BASH_REMATCH[1]}
espera 'Enter para usar a sugerida\): $' && responde ''
espera 'outra vez: $' && responde "$SUGERIDA"
espera 'Família criada' && certo "família criada" || errado "não criou a família"
wait $pid; rc=$?
[ $rc = 0 ] && certo "saiu com 0" || errado "saiu com $rc"
for f in a/familia.json a/administracao raiz.pombo; do
  [ "$(stat -c %a "$D/$f" 2>/dev/null)" = 600 ] && certo "$f só para o dono" || errado "$f: $(stat -c %a "$D/$f" 2>&1)"
done
CODIGO="${GRUPOS[*]}"

echo "== estado"
pombo a familia estado | grep -q 'Administradores' && certo "mostra a família" || errado "estado: $(pombo a familia estado)"
pombo a familia criar </dev/null >/dev/null 2>&1 && errado "criou segunda família" || certo "não cria por cima"

echo "== a raiz pelo papel"
pombo a familia raiz <<<"$CODIGO" | grep -q 'Confere' && certo "o papel confere" || errado "o papel não conferiu"
# Uma letra trocada no grupo 5 diz o grupo (ou, 1 vez em 32, que há erro).
G5=${GRUPOS[4]}; T=$([ "${G5:0:1}" = A ] && echo B || echo A)${G5:1}
TROCADO=$(sed "s/$G5/$T/" <<<"$CODIGO")
erro=$(pombo a familia raiz <<<"$TROCADO" 2>&1); rc=$?
[ $rc != 0 ] && grep -qE 'grupo 5|mais de uma' <<<"$erro" && certo "letra trocada apanhada" || errado "letra trocada: $rc $erro"

echo "== a raiz pelo ficheiro, e exportar"
printf 'errada-de-todo\n' | pombo a familia raiz --ficheiro "$D/raiz.pombo" 2>&1 | grep -q 'palavra-passe errada' \
  && certo "palavra-passe errada recusada" || errado "palavra-passe errada passou"
NOVA='abacus zoology mantis drizzle pouch'
printf '%s\n' "$SUGERIDA" "curta" "$NOVA" "$NOVA" \
  | pombo a familia raiz --ficheiro "$D/raiz.pombo" --exportar "$D/outra.pombo" >"$D/exp.log" 2>&1
grep -q 'Essa não serve' "$D/exp.log" && certo "palavra-passe fraca recusada" || errado "aceitou uma fraca"
grep -q 'gravada' "$D/exp.log" && certo "exportou" || errado "exportar: $(tail -n2 "$D/exp.log")"
printf '%s\n' "$NOVA" | pombo a familia raiz --ficheiro "$D/outra.pombo" | grep -q 'Confere' \
  && certo "o exportado abre com a palavra-passe nova" || errado "o exportado não abre"
antes=$(sha256sum "$D/raiz.pombo")
printf '%s\n' "$NOVA" "$NOVA" | pombo a familia raiz --ficheiro "$D/outra.pombo" --exportar "$D/raiz.pombo" >/dev/null 2>&1 \
  && errado "exportou por cima" || certo "não exporta por cima de um ficheiro"
[ "$(sha256sum "$D/raiz.pombo")" = "$antes" ] && certo "o ficheiro antigo ficou intacto" || errado "o ficheiro antigo mudou"

echo "== outra família, e desistir"
coproc P { pombo b familia criar 2>&1; }
pid=$P_PID
espera "$PERGUNTA" && responde ''
wait $pid; rc=$?
[ $rc != 0 ] && [ ! -e "$D/b/familia.json" ] && [ ! -e "$D/b/administracao" ] \
  && certo "desistir não grava nada" || errado "desistir: $rc"
saida=''
coproc P { pombo b familia criar 2>&1; }
pid=$P_PID
espera "$PERGUNTA"
read -ra OUTROS <<<"$(codigo)"
responde "${OUTROS[$((BASH_REMATCH[1] - 1))]}"
espera "$PERGUNTA"
responde "${OUTROS[$((BASH_REMATCH[1] - 1))]}"
espera 'Família criada' || errado "não criou a segunda família"
wait $pid
pombo b familia raiz --ficheiro "$D/raiz.pombo" </dev/null 2>&1 | grep -q 'outra família' \
  && certo "ficheiro de outra família recusado sem pedir palavra-passe" || errado "aceitou ficheiro de outra família"
pombo b familia raiz <<<"$CODIGO" 2>&1 | grep -q 'outra família' \
  && certo "papel de outra família recusado" || errado "aceitou papel de outra família"

echo
[ $falhas = 0 ] && echo "TUDO CERTO" || echo "$falhas verificações falharam"
[ $falhas = 0 ]
