---
status: fechado
---

# Administradores (desenho, 2026-12-03, ramo `administradores`)

Parte do [S7](CONTEXT.md).

#### Administradores (desenho, 2026-12-03, ramo `administradores`)

Decidido com o dono (2026-12-03): as 48 h contam-se em cada aparelho; o
cancelamento do visado vale sempre; um administrador retirado deixa a valer só
os atos dele que quem o retirou conhecia.

*Ações novas* (assinadas, na mesma lista; uma versão anterior guarda-as como
desconhecidas e passa-as adiante):
- `retirar { admin, nome, mantem }`, pela raiz: vale na hora e para sempre (a
  mesma chave não volta; nomeia-se outra).
- `pedir_retirada { admin, nome, mantem }`, por um administrador: vale quando
  **este aparelho** o viu há 48 h e não há cancelamento.
- `cancelar_retirada { pedido }`, pelo visado ou pela raiz: anula o pedido,
  **em qualquer altura** — também depois das 48 h, e então o administrador
  volta. É a única regra que dá o mesmo resultado em todos os aparelhos sem um
  relógio comum. Para tirar alguém contra a vontade, ou um aparelho roubado,
  usa-se a raiz.

`mantem` é a lista dos atos do visado que continuam a valer: os que quem
retira tinha quando assinou. Os outros, incluindo os que ele assine depois com
uma ordem antiga, ficam na lista (a junção é união) mas não contam: um ladrão
com a chave de um administrador retirado não inscreve nada.

**Exceção, as revogações (decidido a 2026-12-03, achado D3 da revisão):** as
revogações de quem alguma vez esteve em funções contam sempre, com ou sem
`mantem`. Sem isto, um administrador desonesto pedia a retirada de outro com
`mantem` vazio e desfazia-lhe as revogações: um aparelho roubado voltava a
ser membro se o visado não estivesse lá para cancelar. O preço: uma chave de
administrador roubada revoga mesmo depois de retirada (a ordem é de quem
assina, e não separa o antes do depois); quem foi revogado assim volta com
outra identidade. Revogar a mais custa disponibilidade; desfazer uma revogação
custava segurança.

**Limite ao preço (decidido a 2026-12-03, revisão do painel; desfeito na
revisão da inscrição, no mesmo dia — ver «Revisão da inscrição»: o preço
voltou a ser o de cima):** os atos de
retirada levam `alcance`, os aparelhos (membros e revogados) que quem retira
conhecia ao assinar. Uma revogação de uma chave já retirada só conta contra
esses: a chave roubada não revoga quem se inscreveu depois de ela sair. Contra
quem já lá estava continua a contar (não se sabe se veio antes ou depois). Uma
lista anterior sem `alcance` lê-se vazia: a chave retirada deixa de revogar
alguém, o que só desfaz revogações dessa chave assinadas *depois* da saída — as
de antes estão no `alcance` de quem a retirou, se as conhecia.

*Quem é administrador* (deriva da lista e dos pedidos cumpridos neste
aparelho): os nomeados pela raiz, menos os retirados pela raiz; depois, os
pedidos cumpridos e não cancelados aplicam-se por ordem (`ordem`, identidade):
salta-se um pedido cujo autor já não é administrador e **um que deixasse a
família sem administradores** (o último nunca sai, nem pela raiz). No fim,
contam os três primeiros por ordem de nomeação. Validar um ato continua a
pedir só que o autor tenha sido nomeado: a lista junta-se sem depender do
relógio; o estado é que muda.

*Onde se conta o tempo.* No `familia.json`, `pedidos_vistos` guarda, para cada
pedido, o instante (do relógio que não recua) em que este aparelho o viu pela
primeira vez. Um ficheiro de uma versão anterior, sem isso, conta os pedidos a
partir de agora (o lado seguro).

*Ao assinar* recusa-se o que não faria nada: nomear um quarto administrador,
retirar o último, pedir a retirada de quem não é administrador, cancelar um
pedido que não é contra quem cancela.

*Terminal:* `pombo familia nomear` (com a raiz: nomeia este aparelho; é a
recuperação de um aparelho de administração perdido), `pombo familia retirar
NOME` (pedido, como administrador) ou `--raiz` (na hora), `pombo familia
cancelar` (os pedidos contra este aparelho; com `--raiz NOME`, contra outro), e
o `estado` mostra os pedidos e quanto falta.

*O que cada lado observa:*
- quem pede vê «pedido; vale daqui a 48 h se ninguém cancelar»;
- o visado, ao ver a lista com o pedido, vê-o no `estado` (o aviso na app é do
  painel) e pode cancelar;
- os outros aparelhos contam as suas 48 h desde que o veem; até lá o visado
  continua a administrar;
- retirado, os atos dele fora de `mantem` deixam de contar em cada aparelho
  que já cumpriu a espera.

*Falhas:*
- dois administradores pedem a retirada um do outro: aplicam-se por ordem e o
  segundo salta-se (não pode deixar a família sem administradores);
- um aparelho cumpre a espera antes de outro: durante essa diferença discordam;
  quando ambos cumprem, concordam;
- o cancelamento chega depois de o pedido valer: o administrador volta, e os
  atos dele contam outra vez;
- a gravação falha ao assinar: nada muda (grava-se primeiro).

*Pré-mortem:* se a ligação morrer a meio de uma troca, cada aparelho fica com
a sua lista ou com a junção inteira; um pedido visto só por um lado começa a
contar no outro quando lá chegar.

*Fica de fora:* fazer chegar a lista aos outros aparelhos (ramo da inscrição);
o aviso no ecrã (painel).

**Como ficou (2026-12-03, ramo `administradores`).** `core`: ações `retirar`,
`pedir_retirada`, `cancelar_retirada`; `Lista::{administradores, membros,
revogados, pertenca, dias_de_validade}` recebem os pedidos cumpridos
(`Cumpridos`); `pedidos`, `atos_de`, `porque_nao` (o que assinar não faria);
`MAXIMO_DE_ADMINISTRADORES`. `rede`: `pedidos_vistos` no `familia.json`,
`ESPERA_DA_RETIRADA`, `Familia::{assinar, cumpridos, falta}`,
`gravar_administracao`. Terminal: `pombo familia {nomear, retirar, cancelar}` e
o `estado` com os pedidos. Testes: a raiz retira na hora e o que o retirado
assina depois (mesmo com ordem antiga) não conta; a chave retirada não volta;
o pedido só vale cumprido, e o cancelamento do visado vale mesmo depois, com
os atos dele de volta; pedidos cruzados não deixam ninguém sem
administradores, nem a raiz retira o último; um quarto nomeado não
administra; a espera conta-se neste aparelho, sobrevive a reabrir e, para um
pedido que chega tarde, começa quando chega; as ações novas juntam-se nas
duas ordens. `scripts/familia.sh` faz o percurso com dois aparelhos na mesma
máquina, passando a lista por cópia. Verificado em loopback e só nesta
máquina; a lista não viaja ainda entre aparelhos.

**Revisão de `administradores` (2026-12-03), corrigida no ramo `painel`.** Sem
quebra criptográfica. Corrigido:
- *D1 (alta):* o pedido de retirada decide-se com os três em funções
  **naquele instante**. Um quarto nomeado, ou alguém que voltou a ser quarto
  depois de outro cancelar, não pede nem sofre retiradas. Antes, a vista
  cortava para três só no fim, e o quarto retirava alguém e entrava; o
  terminal recusava, mas a lista assinada aceitava. Testes: quarto autor,
  pedido contra o quarto, despromoção depois de um cancelamento; a mutação
  que tira a verificação do autor passa a ser apanhada.
- *D2:* a espera de um pedido que chega no ficheiro grava-se ao abrir; já não
  recomeça a cada arranque.
- *D3:* as revogações sobrevivem sempre à retirada (ver acima).
- *D4:* a ordem satura em vez de dar erro: um ato com a ordem no fim já não
  congela a lista (nem a raiz conseguia assinar).
- *D5:* `nomear` assina a lista antes de gravar a chave: uma falha a meio já
  não deixa uma chave órfã, nem por cima de uma antiga.
- *D6:* `disco::ler_com_limite` só abre ficheiros normais: um FIFO no
  `familia.json` ou no `administracao` já não prende.
- *D7:* `pombo familia reparar` guarda o `familia.json` tal como está ao lado
  e grava só os atos que valem. O aviso diz como sair.
