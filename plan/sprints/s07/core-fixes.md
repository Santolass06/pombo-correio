---
status: fechado
---

# Correções do core antes dos vetores (desenho, 2026-12-03, ramo `nucleo`)

Parte do [S7](CONTEXT.md).

#### Correções do core antes dos vetores (desenho, 2026-12-03, ramo `nucleo`)

Os achados do `core` que mexem no que fica escrito ou na cifra: tratam-se
antes de os vetores ficarem fixos. O CORE-11 (`verify_strict`) já está feito;
fica um teste de regressão com uma chave fraca.

**Identidade com soma (CORE-5).** Um bit trocado nas chaves, ou 64 bytes
quaisquer, liam-se como outra identidade, sem aviso. Formato novo:
`"POMBO-ID"` ‖ versão (1 byte, `2`) ‖ 32 bytes Ed25519 ‖ 32 bytes X25519 ‖
nome ‖ soma de 32 bytes (BLAKE3 em modo de derivação,
`"pombo-identidade-v2"`, sobre tudo o que vem antes).
- *Ler:* com a marca, confere o tamanho e a soma; se não baterem, é erro
  («identidade estragada») e **nunca se grava por cima**: o `load_or_create`
  já devolve o erro em vez de gerar outra, e a app e o terminal mostram-no.
  Sem a marca, é o formato de antes (64 bytes e o nome): lê-se, e o
  `load_or_create` regrava-a no formato novo, sob o trinco.
- *O que se observa:* nada. A mesma identidade, o mesmo número. Uma identidade
  estragada pára o arranque com o erro, em vez de virar outro aparelho.
- *Falhas:* a regravação é a escrita atómica de sempre (ao lado, depois
  `rename`). Se falhar a meio, fica a antiga, que volta a ler-se.
- A soma apanha estragos acidentais. Não trava quem pode escrever o ficheiro:
  esse também o substitui por inteiro. A âncora continua a ser o número.
- Um ficheiro antigo que comece por acaso pela marca: 1 em 2⁶⁴. Aceita-se.

**Envelope recusa chaves de ordem baixa (CORE-7).** Com uma chave X25519 de
ordem baixa no destino, o segredo partilhado é zero e qualquer um abre o
envelope. `Envelope::seal` passa a devolver `Result` e recusa um Diffie-Hellman
que não contribui (`was_contributory`); `Envelope::open` recusa o mesmo
vindo do efémero; `shared_key` também.
- *O que cada lado observa:* quem envia para uma identidade assim recebe
  «a chave de cifra do destino não serve» antes de mandar a oferta. Quem
  recebe um efémero de ordem baixa responde como a um envelope que não abre
  (a recusa que já existe).
- *Pré-mortem:* não muda o fio. Uma chave normal nunca dá um segredo
  não-contributivo, e os vetores continuam a abrir.
- A correção de raiz é fixar a chave (destino confirmado, S7); isto é defesa
  em profundidade, e continua a valer com o envelope híbrido do S7c.

**Limite de blocos no core (CORE-9).** `MAIS_BLOCOS = 1 << 17` (128 GiB com
blocos de 1 MiB), no `core`:
- `Manifest::validate` recusa mais do que isso. `from_reader` pára ao passar o
  limite, sem ler o resto.
- Quem envia confere o tamanho do ficheiro antes de o ler
  (`Manifest::cabe(tamanho)`): «maior do que 128 GiB: não se envia».
- O resumo do ficheiro corre fora do executor (`spawn_blocking`), com um
  leitor que consulta o cancelamento: cancelar durante o resumo pára-o.
- Um teste no `rede` prova que uma oferta com `MAIS_BLOCOS` cabe no
  `LIMITE_DA_OFERTA` (64 MiB). É o que mantém os dois limites alinhados.
- *O que cada lado observa:* até 128 GiB, nada muda. Acima, quem envia sabe-o
  logo, e quem recebe recusa o manifesto como mau, antes de alocar a árvore.

**Segredos apagados da memória (CORE-10).**
- `TransferKey` apaga-se ao largar (`ZeroizeOnDrop`) e deixa de ser `Clone`.
- O `chacha20poly1305` com a funcionalidade `zeroize`, que já vem com ele
  (não é dependência nova).
- O segredo partilhado, a chave de embrulho e o texto do envelope ficam em
  `Zeroizing`.
- `Identity` passa a ser `Clone` (as chaves dela já se apagam sozinhas): as
  cópias deixam de passar por `secret_bytes`, que fica só para gravar e
  devolve `Zeroizing`.
- O conteúdo decifrado dos blocos não se apaga: vai para o disco na mesma.

**Vetores (CORE-12).** Os de agora têm um bloco só. Acrescenta-se, com
conteúdo determinístico (sem ficheiros grandes no repositório):
- os manifestos de um ficheiro vazio, de 2 MiB exatos e de 2 MiB + 7 bytes;
- o último bloco selado deste (índice 2, 7 bytes);
- `identidade-v2` ao lado de `identidade`: as duas têm de abrir, com o mesmo
  número.

O `gerar` passa a escrever cada ficheiro que falte, em vez de desistir por a
pasta existir. O teste confere que a `sessao` do aceite é o início da
assinatura da oferta.

**Como ficou (2026-12-03, ramo `nucleo`).** Verificado em loopback, numa só
máquina. Não muda o fio, por isso não há nada a validar entre máquinas além
do que o fim do S7 já valida.
- `core::identity`: formato com marca, versão e soma. O de antes lê-se, e o
  `load_or_create` regrava-o (provado também com o binário: o mesmo número, e
  o ficheiro passou a `POMBO-ID`). Uma identidade estragada é erro e não se
  substitui. `Identity: Clone`; `secret_bytes` só para gravar, em `Zeroizing`
  (a cópia `copiar` da app e as do terminal passaram a `clone`).
  `shared_key` devolve `Result` e recusa uma chave de ordem baixa.
- `core::crypto`: `Envelope::seal` devolve `Result` e recusa um destino de
  ordem baixa; `open` recusa um efémero de ordem baixa. `TransferKey` apaga-se
  ao largar e não se copia (com `Drop` à mão: a derivação traria uma
  dependência nova). `chacha20poly1305` com `zeroize`.
- `core::chunk`: `MAIS_BLOCOS = 1 << 17`, `Manifest::cabe`; `validate` e
  `from_reader` respeitam-no.
- `rede::enviar`: confere o tamanho antes de ler; o resumo corre em
  `spawn_blocking`, com um leitor que pára ao cancelar (e o envio acaba como
  cancelado, sem oferta).
- `rede::protocolo`: teste de que a oferta com `MAIS_BLOCOS` e um nome de 255
  bytes cabe nos 64 MiB.
- Vetores: `identidade-v2`; manifestos vazio, de 2 MiB e de 2 MiB + 7; o último
  bloco selado deste. O `gerar` escreve cada ficheiro que falte e recupera a
  chave da oferta já escrita (abre-a com a chave de teste de quem recebe).
- Mutações: tirar cada correção faz falhar o seu teste.
