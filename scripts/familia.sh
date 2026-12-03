#!/usr/bin/env bash
# `pombo familia` com o binário real, conduzido como uma pessoa: lê o código
# que ele mostra, responde aos grupos que ele pede, escolhe palavras-passe,
# recupera a raiz do papel e do ficheiro. Sai com 1 se alguma verificação falhar.
#
#   scripts/familia.sh          # precisa de target/release/pombo (BINARIO muda-o)
#   MANTER=1 scripts/familia.sh # deixa a pasta do ensaio, para a ver
set -u

RAIZ=$(cd "$(dirname "$0")/.." && pwd)
BINARIO=${BINARIO:-$RAIZ/target/release/pombo}
[ -x "$BINARIO" ] || { echo "falta $BINARIO — cargo build --release -p pombo-correio"; exit 2; }

D=$(mktemp -d /var/tmp/pombo-familia.XXXXXX)
# Os recetores em fundo morrem com o ensaio, corra como correr.
fundo=()
trap '[ ${#fundo[@]} -gt 0 ] && kill "${fundo[@]}" 2>/dev/null; [ -n "${MANTER:-}" ] && echo "$D" || rm -rf "$D"' EXIT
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

echo "== ficheiros estragados, FIFO e escrita interrompida"
mkdir -p "$D/z" && echo lixo >"$D/z/familia.json"
pombo z familia criar --ficheiro "$D/z.pombo" </dev/null >/dev/null 2>&1
[ ! -e "$D/z.pombo" ] && [ ! -e "$D/z/administracao" ] \
  && certo "com o familia.json estragado não mostra nem grava raiz" || errado "gravou a raiz de uma família que não existe"
mkfifo "$D/fifo.pombo"
timeout 5 "$BINARIO" --dados "$D/a" familia raiz --ficheiro "$D/fifo.pombo" </dev/null >/dev/null 2>&1; rc=$?
[ $rc != 124 ] && [ $rc != 0 ] && certo "um FIFO no lugar do ficheiro recusa-se sem prender" || errado "FIFO: $rc"
# Sem poder escrever nem um byte, o processo morre a meio da gravação: o nome
# final não pode aparecer, nem vazio.
{ printf '%s\n' "$NOVA" "$NOVA" "$NOVA" \
  | (ulimit -f 0 -c 0; "$BINARIO" --dados "$D/a" familia raiz --ficheiro "$D/outra.pombo" --exportar "$D/cortado.pombo") >/dev/null 2>&1; } 2>/dev/null
[ ! -e "$D/cortado.pombo" ] && certo "uma escrita interrompida não deixa o backup vazio" || errado "ficou $(stat -c %s "$D/cortado.pombo") bytes no nome final"

echo "== administradores (a lista passa de um aparelho ao outro por cópia; a troca é do ramo da inscrição)"
copia() { mkdir -p "$D/$2" && cp "$D/$1/familia.json" "$D/$2/familia.json"; }
# A chave do outro administrador, tal como o `estado` a mostra.
chave_do_outro() { pombo "$1" familia estado | awk '/Administradores:/{f=1;next} /^  [^ ]/{f=0} f && !/este aparelho/ {print $NF}' | head -n1; }
EU=$(pombo a familia estado | awk '/este aparelho/ {print $(NF-2); exit}')
pombo a familia retirar "$EU" 2>&1 | grep -q 'último' && certo "o último não se retira" || errado "retirou o último"
pombo a familia nomear <<<"$CODIGO" 2>&1 | grep -q 'já é administrador' && certo "não nomeia quem já é" || errado "nomeou outra vez"
copia a c
pombo c familia nomear <<<"$CODIGO" | grep -q 'é administrador' && certo "o outro aparelho nomeia-se com a raiz" || errado "nomear falhou"
copia c a
C=$(chave_do_outro a)
[ -n "$C" ] && certo "dois administradores" || errado "não vejo o segundo administrador"
pombo a familia retirar "$C" | grep -q '48 h' && certo "pedido de retirada" || errado "pedido falhou"
pombo a familia retirar "$C" 2>&1 | grep -q 'já há um pedido' && certo "pedido repetido recusado" || errado "repetiu o pedido"
pombo a familia estado | grep -q 'vale daqui a 48 h' && certo "o estado mostra a espera" || errado "estado: $(pombo a familia estado)"
copia a c
pombo c familia estado | grep -q 'É contra este aparelho' && certo "o visado vê o pedido" || errado "o visado não vê"
pombo c familia cancelar | grep -q 'Cancelado' && certo "o visado cancela" || errado "cancelar falhou"
pombo c familia estado | grep -q ': cancelado' && certo "fica cancelado" || errado "não ficou cancelado"
copia c a
pombo a familia retirar "$C" --raiz <<<"$CODIGO" | grep -q 'deixou de ser administrador' \
  && certo "a raiz retira na hora" || errado "a raiz não retirou"
[ -z "$(chave_do_outro a)" ] && certo "só fica um administrador" || errado "o retirado continua"

echo "== revogar, validade e registo"
pombo a familia revogar ninguem 2>&1 | grep -q 'não há nenhum membro' && certo "revogar quem não é membro recusa-se" || errado "revogou um desconhecido"
pombo a familia validade 7 2>&1 | grep -q 'a validade é 30, 90, 365' && certo "validade fora das opções recusa-se" || errado "aceitou 7 dias"
pombo a familia validade 365 | grep -q 'mudada' && certo "validade mudada" || errado "validade falhou"
pombo a familia validade 365 2>&1 | grep -qi 'já' && certo "a mesma validade outra vez recusa-se" || errado "repetiu a validade"
REG=$(pombo a familia registo)
head -n1 <<<"$REG" | grep -q 'mudou a validade para 365 dias' && certo "o registo começa pelo mais recente" || errado "registo: $REG"
grep -q 'a raiz retirou' <<<"$REG" && grep -q 'cancelou o pedido contra' <<<"$REG" \
  && certo "o registo tem a retirada e o cancelamento" || errado "registo: $REG"
grep -qE '^[0-9]{4}-[0-9]{2}-[0-9]{2}  ' <<<"$REG" && certo "cada linha tem a data" || errado "registo sem datas"

echo "== FIFO no familia.json e reparar"
mkdir -p "$D/f" && mkfifo "$D/f/familia.json"
timeout 5 "$BINARIO" --dados "$D/f" familia estado >/dev/null 2>&1; rc=$?
[ $rc != 124 ] && certo "um FIFO no familia.json não prende" || errado "preso no FIFO"
copia a r
python3 -I - "$D/r/familia.json" <<'PY'
import json, sys
p = sys.argv[1]
g = json.load(open(p))
a = next(a for a in g["lista"]["atos"] if '"validade"' in a["corpo"])
a["assinatura"] = ("1" if a["assinatura"][0] == "0" else "0") + a["assinatura"][1:]
json.dump(g, open(p, "w"))
PY
pombo r familia estado 2>&1 | grep -q 'pombo familia reparar' && certo "o aviso diz como reparar" || errado "o aviso não diz como sair"
pombo r familia reparar | grep -q 'Reparado' && ls "$D/r"/familia.json.estragado-* >/dev/null 2>&1 \
  && certo "reparar guarda a cópia e grava o que vale" || errado "reparar falhou"
! pombo r familia estado 2>&1 | grep -q 'não valem' && certo "depois de reparar já não há aviso" || errado "o aviso continua"
pombo r familia reparar 2>&1 | grep -q 'nada a reparar' && certo "reparar outra vez não faz nada" || errado "reparou duas vezes"

echo "== inscrever por convite e trocar a lista (dois pombo em loopback)"
porta_livre() { python3 -I -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])'; }
numero() { pombo "$1" identidade | sed -n 's/^Número de segurança: //p'; }
# Espera que um processo em fundo escreva o padrão no seu registo.
no_registo() { for _ in $(seq 100); do grep -q "$2" "$1" && return 0; sleep 0.1; done; return 1; }
NUM_A=$(numero a); NUM_N=$(numero n)
PN=$(porta_livre)
# O binário, e não a função: o $! tem de ser o do processo que escuta.
"$BINARIO" --dados "$D/n" receber --porta "$PN" --entrar "$NUM_A" >"$D/n.log" 2>&1 & pid_n=$!; fundo+=($pid_n)
no_registo "$D/n.log" 'A escutar' || errado "o recetor de n não arrancou"
pombo a familia inscrever "127.0.0.1:$PN" >"$D/i.log" 2>&1; rc=$?
[ $rc = 3 ] && grep -q -- "--confirmar \"$NUM_N\"" "$D/i.log" \
  && certo "sem confirmar o número, mostra-o e não inscreve" || errado "inscrever sem confirmar: rc=$rc $(tail -n2 "$D/i.log")"
pombo a familia inscrever "127.0.0.1:$PN" --confirmar "$NUM_N" >"$D/i.log" 2>&1
grep -q 'convite foi entregue' "$D/i.log" \
  && certo "inscrito e convidado" || errado "o convite não saiu"
no_registo "$D/n.log" 'Entrou na família' && certo "n aceitou o convite pelo número de a" || errado "n não entrou: $(tail -n3 "$D/n.log")"
[ -f "$D/n/familia-raiz" ] && certo "n fixou a raiz" || errado "sem familia-raiz em n"
pombo a familia inscrever "127.0.0.1:$PN" --confirmar "$NUM_N" >/dev/null 2>&1; rc=$?
[ $rc = 5 ] && certo "outro convite: já está numa família" || errado "convite repetido: rc=$rc"
kill $pid_n; wait $pid_n 2>/dev/null
# A muda a validade; n sabe-o depois de lhe enviar um ficheiro.
pombo a familia validade 90 >/dev/null
PA=$(porta_livre)
"$BINARIO" --dados "$D/a" receber --porta "$PA" >"$D/a.log" 2>&1 & pid_a=$!; fundo+=($pid_a)
no_registo "$D/a.log" 'A escutar' || errado "o recetor de a não arrancou"
head -c 100000 /dev/urandom >"$D/um.bin"
pombo n enviar "$D/um.bin" "127.0.0.1:$PA" --confirmar "$NUM_A" >"$D/e.log" 2>&1 \
  && certo "n, membro, envia para a sem a aceitar à mão" || errado "o envio falhou: $(tail -n2 "$D/e.log")"
# Dois atos: a validade e a presença que a assinou ao arrancar o recetor.
grep -q 'Lista da família: 2 atos novos' "$D/e.log" && certo "a troca trouxe a validade nova e a presença" || errado "sem troca: $(tail -n2 "$D/e.log")"
REG=$(pombo n familia registo)
head -n1 <<<"$REG" | grep -q 'validade para 90 dias' && certo "o registo de n já a tem" || errado "n não tem a validade nova"
kill $pid_a; wait $pid_a 2>/dev/null

echo
[ $falhas = 0 ] && echo "TUDO CERTO" || echo "$falhas verificações falharam"
[ $falhas = 0 ]
