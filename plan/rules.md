# Regras de trabalho

As regras de cada sessão, com a fundamentação. O resumo operacional está em [AGENTS.md](../AGENTS.md); as armadilhas, em [pitfalls.md](pitfalls.md).

## Workflow

1. Trabalho dividido em **sprints**. Cada sprint acaba em algo que corre e se
   testa — não em código a meio.
2. **Commits por unidade coerente**, não só no fim do sprint. Um sprint são
   dias; um único commit gigante torna o `git bisect` inútil.
3. Fim de sprint: testes verdes, o ficheiro do sprint atualizado, e uma **tag**
   `sprint-N` a marcar a fronteira. **Ramos e integração contínua (decidido a
   2026-12-01):** cada funcionalidade no seu ramo, junta à `main` à medida que
   fica pronta, depois de testada localmente o melhor possível. A integração
   contínua corre só no fim do sprint, a pedido, e passa antes da tag: custa tempo
   e tem limites. Consequência aceite: um erro que só apareça noutro sistema
   descobre-se no fim do sprint. Os alertas de dependências revêm-se na sessão de
   detalhe de cada sprint e atualizam-se num ramo; o Dependabot só avisa, não abre
   pedidos de alteração.
4. A pasta `plan/` é a **única** fonte de verdade do plano. Atualizado à medida
   que se executa: o que ficou feito, o que se descobriu, o que se decidiu
   mudar. O plano original em `~/.claude/plans/` está morto.
5. **Implementação manual, sem delegar a modelos mais fracos.** Cada subagente
   arranca a frio e volta a derivar o contexto, o que aqui é mais caro, não mais
   barato. Delegar compensa em trabalho mecânico e paralelo (o mesmo padrão em
   dezenas de ficheiros); este projeto é protocolo e cifra, onde os erros são
   silenciosos e passam nos testes que um modelo mais fraco escreveria.
   Reavaliar se aparecer fan-out genuinamente mecânico. **Revisão (decidido a
   2026-11-30):** no fim de cada bloco de trabalho o dono do projeto manda um agente rever
   o diff e devolve o relatório; cada achado verifica-se no código e corrige-se.
   O Opus serve de conselheiro. Push só depois de perguntar.
6. **Implementação na máquina local, não no ambiente web/remoto.** O código dos
   sprints é escrito, corrido, testado e commitado numa máquina local. O
   ambiente remoto é efémero, não tem rota para os aparelhos de teste e é
   reciclado por inatividade — serve apenas para planear e rever. Não é
   preferência: o critério do S3 (validar na rede local e entre x86-64 e ARM64)
   é impossível a partir do remoto.
7. Cada bocado de lógica não-trivial deixa **um teste que falha se a lógica
   partir**. Sem frameworks e sem suites por função.

8. **Desenhar antes de implementar, para o que envolve duas partes, protocolo,
   estado ou timing.** Escreve-se no ficheiro do sprint, por extenso e com trechos de código se
   ajudar, como a coisa funciona — o **caminho feliz e os de falha** — antes de
   codificar, e adapta-se ao que se encontrar. Não é para tudo: uma correção
   local trivial dispensa-o. É para o que tem duas pontas. A pergunta que **tem**
   de ser respondida no desenho: *o que é que cada lado observa, e quando?*. Foi
   saltá-la que fez o cancelamento nascer partido — o aviso ia pela ligação que
   estava a ser cortada, o que se via num segundo a traçar o fluxo.

9. **Pré-mortem numa linha para qualquer mudança de protocolo:** *se esta ligação
   morrer agora, o que é que cada lado conclui?*. Barata, e apanha desenhos que
   dependem de a ligação sobreviver ao que a está a matar.

10. **Ser honesto sobre onde uma coisa foi provada.** Cada afirmação de "feito"
    diz *onde* foi verificada, e **loopback, build debug, ou uma só máquina não
    contam como prova de comportamento distribuído nem de desempenho real**.
    "Lógica verificada em loopback" e "validado entre máquinas" são estados
    diferentes; trocá-los foi a raiz de vários problemas desta fase (velocidade,
    dispositivo a listar-se a si próprio, cancelamento) — todos só apareceram em
    hardware real depois de dados por feitos. Um sprint com uma ponta distribuída
    só fecha com validação em máquinas reais, como o S3 já exige.

11. **Nenhuma plataforma para trás.** O critério de fecho de cada funcionalidade
    traz uma linha por plataforma: validada, ou impossível e porquê. «Compila na
    integração contínua» não é «validada».

12. **Uma coisa de cada vez**, completa (núcleo, interface, CLI, teste,
    documentação, validação) antes da seguinte.

13. **Ecrãs novos nascem prontos para o S16:** estilos e componentes comuns,
    elementos com nome para o leitor de ecrã, utilizáveis por teclado, letra que
    aceita ser aumentada.

14. **Corrigir com uma verificação, não com prosa** (experiência de 2026-12-06,
    a partir da talk «All Code Is Slop (Except Mine)» de Lauren Tan). Um erro que
    já aconteceu, apanhado por quem trabalha ou apontado numa revisão, trava-se
    primeiro no código (uma API que não o deixa escrever), depois numa
    verificação (um teste, uma guarda em `scripts/guards.py`, um passo de um
    ensaio). Prosa ([pitfalls.md](pitfalls.md), memórias, comentários) só para o
    que pede juízo. Com agentes, o código é a memória: um remendo no repositório
    copia-se como padrão, e a prosa não trava a alteração seguinte. Por isso:
    - **o código não tem comentários.** Uma razão vai para um nome, um teste,
      a mensagem de uma lint (`clippy.toml`) ou o `reason` de um
      `#[expect(...)]`. Fica só o `// SAFETY:` junto de um `unsafe`. Guarda:
      `comments` em `scripts/guards.py`;
    - **uma família de erros que volta vira API ou lint:** ler ficheiros só
      por `core::regular`, devolver a ficha do limite só com `AcceptedWork`,
      esperar pelo cancelamento com `Cancel::cancelled` em vez de o consultar
      com temporizadores, e nunca um `sleep` fixo (proibido pelo clippy, e nos
      testes pela guarda);
    - **limpar os exemplos antigos** que o agente seguinte copiaria, logo a
      seguir a pôr a lint.
    - **ler provas, não código.** Uma mudança fecha com a prova de que faz o
      que diz: um teste que falha sem ela, a app conduzida
      (`scripts/app.py`, captura de ecrã), o mapa
      [features.md](features.md) atualizado, e antes de juntar um ramo os
      mutantes do que ele mudou (`scripts/test.sh --mutation main`; um sobrevivente é
      código que nenhum teste vigia). Estado partilhado entre duas pontas
      ganha um desenho que um teste lê ([statechart.md](statechart.md)) ou
      um modelo TLA+ ([tla/](tla/README.md)); os números do que uma pessoa
      sente comparam-se com `scripts/metrics.py`.

---

## Nada pessoal no repositório

O repositório é público. Em ficheiros, comentários, mensagens de commit e
releases não entram nomes de pessoas, familiares, os seus aparelhos, a casa, a
rede, endereços nem nomes de máquinas. Isso anota-se fora do repositório.

## Idioma

**Código em inglês** (desde o S7b): identificadores, comentários, nomes de
ficheiros, o protocolo no fio, os nomes em disco, a ponte (IPC) e os comandos
e opções do terminal. **Em português de Portugal:** tudo o que uma pessoa lê
— interface, mensagens de erro, ajuda e saída do terminal —, os commits e os
documentos de desenvolvimento (`AGENTS.md`, `plan/`). A documentação para quem
chega de fora — `README.md`, `COMO_CORRER.md`, `SECURITY.md` e
`ui/README.md` — é em inglês.

## Integração contínua: os comandos

Só no fim do sprint (regra 3), à mão, e tem de passar antes da tag:
`gh workflow run tests --ref main` e `gh workflow run codeql.yml --ref main`
(com o `.yml`: o nome sozinho colide com a análise do próprio GitHub). Um
workflow só se dispara se o ficheiro já existir na `main`. Não a disparar por
pequenas alterações.
