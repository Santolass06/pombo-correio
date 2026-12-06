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

Não é lido por um teste unitário: percorre-o o `family_run` em
[scripts/drive.py](../scripts/drive.py), na app real.

```mermaid
stateDiagram-v2
  [*] --> sem_familia
  sem_familia --> codigo_da_raiz: Criar família
  codigo_da_raiz --> confirmar_o_papel: guardei o código
  confirmar_o_papel --> palavra_passe: o código confere
  palavra_passe --> painel: criar
  sem_familia --> painel: aceitar um convite
  painel --> painel: inscrever, revogar, validade
  painel --> aviso_desconhecido: nenhum membro reconhece este aparelho
  aviso_desconhecido --> sem_familia: Sair
  painel --> problema: family.json ilegível
```
