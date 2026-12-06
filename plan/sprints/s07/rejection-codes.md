---
status: fechado
---

# Recusas por código e textos num só sítio

Parte do [S7](CONTEXT.md).

#### Recusas por código e textos num só sítio

As recusas de quem recebe passam a **código de erro** no fio (hoje são texto que
quem envia mostra tal como chega), antes de os vetores de compatibilidade
ficarem fixos. Os textos da app e do terminal juntam-se num catálogo, para os
ecrãs novos nascerem traduzíveis (ver «App em inglês»).

**Como ficou (2026-12-02, ramo `recusas-por-codigo`).**
- Uma recusa é `{"codigo": "..."}`, o `enum` `protocolo::Recusa` (nomes no fio
  presos por teste). O pormenor da falha não viaja (podia levar caminhos
  locais): fica nas métricas de quem recusa. O estado HTTP continua a
  acompanhar o código, para quem não leia o corpo, e também está preso por
  teste: o 401 é o «por aceitar» de uma app de antes dos códigos.
- `rede/src/textos.rs` tem os textos de cada código para quem recebe e para quem
  envia (as frases diferem: «não consegui gravar» / «o destino não conseguiu
  gravar»), e as falhas de ligação de quem envia. As falhas a meio da receção
  levam o código no erro (`context`/`bail!`), e é ele que escolhe o texto.
- Um código desconhecido (app mais nova) dá um texto genérico que pede para
  atualizar; uma resposta só com texto (app antiga) mostra-se limpa, como antes.
- `ui/src/lib/textos.ts` tem os textos dos cartões novos do S7; os dos ecrãs
  antigos ficam no componente até ao S16.
- A recusa «por aceitar» passou do 401 sozinho para o código `por_aceitar`.

**Revisão do «Destino confirmado» (2026-12-02), corrigida no ramo
`recusas-por-codigo`.** Um agente reviu `acdc610`; sem bloqueador de segurança.
Corrigido:
- Os cartões à espera (confirmar destino, à espera de aceitação, pedidos de
  aceitação) perdiam-se se a janela recarregasse: a ponte guarda o aviso de
  cada um e a janela pede-os ao arrancar (`pendencias`).
- Dois envios para o mesmo destino desconhecido davam dois cartões, e confirmar
  um deixava o outro preso: as esperas agrupam-se por destino e saem juntas.
- Os registos mudavam a memória antes de gravar: se a gravação falhasse, o
  aparelho passava só nessa sessão. Agora grava-se primeiro.
- `destinos.json` nascia `0644` e a gravação seguia ligações simbólicas: ver a
  linha da gravação em disco, acima.
- O README prometia o aviso de mudança de chave em todos os casos; só aparece
  quando o nome se mantém (a comparação é sempre pedida).
- O ficheiro era lido por inteiro antes de pedir a confirmação; agora pede-se a
  identidade primeiro.
- A espera da ponte ganhou testes (`Esperas`).

**Revisão de `lista-assinada` (2026-12-03), corrigida no ramo
`cancelamento-assinado`.** Um agente reviu `dbe3198`; sem bloqueador no que está
ligado. Corrigido:
- `seguir` renovava com qualquer lista da mesma raiz, até uma vazia, sem
  assinatura nenhuma. Agora entrar é só sem família e com administrador;
  `juntar` não renova; `renovar(par)` exige que `par` seja membro desta lista,
  em dia, e uma lista expirada não se ressuscita por contacto.
- O nome de um destino revogado chegava cru ao terminal e à janela: o
  `mostravel` passou para a `rede` e serve os erros, o terminal e a janela.
- `familia.json` tinha o limite de 1 MiB dos outros registos, e por cima disso
  lia-se como «sem família», calado. Agora tem limite próprio (16 MiB), cada
  nome de ato tem no máximo 120 caracteres, nunca se grava o que não se leria,
  e um ficheiro que existe e não se lê dá um aviso ao arrancar e não se
  escreve por cima. Na app o aviso só vai para o registo: o ecrã é do painel.
- Somas sem saturação com valores extremos; a ordem dos atos no fim dá erro.
- Teste que prende o `verify_strict` (a branda aceitaria uma chave neutra).
- `assinar` voltava a verificar a lista inteira a cada ato; confere só o novo.
- COMO_CORRER e README atualizados.

**Para decidir no ramo da inscrição:**
- Renovar por contacto com um membro em dia deixa um aparelho revogado noutro
  lado — mas ainda membro na nossa lista, que não sabe da revogação — renovar
  a nossa lista a cada encontro, e a validade deixa de o cortar. Alternativas:
  renovar só com atos novos de administradores, ou um ato de «presença» que o
  aparelho de um administrador assine de tempos a tempos.
- A raiz fica-se pelo `familia.json`: outro ficheiro no arranque troca de
  família sem cerimónia. A inscrição deve fixá-la noutro sítio e dizer o que
  faz a um `familia.json` de outra família.

**Revisão de `recusas-por-codigo` (2026-12-02), corrigida no ramo
`lista-assinada`.** Um agente reviu `ea66059`; sem bloqueador de segurança.
Corrigido:
- Um 401 sem código (texto da versão anterior, ou corpo vazio) volta a ser
  «por aceitar», com o código de saída 4 e o cartão de espera.
- O `Aceite` confere a raiz, que não diz ter mais blocos do que o ficheiro e
  que a sessão pode ir num URL; senão não se envia nada e não se diz
  «enviado». O «já tenho tudo» legítimo continua sem prova (enviar-3, acima).
- O `detalhe` das recusas deixou de viajar (levava caminhos locais); fica nas
  métricas de quem recusa, e a falha de gravar uma aceitação dá um evento local.
- Aceitar um aparelho na janela só tira o pedido depois de gravado.
- Os nomes que chegam da rede vão para a janela limpos e com limite.
- No máximo 32 pedidos de aceitação à espera na janela.
- Um registo antigo legível por todos fica `0600` ao ler.
- README e COMO_CORRER deixaram de prometer demais (o nome e o tamanho da
  oferta veem-se antes de aceitar; o aviso de mudança só com o mesmo nome).
- Testes: estado HTTP de cada código, 401 antigo, `Aceite` inválido, e na ponte
  o teto, a aceitação que não grava, as pendências e os nomes.

Ficou por fazer: o trabalho de abrir e validar a oferta de um aparelho por
aceitar acontece antes da recusa (é preciso para mostrar o ficheiro no
cartão); o teto na janela limita a memória, não esse trabalho. Junta-se à
limitação por endereço, nas arrumações.
