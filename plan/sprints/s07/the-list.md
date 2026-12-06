---
status: fechado
---

# A lista

Parte do [S7](CONTEXT.md).

#### A lista

Conteúdo: identificador da família, chave pública da raiz, administradores
(nomeados pela raiz), membros (impressão completa, nome, permissões),
revogações, validade e o registo de ações (abaixo). Cada alteração é assinada
por quem a faz.

- **Junta-se, não se substitui.** Dois administradores podem alterar ao mesmo
  tempo. Ficar com a versão mais alta perderia uma das alterações; por isso as
  listas juntam-se: concessões somam-se, revogações somam-se e a revogação ganha
  à concessão do mesmo aparelho. Juntar é comutativo e idempotente (teste com as
  duas ordens).
- **Validade escolhida pelos administradores, dentro da lista assinada:** 30, 90
  (por omissão) ou 365 dias, ou «nunca». Nunca é definição de cada aparelho:
  um aparelho roubado punha-se em «nunca». «Nunca» mostra o aviso de que a
  revogação passa a depender de os outros aparelhos se ligarem.
- **Conta-se a partir de quando o aparelho a recebeu**, não por datas. Assim nem
  o relógio de quem assina nem uma hora errada no aparelho contam; só um salto
  para trás contaria, e o aparelho guarda o maior instante que já viu e nunca
  desconta (no Android há ainda o tempo desde o arranque).
- **Renova-se sozinha:** cada contacto com um membro com a lista em dia (e, no S8,
  com o relay) recomeça a contagem. Quem raramente abre a app não precisa de o fazer.
- **Ao expirar:** os membros que só eram aceites pela lista deixam de o ser; a
  aceitação local continua; as revogações continuam. Não há escolha entre fechar
  e degradar: degrada-se por desenho.
- **Registo de ações:** quem inscreveu, revogou, nomeou ou retirou quem, e quando
  (pelo relógio de quem assina, só para mostrar). Visível a todos os
  administradores; torna visível um administrador desonesto.

**Desenho da lista (2026-12-02, ramo `lista-assinada`).**

*Forma.* A lista **é** o registo de ações: um conjunto de atos assinados. Cada
ato leva `corpo` (JSON: família, ordem, quando, ação) e `autor` (chave Ed25519
pública), e a assinatura cobre `"pombo-familia-v1\0" ‖ corpo` tal como viaja —
não é preciso serialização canónica, porque os bytes assinados são os que se
guardam. A família identifica-se pela chave pública da raiz; o corpo repete-a,
para um ato de uma família não servir noutra. A identidade de um ato é o
BLAKE3 de autor e corpo. Ações:

- `nomear` (administrador), assinada pela raiz. Retirar é do ramo dos
  administradores.
- `inscrever` e `revogar` (impressão digital completa do aparelho, e nome para
  mostrar), assinadas por um administrador nomeado.
- `validade` (30, 90, 365 dias ou nunca; outro valor invalida o ato), assinada
  por um administrador.

*Junção.* União de conjuntos: comutativa, associativa e idempotente por
construção. O estado deriva dos atos: membro = inscrito e não revogado (a
revogação ganha); validade = a do ato com maior `ordem`, desempatada pela
identidade do ato. A `ordem` é um relógio de Lamport (1 + a maior que o autor
viu); `quando` é a hora de quem assina, só para mostrar.

*Validação.* Um ato vale se a assinatura confere (`verify_strict`), se é desta
família e se o autor pode fazer aquela ação (a raiz nomeia; os nomeados fazem
o resto). Uma lista que **chega** com um só ato inválido recusa-se inteira e a
nossa fica como estava. Ao **ler do disco** guarda-se o que valer, para um
ficheiro tocado não levar as revogações todas.

*Validade, contada no aparelho.* Guarda-se quando a lista foi recebida ou
renovada, pelo relógio do aparelho, e o maior instante já visto; o «agora» é o
maior dos dois, por isso um relógio atrasado não estica a validade (adiantado,
encurta-a — o lado seguro). Por omissão, 90 dias. Expirada, os inscritos
deixam de ser aceites por ela; as revogações continuam. Renovar é chamado pela
troca de listas (ramo da inscrição) e pelo relay (S8), e só vale com um par que
seja membro desta lista, em dia; entrar (`seguir`) só sem família e com uma
lista que tenha administrador; juntar nunca renova. O tempo desde o arranque
do Android fica por fazer.

*Revogações para sempre.* Nenhum ato se apaga: a junção só acrescenta. A
revogação sobrepõe-se à aceitação local nos dois sentidos: quem recebe recusa
com o código `revogado`; quem envia não cifra para um destino revogado, mesmo
confirmado à mão. Um membro dentro da validade passa sem comparação nos dois
sentidos: o administrador comparou ao inscrever.

*O que cada lado observa:*
- quem recebe de um revogado: nada no ecrã, só a recusa por código; o revogado
  vê «este aparelho foi revogado pela família»;
- quem envia para um revogado: o envio falha antes de abrir transferência, com
  o mesmo texto do lado de quem envia;
- quem recebe de um membro: recebe sem pergunta, como de um aceite;
- lista expirada: os membros voltam a ser desconhecidos, perguntados como tal.

*Falhas:*
- a gravação falha ao juntar: a memória fica como estava (grava-se primeiro);
- lista de outra família: recusada;
- ficheiro ilegível: sem família (a aceitação local continua; as revogações só
  voltam quando um membro as trouxer) — fica escrito, não escondido;
- dois administradores mudam a validade ao mesmo tempo: os dois lados escolhem
  a mesma, pela regra acima;
- inscrever e revogar o mesmo aparelho ao mesmo tempo: fica revogado.

*Pré-mortem:* se a ligação morrer a meio de uma troca, cada lado fica com a sua
lista ou com a junção inteira — juntar é um passo só, em memória e em disco.

**Como ficou.** `core/src/familia.rs` (atos, `Lista`, junção, validação, quem
pode o quê) e `rede/src/familia.rs` (`familia.json`, validade, relógio que não
recua). `Aceites` e `Destinos` ouvem a lista (`com_familia`); o CLI e a app
carregam-na. Novo código no fio: `revogado` (403). Testes: junção nas duas
ordens e repetida, revogação contra inscrição simultânea, atos de quem não
pode, um ato estragado recusa a lista (e ao ler do disco fica o resto), ato de
outra família, ação de versão mais nova, expiração com relógio para trás e ao
reabrir, e na rede: membro sem pergunta, revogado recusado mesmo aceite,
destino revogado sem oferta. Verificado em loopback; a lista ainda não chega a
aparelho nenhum (não há como criar a família), por isso nada disto foi visto
entre máquinas.

*Neste ramo não entram:* criar a família e guardar a raiz (ramo da raiz),
retirar administradores e o limite de três (ramo dos administradores), a troca
de listas e a inscrição (último ramo). A lista lê-se de `familia.json`, na
pasta de dados.
