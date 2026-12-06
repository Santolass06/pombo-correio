---
status: fechado
---

# Raiz em papel e em ficheiro (desenho, 2026-12-03, ramo `raiz`)

Parte do [S7](CONTEXT.md).

#### Raiz em papel e em ficheiro (desenho, 2026-12-03, ramo `raiz`)

*Código em papel.* Os 32 bytes da chave da raiz em Crockford base32 (sem I, L,
O nem U; ao ler, `I`/`L` valem 1 e `O` vale 0, maiúsculas ou minúsculas,
espaços e hífenes ignorados): 52 letras, em 13 grupos de 4, cada um com uma
quinta letra de controlo (BLAKE3 do número do grupo e das 4 letras). Um 14.º
grupo, de 5 letras, controla a chave inteira. São 14 grupos de 5, numerados.
Uma letra trocada num grupo é apanhada com 31 hipóteses em 32 e diz-se em que
grupo está; o grupo final apanha o resto. A prova definitiva é outra: a chave
pública que sai do código tem de ser a raiz da família que o aparelho segue.

*Ficheiro cifrado.* JSON com o formato (`pombo-raiz-v1`), a chave pública da
raiz (para se saber de que família é sem a palavra-passe), os parâmetros do
Argon2id (64 MiB, 3 passos, 1 via), o sal (16 bytes), o nonce (24) e a chave
cifrada com XChaCha20-Poly1305. O cabeçalho entra como dados associados: mudar
os parâmetros ou a chave pública estraga a decifragem. Ao ler, recusa-se mais
de 4 vezes o que se grava — memória acima de 256 MiB, trabalho (memória ×
passos) acima de 768 MiB·passos, ou mais de 4 vias —, para um ficheiro hostil
não prender o aparelho.
Grava-se `0600`, nunca por cima de um ficheiro que já exista.

*Palavra-passe.* A sugerida são 6 palavras da lista longa da EFF (7776
palavras, cerca de 77 bits), separadas por hífenes. Uma escolhida à mão tem de
ter pelo menos 16 caracteres e uma estimativa de pelo menos 60 bits: palavras
da lista contam 12,9 bits cada; o resto conta pelo conjunto de caracteres
usado, com as repetições a descontar. É uma estimativa grosseira, que trava as
fracas óbvias, não um medidor.

*Criar a família* (`pombo familia criar`, só sem família): gera a raiz e a chave
de administração deste aparelho; a raiz nomeia-a, e ela inscreve este
aparelho. Mostra o código e pede dois grupos ao acaso; só depois de os dois
baterem certo grava a chave de administração (`administracao`, `0600`) e a
lista (`familia.json`). Com `--ficheiro`, grava também o ficheiro cifrado. A
raiz não se grava em claro em lado nenhum e apaga-se da memória ao sair.

*Usar a raiz* (`pombo familia raiz`): lê o código (pela entrada, nunca como
argumento — ficava no histórico da shell) ou o ficheiro, confere que é a raiz
da família deste aparelho e, com `--exportar`, grava-a noutro ficheiro cifrado
(do papel para ficheiro, ou mudar a palavra-passe). Nomear e retirar
administradores com ela é do ramo seguinte.

*Falhas:*
- desistir antes de confirmar: nada fica gravado e a raiz perde-se — não há
  família, recomeça-se;
- um grupo mal copiado ou mal escrito: diz-se qual; o grupo final apanha o resto;
- palavra-passe errada ou ficheiro estragado: a mesma mensagem (a cifra não os
  distingue), e nada muda;
- o código ou o ficheiro são de outra família: diz-se, e nada muda;
- o programa morre depois de gravar a chave de administração e antes da lista:
  fica uma chave sem família, inofensiva; criar outra vez escreve por cima;
- o terminal mostra a palavra-passe escrita onde não se consegue desligar o eco
  (Windows): diz-se antes de a pedir;
- Ctrl+C a meio da palavra-passe: o eco volta, sai com 130 e nada fica gravado.

*Fica de fora:* os ecrãs da app (ramo do painel); o apagar seguro de toda a
memória (CORE-10).

**Revisão de `raiz` (2026-12-03), corrigida no ramo `administradores`.** Sem
bloqueador criptográfico. Corrigido:
- *Z1:* um `familia.json` de outra família que não a da chave de
  administração deste aparelho não se segue, e diz-se (não troca de família
  calado). A fixação completa da raiz continua para a inscrição.
- *Z2:* `criar` vê o problema do `familia.json` antes de mostrar o código, e o
  ficheiro cifrado só se grava depois de a família existir.
- *Z3:* `gravar_novo` escreve ao lado, sincroniza e publica sem sobrepor
  (ligação física; numa pen em FAT, mudança de nome), e sincroniza a pasta.
  Um processo morto a meio já não deixa o backup vazio com o nome final
  (provado com `ulimit -f 0` no `familia.sh`; o código anterior deixava-o).
- *Z4:* ao ler, no máximo 4 vezes a memória e o trabalho do que se grava
  (256 MiB), o `cifrado` com o tamanho certo e o ficheiro até 64 KiB, tudo
  antes do Argon2; falta de memória tem mensagem própria; só ficheiros
  normais (um FIFO não prende).
- *Z5:* mensagens do papel: tamanho ao contrário, carácter de controlo
  escapado, grupo final.
- *Z6:* contam-se os atos que não valem, não a diferença de comprimentos: um
  ato repetido já não bloqueia as gravações.
- *Z7:* uma lista sem administradores no `familia.json` não se segue.
- *Z8:* a sugestão não usa as quatro palavras com hífen; o teste corre 3000.
- *Z9:* testes do nome cortado no corpo assinado e do grupo final; o eco e o
  Ctrl+C num pseudo-terminal passam a correr no `testar.sh`
  (`scripts/terminal.py`).
- *Z10:* a estimativa desconta palavras-passe comuns, repetições inteiras e
  sequências (`passwordpassword`, `Password12345678!` recusadas).

**Como ficou (2026-12-03, ramo `raiz`).** `core/src/raiz.rs`: `para_papel`,
`de_papel` (com `ErroDoCodigo::{Letra, Tamanho, Grupo, Geral}`),
`grupo_confere`, `grupos_para_confirmar`, `cifrar`/`decifrar`/`raiz_do_ficheiro`
(com `ErroDoFicheiro::{Formato, Exagerado, PalavraPasse}`), `sugerir`,
`bits_estimados`, `aceitavel`. Dependências novas no `core`: `argon2` (sem as
predefinições) e `zeroize` (já vinha na árvore pelo `ed25519-dalek`). A lista
da EFF fica em `core/src/palavras/`, com a origem e a licença (CC BY 3.0).
`rede`: `familia::{Fundacao, carregar_administracao, gravar_raiz_cifrada}`,
`Familia::{criar, e_a_raiz}`, `disco::gravar_novo` (nunca por cima). A chave de
administração grava-se em `administracao` (JSON com a raiz a que pertence),
`0600`. Terminal: `pombo familia {criar [--ficheiro], raiz [--ficheiro]
[--exportar], estado}`; a palavra-passe lê-se sem eco pelo `stty` em Unix.
`scripts/familia.sh` conduz o binário como uma pessoa (lê o código, responde aos
grupos pedidos, erra de propósito) e corre no `testar.sh`. Verificado nesta
máquina, também num pseudo-terminal: palavra-passe escondida, eco de volta no
fim e depois de Ctrl+C. Não testado em Windows nem em macOS.
