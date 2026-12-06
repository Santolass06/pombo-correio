---
status: feito
---

# Revisão do `nucleo`: o que muda (desenho, 2026-12-06, ramo `s7b-review`)

Parte do [S7](CONTEXT.md). A revisão externa de 2026-12-04 deixou doze
achados (P1–P12) que ficaram por tratar quando se passou ao S7b; a revisão do
S7b confirmou que continuam. Os P1–P5 impediam juntar e foram primeiro; os P6–P12
vieram a seguir.

## P1 — um aparelho de administração revogado ainda inscreve pela troca

**O que acontece.** A troca aceita quem está `Fora` se a lista que traz, junta
à de A, o tornar membro. Uma `Enroll` é assinada por uma chave em funções e não
diz em que aparelho a chave está. Se a raiz revogou o aparelho B mas ainda não
retirou a chave K que lá estava, quem tiver a cópia de B assina `Enroll X` com
K e entrega-a pela troca; A aceita. Pelo convite, a mesma lista é recusada
(quem entrega tem de ser o aparelho da chave).

**Decisão.** Na troca, quem está `Fora` só entra se uma `Enroll` que o admite,
das que contam na lista junta, for da raiz ou de uma chave cujo aparelho
(se a nomeação o disser) não esteja revogado. É a mesma regra que o `renews`
já usa: um aparelho de administração revogado não renova a lista, e passa
também a não admitir pela troca.

**Considerado e posto de lado.** Aceitar só as inscrições que o próprio A
assinou (a sugestão da revisão). Fecha o caso, mas abre outro: se N foi
convidado por C e a inscrição ainda não chegou a A, a recusa de A conta para
«nenhum membro me reconhece», e N veria esse aviso sem razão.

**O que cada lado observa.** X (com a `Enroll` de K) recebe a recusa assinada
do P3 e não entra; A não grava nada. Um N inscrito por uma chave boa entra
como antes.

**Limite que fica.** Uma chave nomeada sem aparelho não se pode ligar a um
aparelho revogado: se for roubada, só a raiz a retirando a fecha (o painel já
o diz).

## P2 — a troca responde 200 quando A não grava

**Decisão.** Para quem está `Fora`, a troca só responde com a lista depois de
A gravar a inscrição; se gravar falhar, é `500 internal`. N não conta isso como
reconhecido nem como recusa, e volta a tentar na troca seguinte. Para quem já é
membro, A responde como antes: N é membro na vista de A, grave A ou não.

## P3 — um 204 sem assinatura marca a família como desconhecida

**O que acontece.** «Não és membro na minha vista» ia como 204, sem corpo e sem
assinatura. Um aparelho na LAN que se faça passar por dois membros (o mDNS e o
`/identity` são públicos) responde 204 e N passa a ver «nenhum membro reconhece
este aparelho» e o botão para sair.

**Decisão.** A recusa passa a `403` com corpo
`{"code": "not_member", "signature": …}`. A assinatura é da identidade de quem
recusa, sobre `pombo-exchange-refusal-v1\0 ‖ impressão de N ‖ sealed`, em
que `sealed` é o da lista cifrada que N acabou de enviar (o Ed25519 assina
mensagens de qualquer tamanho; não é preciso resumir nem uma dependência nova). Como o envelope
leva uma chave efémera nova em cada envio, o `sealed` nunca se repete e uma
recusa antiga não se reaproveita. N só conta a recusa se a assinatura verificar
com a identidade do destino.

**Pré-mortem: se a ligação morrer agora, o que conclui cada lado?** Antes da
resposta, A pode ter gravado ou não (P2), e N não conta nada: nem reconhecido
nem recusa. Na pior das hipóteses um aviso verdadeiro chega mais tarde, e um
falso deixa de ser possível.

**Compatibilidade.** O fio é o v3 do S7b, ainda não instalado a sério (os
vetores só se fixam depois do S7c), por isso a versão não sobe.

## P4 — a data do cartão conta atos que não contam

**Decisão.** `List::latest` passa a olhar só para os atos que contam na vista
da própria lista. Uma `Presence` de uma chave retirada já não refresca a data.
A data continua a ser um indício, não uma prova.

## P5 — um administrador retirado não consegue sair

**Decisão.** `leave` recusa só se a chave deste aparelho estiver em funções. Um
aparelho com a chave retirada sai como qualquer membro; o ficheiro da chave
fica, inofensivo.

## Como ficou (P1–P5)

Cada um tem um teste em `net/tests/family_rules.rs`, com servidores reais em
loopback, e falha se a correção se desfizer (as cinco mutações foram
apanhadas). Provado só em loopback, numa máquina.

## P6 — a troca de um `Fora` verificava a lista três vezes

**Decisão.** `List::merge` deixa de verificar outra vez. As duas listas já
foram verificadas quando se construíram (`import`, `sign`), e um ato válido
numa continua válido na união: quem pode assinar o quê depende só das
nomeações da raiz, e uma união só as acrescenta (`may`). A lista que chega
verifica-se uma vez, ao ler. E quem está revogado é recusado (403 `revoked`)
antes de a lista ser lida: quem é vem da assinatura, não da lista.

## P7 — a volta periódica não corta o trabalho fora do executor

**Decisão.** Aceitar e dizê-lo (no código, junto ao prazo). O prazo de 30 s é o
da rede: uma troca abortada não começa outro passo, mas um passo que já está
num `spawn_blocking` (abrir e verificar a lista uma vez, juntar, gravar) vai
até ao fim. São no máximo quatro ao mesmo tempo, cada um limitado pela lista
de 16 MiB, e com o P6 o passo mais caro é uma única verificação. A volta
seguinte é dez minutos depois.

## P8 — a oferta devolvia a ficha antes da reserva

**Decisão.** A ficha volta só depois de `Standby::for_offer` reservar o
identificador. Uma oferta que dá `ocupado` ou `cheio` gasta-a, e repeti-la
esbarra no limite por endereço (503 com `Retry-After`).

## P9 — outra versão: 422, não 400

**Já fechado pelo S7b.** As rotas mudaram de nome, outra versão recebe 404, e
quem envia ou convida lê «versão diferente» (`another_version_404_says_so`).
Corrigido o 400 do desenho antigo ([tidying-review.md](tidying-review.md)).

## P10 — a guarda do tamanho não tinha teste próprio

**Decisão.** Um teste com `size = 2³² × CHUNK_SIZE`, sem blocos e com a raiz
vazia: a contagem dá a volta a zero e só o `fits` o trava.

## P11 — uma identidade antiga numa pasta sem escrita

**Decisão.** Se regravar no formato novo (ou com o nome novo) falhar, o
`load_or_create` usa a identidade lida e tenta outra vez no arranque seguinte.
A escrita atómica deixa o ficheiro antigo inteiro. A mudança de nome do
ficheiro já fazia o mesmo (revisão do S7b, `open_identity`).

## P12 — apagar `family.json` e o pino leva a família

**Decisão.** Documentar, sem cópia de segurança. Se só o `family.json`
desaparecer com o programa a correr, a lista em memória volta a gravar-se;
apagar os dois é sair, e voltar pede um convite novo. Uma cópia periódica
seria mais um ficheiro com a lista da família, e o problema é raro e
reparável. Escrito no `COMO_CORRER`.

## Como ficou (P6–P12)

Cada correção de código tem um teste que falha quando a correção se desfaz
(P6, P8, P10 e P11, todos confirmados por mutação). P7 e P12 ficam escritos,
e P9 já estava fechado. Provado só em loopback, numa máquina.
