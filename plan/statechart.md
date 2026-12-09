# Estados vistos por quem usa a app

O que a janela mostra e o que a faz mudar. Os dois primeiros diagramas são
lidos pelo `ui/tests/statechart.test.ts`: cada seta é conferida contra o
código (`transfers.ts`, `reception.ts`), e um evento sem seta tem de deixar o
estado como está. Mudar o comportamento obriga a mudar o desenho, e o
contrário também.

## Um cartão de transferência

Um envio novo do mesmo ficheiro substitui o cartão que acabou. Um cartão
acabado não volta atrás com um evento atrasado (a rede pode mandar dois finais
numa corrida entre cancelar e acabar): o que chegou fica chegado, e cancelado
ou falhado só cedem a «chegou», porque o ficheiro está lá. A corrida que o
explica está no modelo TLA+ ([tla/README.md](tla/README.md)).

```mermaid
stateDiagram-v2
  [*] --> running: offer
  running --> running: progress
  running --> done: received
  running --> done: sent
  running --> cancelled: cancelled
  running --> failed: failed
  done --> running: offer
  cancelled --> running: offer
  failed --> running: offer
  cancelled --> done: received
  cancelled --> done: sent
  failed --> done: received
  failed --> done: sent
```

## A receção (Definições → Receção)

Uma resposta atrasada nunca volta a «a arrancar».

```mermaid
stateDiagram-v2
  [*] --> starting
  starting --> listening: listening
  starting --> failed: failed
  listening --> listening: listening
  listening --> failed: failed
  failed --> listening: listening
  failed --> failed: failed
```

## O separador Família

Lido por `ui/tests/statechart.test.ts` contra `familyScreen` em
`ui/src/lib/family.ts`, que o componente usa para escolher o ecrã; o percurso
na app real é o `family_run` em [scripts/drive.py](../scripts/drive.py).

```mermaid
stateDiagram-v2
  [*] --> no_family
  no_family --> root_code: create
  root_code --> confirm_paper: written
  confirm_paper --> password: confirmed
  password --> panel: created
  no_family --> panel: joined
  panel --> panel: changed
  panel --> unknown: unrecognised
  unknown --> no_family: left
  panel --> problem: unreadable
```
