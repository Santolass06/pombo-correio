---
status: fechado
---

# Revisão de `arrumacoes`: o que muda (desenho, 2026-12-04, ramo `nucleo`)

Parte do [S7](CONTEXT.md).

#### Revisão de `arrumacoes`: o que muda (desenho, 2026-12-04, ramo `nucleo`)

Sem quebra criptográfica, mas dois achados maiores. Decidido com o dono
(2026-12-04): o 202 perdido fecha-se na troca, juntando quando quem entrega
passa a membro; a cópia velha de um retirado fica dita e avisada.

*O 202 perdido (P1).* Se o 202 se perder, N entra e A não grava. Até aqui, a
troca de N com A dava 204, porque A não o tem como membro. Passa a ser assim:
numa troca de quem A tem como `Fora`, A confere a lista que chegou, junta-a
numa **cópia** e vê se quem a entrega passa a membro na vista de A. Se
passar, grava e responde como a um membro. Se não, descarta e responde 204.
- É seguro porque a lista é a união de atos assinados, e a vista é a de A
  depois da união. Uma cópia velha não desfaz uma revogação. Um ato de uma
  chave retirada, assinado depois da retirada, não conta.
- *O que cada lado observa:* N vê a troca correr (200) e a lista de A chega-lhe.
  A passa a ter N como membro. Quem não passa a membro vê 204, como antes.
- *Custo:* a verificação de uma lista de alguém que não é membro. Gasta uma
  ficha do limite por endereço (abaixo), e devolve-a se passar a membro.
- *Pré-mortem:* se a ligação morrer a meio, A gravou ou não. Se não gravou, a
  troca seguinte de N repete.

*Convite de um retirado, ou de um aparelho revogado (P2).*
- `conferir_convite` passa a exigir que quem entrega (`de`) seja membro na
  lista que traz. Se a nomeação da chave diz o aparelho, tem de ser esse, e
  não pode estar revogado.
- Isto fecha o aparelho de administração revogado e a chave usada por outra
  identidade.
- *Não se fecha offline:* um administrador retirado, com uma cópia de antes
  da retirada e o próprio aparelho. N não tem a lista atual.
  - O cartão passa a dizer a data do ato mais recente da lista («lista de
    3 dez»): uma data velha é sinal.
  - N, já dentro, marca a família como **desconhecida** quando membros com
    quem troca respondem 204 e nenhum ainda respondeu 200: dois, ou o único
    outro membro se só houver um. Com o P1 fechado, um 204 quer dizer «na
    minha vista atual não és membro». Fica só em memória (desde que a app
    arrancou).
  - O painel avisa («nenhum membro reconhece este aparelho: pede um convite
    novo») e oferece **sair da família**. Sair guarda o `familia.json` e o
    pino ao lado (`.saida-<instante>`), sem apagar, e só num aparelho sem
    chave de administração desta família.

*A lista vai cifrada para quem a recebe (P3).* A impressão curta do anúncio é
pública e a `/identidade` não se autentica: um impostor com a identidade
pública de um membro recebia a lista. A lista da troca e do convite passa a ir
num envelope para a chave do destinatário: a mesma cifra das transferências,
com o domínio `pombo-lista-v1`.
- No fio: `de`, `envelope`, `selada` (em hexadecimal) e, no convite, `admin`.
- As assinaturas não mudam: são sobre a lista em claro e o destinatário. Quem
  recebe decifra e só depois confere.
- Um impostor recebe bytes que não abre. Quem recebe de um impostor não
  consegue abrir o envelope (`nao_e_para_mim`).
- `LIMITE_DA_ENTREGA` passa a 34 MiB: 16 MiB de lista, em hexadecimal.
- *Transição:* uma app de antes manda a lista em claro e a nova não a lê (400).
  *(Era 422, não 400. Desde o S7b as rotas mudaram de nome: outra versão
  recebe 404, que se diz «versão diferente»; ver [core-review.md](core-review.md), P9.)*
  Nenhuma família real existe antes da reinstalação única.

*A volta periódica com orçamento (P4).*
- Antes de qualquer pedido, só se consideram os anúncios cuja impressão curta
  é a de um membro (não revogado) da lista deste aparelho, até 16 por volta.
- As identidades buscam-se em paralelo (até 4 de cada vez), com prazo de 3 s
  cada e 30 s para a volta inteira.
- O intervalo conta-se do início da volta, e uma volta atrasada não empurra a
  seguinte.
- *O que se observa:* um anúncio mudo custa no máximo 3 s, dentro dos 30 s
  da volta. Copiar a impressão de um membro continua possível, mas já não leva
  a lista (P3).

*O limite por endereço admite à entrada (P5).*
- Uma camada antes da leitura do corpo, nas três rotas, **reserva** uma ficha.
  Sem ficha, responde 503 `cheio` com `Retry-After: 6`, sem ler o corpo.
- Devolve-se a ficha quando o pedido acaba em trabalho aceite: uma oferta de
  quem foi aceite, uma troca entre membros (ou que fica entre membros, P1).
- Uma rajada de 64 pedidos concorrentes deixa passar 10.

*Fora do executor, e sem verificar duas vezes (P6).*
- O cliente da troca e o convite assinam e juntam em `spawn_blocking` (as
  funções passam a receber `Arc<Familia>`).
- `Lista::juntar` sai logo, sem verificar nada, quando a outra não traz atos
  novos: é o caso de quase todas as trocas.

*Retoques.*
- P7: a app diz, como o terminal, que nada mudou no `JaEmFamilia`.
- P8: um nome final que seja ligação simbólica, válida ou não, passa ao nome
  seguinte.
- P9: a app revoga também por nome ou impressão, para os membros que o painel
  não mostra.
- O3: um `familia.json` que desaparece com a app aberta é regravado com a
  lista da memória (sair da família faz-se pela app ou pelo terminal, não
  apagando o ficheiro).
- O4: a troca passa a ter 5 s sem receber nada e 60 s no total, em vez de 5 s
  no total.
- O5: os revogados no painel também param em 500, com o total.
- Ficam ditos: O1 (uma nomeação de antes, sem aparelho, renova como sempre) e
  O6 (sem versão da lista; um binário de antes aceita um convite sem conferir
  a chave de administração; só existe em ensaio). O2 (FIFO ou ligação no
  lugar da trava) já estava dito. O7 (o `terminal.py` falha às vezes no
  Ctrl+C) é anterior a este ramo e fica para quando se mexer no terminal.

**Como ficou (2026-12-04, ramo `nucleo`).** Verificado em loopback, com o
`testar.sh` e com a app em build debug numa só máquina (o convite cifrado do
`pombo` para a app passa no `conduzir.py`). Entre máquinas reais fica para a
validação do fim do S7.
- `core`: `Lista::juntar` sai sem verificar quando não há atos novos;
  `Lista::mais_recente`; `seal_list`/`open_list` (domínio `pombo-lista-v1`).
- `rede::protocolo`: `ListaCifrada` (`ListaEntregue::cifrar`,
  `ListaCifrada::abrir`).
- `rede::troca`: convite e troca vão cifrados; `conferir_convite` exige que
  quem entrega seja membro e, se a nomeação o diz, o aparelho da chave;
  `atender_troca` junta a lista de quem passa a membro; `convidar` e
  `trocar` recebem `Arc<Familia>` e assinam, cifram, decifram e juntam em
  `spawn_blocking`; o cliente da troca tem 5 s de leitura e 60 s no total;
  a volta periódica filtra pelos membros (até 16), 4 de cada vez, 3 s por
  identidade e 30 s por volta, com `interval` que salta voltas perdidas;
  `Convite::atualizada`.
- `rede::familia`: `reconhecido`, `nao_me_reconhece`, `desconhecida`, `sair`
  (guarda o ficheiro e o pino ao lado); `fundir` guarda a lista da memória se
  o ficheiro desaparecer com o pino lá; depois de sair noutro processo, a
  escrita seguinte recusa-se em vez de ressuscitar a família.
- `rede::limite`: `reservar` (ver e gastar sob o mesmo trinco) e `devolver`.
- `rede::receber`: a camada `por_endereco` reserva antes do corpo (503 com
  `Retry-After: 6`); oferta aceite e troca entre membros devolvem a ficha;
  uma ligação simbólica no nome final nunca conta como o mesmo ficheiro.
- `rede::painel`: `revogados` até 500 (os que guardam chave primeiro) e
  `revogados_total`; `desconhecida`; `revogar_por_nome` e `escolher`
  (passaram do CLI para aqui).
- App: data da lista no cartão; aviso de família desconhecida com «Sair da
  família» (dois toques); revogar por nome quando os membros estão cortados;
  `JaEmFamilia` diz que nada mudou; nota dos revogados cortados.
- CLI: `pombo familia sair`; data da lista no aviso do convite; o `estado`
  avisa da família desconhecida e dos revogados cortados.
- Testes novos: cada condição do convite isolada (chave retirada, chave de
  outro aparelho, quem entrega não é membro, quem entrega revogado); o 202
  perdido fecha na troca; a cópia velha de um retirado avisa e deixa sair;
  limite antes do corpo (503 e `Retry-After`); rajada de 64 passa 10; as
  trocas entre membros não esgotam o limite; volta com 50 anúncios mudos
  acaba em menos de 6 s e só contacta o membro; o ficheiro que desaparece;
  `desconhecida`; a lista cifrada só abre quem a recebe; ligação válida no
  nome final. Mutações nas condições novas: todas partem um teste.
