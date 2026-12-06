---
status: fechado
---

# Revisão da inscrição: o que muda (desenho, 2026-12-03, ramo `arrumacoes`)

Parte do [S7](CONTEXT.md).

#### Revisão da inscrição: o que muda (desenho, 2026-12-03, ramo `arrumacoes`)

Decidido com o dono (2026-12-03), depois da revisão de `inscricao`: sai o
`alcance` (volta a D3 inteira); o convite passa a ser assinado também pela
chave de administração; a troca de listas passa a ser também periódica, na
rede local; a família só se usa depois da reinstalação única (a lista não
ganha versão).

*Sem `alcance`.* As revogações de quem esteve em funções contam sempre (D3).
O `alcance` era escolhido por quem retira: uma cópia atrasada desfazia uma
revogação, e um `familia.json` de antes perdia-as todas. O preço volta a ser o
já aceite: uma chave retirada e roubada revoga também aparelhos inscritos
depois, e esses voltam com outra identidade. Um ato do ramo `inscricao` com o
campo lê-se na mesma (o campo ignora-se).

*Convite assinado pela chave de administração.* O `ListaEntregue` de um
convite leva, além da assinatura da identidade de A (que dá o número a
comparar), a chave de administração de A e a assinatura dela sobre
`"pombo-convite-admin-v1\0" ‖ impressão de N ‖ impressão de A ‖ lista`. N
confere as duas, e que essa chave está **em funções** na lista que chegou. O
cartão mostra o nome de A, «administrador <nome na lista>», o início da raiz
da família e o número de A. Um ex-membro sem chave já não põe um cartão.
*(A revisão de `arrumacoes` mostrou que um retirado com uma cópia de antes, e
um aparelho de administração revogado com a chave ainda em funções, punham;
o segundo fecha-se, o primeiro diz-se e avisa — ver «Revisão de
`arrumacoes`».)* Um convite sem esta assinatura é
`assinatura_invalida` (não há apps em uso que falem o formato antigo). A troca
continua assinada só pela identidade (é entre membros).

*Inscrever só depois do «sim» (sem membro fantasma).* A assina a inscrição
numa **cópia** da lista e manda o convite com ela; só grava a cópia na sua
lista com o 202. Com 409 `ja_em_familia`, ou sem resposta, a lista de A fica
como estava.
- *O que cada lado observa:* com 202, A vê «convite entregue» e N já está na
  lista de A; com 409, «esse aparelho já está noutra família» e nada mudou;
  sem resposta, «não chegou» e nada mudou.
- *Pré-mortem:* se a ligação morrer depois de N receber e antes de A ler o
  202, N tem o cartão e A não gravou. Se N aceitar, a lista de N tem a
  inscrição. *(Isto era falso: A respondia 204 a quem não tinha como membro.
  Corrigido na revisão de `arrumacoes`: A junta a lista de N se ela o fizer
  membro.)* Se A reenviar
  antes disso, assina outra inscrição igual: a lista fica com duas, e N é
  membro na mesma.

*Troca periódica na rede local.* A app e o `pombo receber` trocam listas com
os membros que veem na rede: 30 s depois de arrancar e depois a cada 10
minutos. Cada volta procura no mDNS (3 s), e para cada aparelho anunciado vai
buscar a identidade, confere-a com a impressão curta do anúncio e, se for
membro da lista deste aparelho, troca (como depois de um envio).
- *O que cada lado observa:* nada à vista; as listas juntam-se dos dois lados.
  Uma revogação chega em casa, a quem estiver ligado, em até 10 minutos (mais
  a volta seguinte de quem a recebeu), numa rede sem adversário. *(Com
  anúncios hostis a volta podia durar minutos; a revisão de `arrumacoes` pôs
  teto e orçamento.)* Um revogado leva 403 de quem já sabe e
  não aprende nada; quem ainda não sabe aprende-o com o próximo membro
  informado que o veja. Fora de casa continua a depender das transferências
  até ao S8 (relay).
- *Falhas:* um aparelho que não responde, ou que não nos tem como membro (204),
  salta-se até à volta seguinte; nenhuma falha pára o ciclo. As trocas de um
  membro não gastam o limite por endereço; um 204 gasta uma ficha por volta.
- *Pré-mortem:* a meio de uma troca, cada lado fica com a sua lista ou com a
  junção completa, como na troca depois de um envio.

*O aparelho de cada administrador (P14).* `nomear` passa a levar a impressão
do aparelho que vai guardar a chave (`aparelho`, opcional: os atos antigos não
a têm). O painel diz qual aparelho administra quem. Revogar esse aparelho
avisa que a chave não sai com ele e aponta para «Retirar» (com a raiz, ou o
pedido de 48 h); um revogado que ainda guarde uma chave em funções fica com
um aviso por baixo dos membros. E uma chave cujo aparelho foi revogado **deixa de renovar** a
validade (as presenças dela não contam para a renovação): um aparelho de
administração roubado e revogado não mantém a família viva.

*Família só depois da reinstalação única.* A lista não tem versão; aparelhos
com binários diferentes podem discordar de quem está revogado. Nenhuma
família real existe antes da reinstalação única do fim do S7, e é aí que se
cria a primeira.

*Os outros achados* (P6–P13, O3): o convite confere-se fora do executor
(`spawn_blocking`), como a troca; a trava `familia.trava` só se abre se for um
ficheiro normal (sem seguir ligações); o `carregar` relê e junta sob a trava
antes de gravar os pedidos vistos; um membro sem pino fixa a raiz no primeiro
arranque com uma lista que vale (confia nesse ficheiro, e só nesse); aceitar
um convite só tira o cartão depois de gravar; o painel leva no máximo 500
membros (com o total); a troca depois de um envio tem 5 s e um 403 diz-se; o
`pombo familia inscrever` confere a impressão do anúncio. *(Dizia-se também
que assinar e juntar no cliente corria fora do executor; só a leitura corria.
Fica feito na revisão de `arrumacoes`. A presença ao arrancar continua
síncrona, uma vez, antes de servir.)*

**Como ficou (2026-12-03, ramo `arrumacoes`).** Verificado em loopback e com
a app em build debug numa só máquina; a troca periódica entre máquinas reais
fica para a validação do fim do S7.
- `core::familia`: sem `alcance` (`contam` volta a D3; um ato com o campo
  lê-se). `Nomear` ganha `aparelho` opcional; `Lista::aparelho_de`; `renova`
  ignora as chaves cujo aparelho foi revogado.
  `ChaveDeFamilia::assinar_mensagem` e `confere_mensagem`.
- `rede::protocolo`: `ListaEntregue::convite` e `admin: PeloAdmin` (chave e
  assinatura); `chave_de_quem_convida` confere as duas assinaturas.
- `rede::troca`: `conferir_convite` exige uma chave em funções e devolve o
  nome do administrador e o início da raiz; `convidar` assina numa cópia e só
  grava com o 202; `trocar` tem 5 s, lê a resposta fora do executor e diz o
  403; `trocar_na_rede` e `trocar_periodicamente` (30 s, depois 10 min), na
  app e no `pombo receber`.
- `rede::familia`: trava só num ficheiro normal; `carregar` grava juntando
  sob a trava (`gravar_juntando`); pino no primeiro arranque.
- `rede::painel`: `Aparelho.administra`, `membros_total` e no máximo 500
  membros (este aparelho primeiro, depois por nome).
- `rede::receber`: o convite confere-se em `spawn_blocking`.
- App: cartão do convite com o administrador e a família; aceitar só tira o
  cartão depois de entrar; etiqueta «administra», aviso ao revogar e por
  baixo dos revogados; nota dos membros cortados.
- CLI: `--entrar` e o aviso do convite dizem o administrador e a família;
  `familia inscrever` confere a impressão do anúncio (`descoberta::encontrar`);
  `revogar` escolhe da lista inteira; `estado` diz quem administra.
- `scripts/conduzir.py`: as janelas de ensaio abrem no workspace 1, em
  silêncio.
- Testes novos: convite sem a chave de administração, com uma chave
  estranha e de um retirado; convite a quem já tem família ou não responde
  deixa a lista igual; 403 na troca; troca periódica confere a impressão do
  anúncio; FIFO na trava; `carregar` não apaga um ato gravado entretanto;
  pino no primeiro arranque; chave de aparelho revogado não renova; painel
  com 601 membros.
- Fica por fazer: o ensaio da app como administrador a inscrever um `pombo`
  pelo `conduzir.py` (D-I11); a presença ao arrancar continua síncrona no
  arranque (corre uma vez, antes de servir).
