---
status: fechado
---

# Inscrição, troca de listas e renovação (desenho, 2026-12-03, ramo `inscricao`)

Parte do [S7](CONTEXT.md).

#### Inscrição, troca de listas e renovação (desenho, 2026-12-03, ramo `inscricao`)

Decidido com o dono: inscrição em pessoa pelo **número de segurança** (o QR
fica para o convite à distância, no S9); as listas trocam-se **a cada
transferência**; a validade renova-se com **presença de um administrador**.

*Inscrever (caminho feliz).* O aparelho novo N está ligado, sem família. No
aparelho A de um administrador: «Inscrever um aparelho» lista os da rede (os
do ecrã de dispositivos); escolhe-se N. A vai buscar a identidade de N
(`/identidade`, conferida com a impressão digital do anúncio) e mostra o
número de N; compara-se com o que N mostra nas Definições. «São iguais»: A
assina `inscrever` (com a chave de administração) e manda a N um **convite**,
`POST /familia/convite`, com a lista, a identidade de A e a assinatura de A
(identidade) sobre `"pombo-convite-v1\0" ‖ sha256(lista) ‖ impressão de N`
(desde a revisão da inscrição, também a da chave de administração de A, que
tem de estar em funções).
N confere a assinatura, que a lista tem uma inscrição de N que vale, e que N
não está noutra família; mostra «A convida este aparelho para a família
<início da raiz>» com o **número de A**, para comparar, e responde 202. N
aceita: segue a lista e **fixa a raiz** (`familia-raiz`, ao lado). No
terminal, `pombo receber` recusa convites e mostra o número;
`--entrar "<número de A>"` aceita o convite desse aparelho.

*O que cada lado observa:* A vê «convite entregue; aceita no outro aparelho»
(202), e N já está na lista de A. N vê o cartão do convite; depois de aceitar,
a aba Família com a lista. Se N recusar, ou nunca responder, fica inscrito na
lista de A sem ter entrado: A vê-o como membro e pode revogá-lo. Para N, um
convite recusado não deixa nada.

*Falhas do convite:*
- N não responde, ou a ligação cai antes do 202: A diz que o convite não
  chegou; a inscrição fica na lista de A (repetir não assina outra vez, o
  `porque_nao` vê-a; reenvia-se o convite).
- N já está numa família: 409 `ja_em_familia`; A di-lo.
- Assinatura que não confere, lista sem inscrição válida de N, ou lista sem
  administradores: 403 `assinatura_invalida` (não se criou um código à parte);
  N não mostra nada.
- Convite repetido: o cartão de N é um por aparelho que convida (substitui).
- N aceita depois de A ter revogado N noutra cópia: N segue a lista que tem;
  a revogação chega na troca seguinte e corta.

*Fixar a raiz (fecha o L7).* Ao entrar (aceitar o convite) ou ao criar,
grava-se `familia-raiz` com a chave pública da raiz. Ao abrir, um
`familia.json` de outra raiz não se segue e dá o problema de sempre (como já
faz com a chave de administração). A troca e os convites de outra raiz
ignoram-se.

*Trocar listas.* Depois de um envio que acabou bem, quem enviou faz
`POST /familia/troca` ao destino com a sua lista; o destino junta-a se for da
mesma raiz e responde com a sua; quem enviou junta a resposta. A junção é
união de atos assinados, conferidos um a um: não precisa de saber quem
manda. Quem não tem família, ou é de outra, responde 204 e não junta nada.
*Privacidade:* responde-se com a lista a quem apresentar uma lista da mesma
raiz — qualquer aparelho que já tenha sido da família. Fica escrito.

*Renovar (fecha o L1).* A validade recomeça quando entra, por troca ou por
assinatura própria, um **ato novo que conta** assinado pela raiz ou por um
administrador em funções. O contacto com um membro, sozinho, já não renova.
Os aparelhos de administração assinam um ato `presenca` quando o último seu
tem mais de 7 dias (pelo relógio de quem assina; ao arrancar e antes de cada
troca). Uma família parada renova-se assim enquanto um administrador ligar o
aparelho; um revogado noutro lado não renova ninguém.

*Pré-mortem (se a ligação morrer agora):* a meio da troca, cada lado fica com
a sua lista ou com a junção completa (aplica-se de uma vez); a troca é depois
da transferência, que já acabou e não muda. A meio do convite: N não mostra
nada ou mostra o cartão; A não sabe e diz que não chegou; repete-se.

*Fica de fora:* o QR e o convite à distância (S9); a troca sem transferência
(periódica, com quem se vê na rede); o aviso «revogado; N de M aparelhos já
sabem» precisa de saber o que os outros têm, e fica para o S8 (relay).

**Como ficou (2026-12-03, ramo `inscricao`).**
- `core`: ato `presenca` (só de nomeados; a raiz não precisa), que não muda o
  estado e não aparece no registo do painel. `Lista::renova(novos, cumpridos)`
  diz se algum ato novo conta e é da raiz ou de um administrador em funções;
  `Lista::ultima_presenca`, `Lista::ids`.
- `rede::familia`: `juntar` e `assinar` renovam só por `renova`; o `renovar`
  por contacto saiu (L1 fechado). `presenca(caminho_admin)` assina quando a
  última tem 7 dias ou mais. `seguir` grava `familia-raiz` antes da lista, e
  `carregar` confere-a como já conferia a chave de administração (L7 fechado
  para quem entra por convite; quem já seguia uma lista sem pino só a fixou a
  partir da revisão seguinte, no primeiro arranque).
- `rede::protocolo::ListaEntregue`: a lista, a identidade de quem a entrega e
  a assinatura sobre domínio (`pombo-convite-v1\0` ou `pombo-troca-v1\0`) ‖
  impressão de quem recebe ‖ lista. Um convite não serve de troca, nem para
  outro aparelho. Recusa nova `ja_em_familia` (409).
- `rede::troca`: `conferir_convite`, `atender_troca`, `convidar`, `trocar`,
  `aceitar`, `identidade_em`. **Mais apertado do que o desenho:** a troca
  também é assinada, e só se responde e junta quando quem pede é membro da
  lista de quem responde; um revogado leva 403 `revogado`, quem está fora 204.
  Assim um ex-membro não tira listas frescas.
- Servidor: `POST /familia/convite` (202, e `Evento::Convite`) e
  `POST /familia/troca` (200 com a lista ou 204); `servir_em_familia`.
- CLI: `pombo familia inscrever <destino> [--confirmar N]` (sem número mostra-o
  e sai com 3; já numa família, 5); `pombo receber --entrar "<número>"`;
  troca depois de cada envio bem-sucedido; presença ao arrancar o `receber`.
- App: cartão do convite na aba Família (aceitar/recusar; em memória, um por
  quem convida, até 8), «Inscrever um aparelho» com os aparelhos à vista e o
  número a comparar; troca no fim de cada lote de envios; presença ao arrancar.
- Testes: `core` (renovar só com atos de quem administra; presença de
  retirado não renova), `rede::familia` (presença semanal, renovar quem a
  recebe, pino), `rede::troca` e `rede/tests/convite.rs` (dois servidores em
  loopback: convite, aceitar, convite repetido, troca nos dois sentidos,
  revogado sem troca), `scripts/familia.sh` (dois `pombo` em loopback) e
  `scripts/conduzir.py` (um `pombo` administrador convida a app, que aceita
  pelo cartão).
- **Onde está provado:** só em loopback, nesta máquina, com a app em debug.
  Entre máquinas fica para a validação.
- **Por fazer, sabido:** a sugestão de revogar a identidade antiga quando um
  aparelho reinstalado volta a entrar; o aviso de lista a expirar aos
  administradores; os convites da app perdem-se ao fechá-la. No terminal,
  correr `pombo familia …` com um `pombo receber` aberto na mesma pasta de
  dados deixa o recetor com a lista antiga em memória, e a próxima troca dele
  grava-a por cima — fechar o recetor antes (vai para as arrumações).

#### O que cada lado observa

- **Quem envia** a um desconhecido não abre transferência nenhuma: vê o número
  para comparar.
- **Quem recebe** de um desconhecido vê «aceitar este aparelho?» com o número; de
  um membro, recebe sem pergunta; de um revogado, recusa sempre.
- **O revogado** recebe uma recusa por código («revogado»), que mostra como
  texto na sua língua.
- **O administrador** vê «revogado; N de M aparelhos já sabem».
- **Quem entra** vê o pedido, o número e um botão; os textos destes ecrãs escrevem-se
  antes do código.
- **Lista prestes a expirar:** aviso aos administradores 30 dias antes.

#### Pré-mortem

- O revogado está desligado: não interessa, quem o recusa são os outros.
- Dois membros só na rede local, sem a lista nova: aceitam o revogado até a
  revogação lhes chegar por qualquer membro que a tenha. A validade limita a
  concessão; a aceitação local feita antes da revogação também cai quando ela
  chega.
- A ligação cai a meio da troca de listas: cada lado fica com a sua ou com a
  junção completa, nunca a meio (a junção aplica-se de uma vez).
- Um administrador e a raiz perdem-se juntos: a família recria-se e os aparelhos
  voltam a emparelhar. Quem roubar o papel é raiz: guarda-se como um passaporte.
  O ficheiro roubado só vale com a palavra-passe.
- Relógio do aparelho muito errado: não afeta a validade (conta-se por duração);
  só o registo mostra horas erradas.

**O que a revogação não faz.** Não apaga ficheiros já recebidos. A ordem «apaga a
identidade» só é cumprida se o aparelho ainda correr a app verdadeira; num
aparelho comprometido não há garantia. A proteção real é os outros recusarem.
