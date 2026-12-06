---
status: fechado
---

# S5 — Interface e desktop ✅ fechado a 2026-12-01 (ver «Fecho do S3, S5 e S6»)

### S5 — Interface e desktop ✅ fechado a 2026-12-01 (ver «Fecho do S3, S5 e S6»)

Aplicação gráfica a funcionar em Linux. Recebe e envia, com progresso ao vivo.

`ui/src/App.svelte` · `ui/src/lib/api.ts` · `ui/src/app.css` ·
`ui/src-tauri/src/lib.rs` · `rede/` (extraída de `cli/`)

**Feito**
- [x] `rede/` extraída de `cli/`, comunicando por eventos em vez de imprimir.
- [x] Tauri v2 + Svelte 5, com o desenho convertido.
- [x] Lista de dispositivos, envio, progresso, número de segurança.
- [x] Tema claro e escuro, com botão que ganha sobre a preferência do sistema.
- [x] **Bytes nunca passam pelo IPC** — só nomes, tamanhos e contagens.
- [x] Verificado: 40 MB do CLI para a aplicação, byte a byte idênticos.
- [x] **Corre em Windows** (2026-11-30, antes das cinco correções).

**Estrutura que a interface obrigou a criar**

A lógica de transferência vivia em `cli/`, e a interface precisava exatamente
da mesma. Adiei a separação em S3 de propósito — nessa altura o CLI era o único
consumidor — e fiz-a agora, que deixou de ser:

```
core/  protocolo, identidade, cifra, blocos     (também irá para wasm)
rede/  descoberta, envio, receção               (não escreve no terminal)
cli/   terminal                                  ┐ os dois só diferem
ui/    Tauri + Svelte                             ┘ no que fazem aos eventos
```

A camada de rede comunica por `Evento` entregue a um fecho. O CLI imprime-os, a
interface desenha-os. Os 57 testes passaram sem alterações, o que era o ponto: a
refatoração mudou onde o código vive, não o que faz.

**Dificuldades e detalhes**

- **O desenho vinha empacotado.** O ficheiro de 468 KB era um carregador que
  descompactava a página em tempo de execução; o HTML real estava numa string
  JSON lá dentro. Extraído para `design/interface.html`.
- **O desenho só trazia tema escuro**, apesar de eu ter pedido os dois. O claro
  foi acrescentado pelos mesmos nomes de token, para que nenhum componente
  precise de saber em que tema está. O botão usa `data-theme`, que tem de ganhar
  nos dois sentidos e não apenas quando coincide com a preferência do sistema.
- **A escala de espaço vinha de uma grelha de apresentação** — valores como
  2,8 px e 8,4 px, que o browser arredonda de forma inconsistente entre
  elementos. Passou a inteiros.
- **Áreas seguras desde já.** No iPhone a aplicação corre instalada no ecrã
  principal, sem barra de browser a proteger o conteúdo; sem `env(safe-area-*)`
  o cabeçalho fica sob o entalhe e os botões sob a barra de gestos. Custa duas
  linhas agora e evita refazer o layout no S9.
- **O servidor arranca com a aplicação.** Ter a janela aberta é o que significa
  estar disponível para receber; pedir que se ligue algo à parte seria a
  primeira coisa que alguém esqueceria.
- **`Identity` não é clonável de propósito**, para que material secreto não se
  espalhe por descuido. A cópia para as tarefas em segundo plano é explícita e
  está num sítio só.
- **`app.emit` exige `Clone`** no tipo do evento — o Tauri pode ter várias
  janelas a receber o mesmo acontecimento.
- **O `--release` do workspace passou a arrastar a árvore do Tauri**, que é
  enorme. Para o CLI usa-se `cargo build --release -p pombo-correio`.
- **A aplicação não se compila com `cargo`.** Um `cargo build -p
  pombo-correio-app` produz um binário que abre com *"Could not connect to
  localhost: Connection refused"*: o `cargo` não corre o `beforeBuildCommand`
  que gera o `dist/`, não embebe esses ficheiros, e deixa o `devUrl` a apontar
  para o Vite. Compila-se com `npm run app:build`. Ver `COMO_CORRER.md`.
- **O sintoma engana, e enganou-me.** Com a interface a falhar, *o resto
  funciona na mesma* — a aplicação fica à escuta, é descoberta por mDNS e recebe
  ficheiros correctamente. O meu teste inicial confirmou que o processo não
  rebentava e que uma transferência de 40 MB chegava íntegra, e dei S5 por
  verificado. Nunca tinha confirmado que a janela desenhava alguma coisa.
  **Verificar uma aplicação gráfica exige provar que a interface carregou**, e
  não apenas que o processo sobreviveu. A prova usada: o comando `identidade` só
  é invocado pelo frontend, por isso um `eprintln` lá dentro distingue os dois
  casos sem ambiguidade.

**Ecrãs do desenho ainda sem suporte no núcleo:** histórico, emparelhamento por
QR, dispositivos de confiança, prazo dos links, modo simples. Ficaram de fora em
vez de aparecerem sem função — o histórico e o QR entram quando houver onde os
guardar, os links no S9.
