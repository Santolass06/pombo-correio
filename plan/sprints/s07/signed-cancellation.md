---
status: fechado
---

# Cancelamento assinado (desenho, 2026-12-02, ramo `cancelamento-assinado`)

Parte do [S7](CONTEXT.md).

#### Cancelamento assinado (desenho, 2026-12-02, ramo `cancelamento-assinado`)

*Hoje.* `POST /cancelar/{id}?sessao=…` para quem conhecer o identificador e a
sessão; ambos passam em claro (nos URL e na assinatura da oferta, de onde a
sessão sai). Sem sessão, vale para tudo o que tenha o identificador. Qualquer
um na rede que veja o tráfego pode parar uma transferência alheia.

*Agora.* O aviso leva no corpo uma assinatura Ed25519 de quem cancela, com a
chave da sua identidade, sobre `"pombo-cancelar-v1\0" ‖ lado ‖ id ‖ 0 ‖ sessão`
(`lado`: quem cancela, quem envia ou quem recebe). A sessão passa a ser
obrigatória. Cada lado já sabe quem é o outro: quem recebe tem a identidade de
quem envia (vem na oferta, assinada); quem envia tem a do destino (é para ela
que cifrou). O registo dos canceláveis guarda essa identidade com cada
transferência e confere o aviso contra ela, e só contra ela.

*Caminho feliz.* Quem cancela para do seu lado, assina e avisa; o outro lado
confere, para, e mostra «cancelado» (como hoje).

*Falhas:*
- aviso sem assinatura, estragado, ou assinado por outro aparelho (quem viu o
  identificador e a sessão no tráfego): 403 `assinatura_invalida`, e nada para;
- aviso repetido por quem o apanhou: só vale para essa mesma transferência, que
  já parou — a sessão nasce da assinatura de cada oferta e não se repete;
- aviso para uma transferência que já acabou, ou que não existe: 200 e nada
  muda (como hoje);
- aviso de uma versão anterior, sem assinatura: recusado; o outro lado só vê a
  ligação cortada («caiu» em vez de «cancelado»). A reinstalação do fim do S7
  acaba com essa mistura.

*O que cada lado observa:* quem cancela, «cancelado» logo; o outro, «cancelado»
se o aviso chegar e conferir, senão a ligação cortada, como numa falha de rede.

*Pré-mortem:* se a ligação morrer a meio do aviso, quem cancelou já parou; o
outro conclui «caiu» pelo corte do fluxo ou pelo prazo, como hoje. Assinar não
muda isto: só tira a terceiros o poder de cancelar.

*Fica de fora:* o aviso de quem recebe a um emissor que ainda não tem a
transferência inscrita (corrida já conhecida, antes deste ramo); o TLS (S8).

**Como ficou.** `protocolo::{Lado, Cancelamento, assinar_cancelamento}`; o
registo dos canceláveis guarda o outro lado de cada transferência (quem recebe:
a identidade da oferta; quem envia: a do `Evento::Destino`) e confere o aviso
contra ela. O endpoint responde 403 a um aviso que não confere e 200 quando já
não há nada a parar; a sessão é obrigatória. Testes: o aviso só confere para o
mesmo aparelho, transferência, sessão e sentido; a oferta pendente não fecha
sem assinatura, com a de um intruso, nem com a do sentido contrário; um envio
não para com o aviso de um intruso; e os cancelamentos verdadeiros, nos dois
sentidos, continuam a chegar como «cancelado». Verificado em loopback.

**Revisão de `cancelamento-assinado` (2026-12-03), corrigida no ramo `raiz`.**
- *C1:* o botão de quem recebe numa oferta ainda sem blocos só fechava o cartão
  no prazo (60 s). A oferta pendente passa a ver o sinal em fatias de 100 ms:
  o cartão fecha logo e sai o aviso assinado para quem envia (antes só saía
  quando chegava o `PUT`). A oferta fica marcada até ao prazo; se o aviso se
  perder (a corrida conhecida: quem envia ainda não inscreveu o envio), o
  `PUT` que vier leva 409, que quem envia lê como «cancelado». Sai do registo
  dos canceláveis, para um aviso tardio não dar um segundo «cancelado». *Se a
  ligação morrer agora:* quem recebe já mostrou «cancelado»; quem envia vê-o
  pelo aviso ou pelo 409, e se nenhum chegar, a falha de rede de sempre.
  Teste `o_botao_numa_oferta_pendente_fecha_logo` (fecha logo, 409 depois, um
  só evento); `cancelar_reflete_nos_dois_lados_pelo_canal` continua a provar
  o aviso.
- *C2:* `PublicIdentity::verify` passa a estrita (`verify_strict`). Corrige o
  aviso de cancelamento e a assinatura da oferta, que passam ambos por ela.
  Teste `so_vale_a_verificacao_estrita` na identidade.
- *C3:* não se confirmou. A mutação foi corrida contra um teste filtrado; a
  suite apanha-a em `enviar_e_receber_o_mesmo_conteudo_cancelam_se_a_parte`,
  que tem envio e receção do mesmo conteúdo com sessões diferentes. Fica um
  comentário no teste.
- *L8:* um `familia.json` que se lê mas tem atos que não valem dá um problema:
  segue-se o resto, sem escrever por cima (apagava, por exemplo, uma revogação).
- *L9 e L10:* o nome deixa de decidir quem pode o quê. Ao assinar, corta-se a
  120 caracteres; ao ler, um nome maior corta-se para mostrar e o ato vale. Um
  rótulo longo revoga-se, uma revogação antiga com nome longo continua a valer,
  e um administrador nomeado com nome longo não deixa atos órfãos. Teste
  `o_nome_corta_se_mas_nunca_decide_quem_pode`.
- *L11:* a janela não mostra o problema do `familia.json`; o comentário que
  prometia um registo foi corrigido, e o ecrã fica para o painel.
- *L7* e o residual de *L1* continuam para o ramo da inscrição.
