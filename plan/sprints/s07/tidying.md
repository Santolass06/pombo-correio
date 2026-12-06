---
status: fechado
---

# Arrumações (desenho, 2026-12-03, ramo `arrumacoes`)

Parte do [S7](CONTEXT.md).

#### Arrumações (desenho, 2026-12-03, ramo `arrumacoes`)

Os achados pequenos da auditoria (lista acima), mais o que ficou por fazer na
aceitação: o limite por endereço.

**Limite por endereço.** Um pedido de quem não foi aceite custa trabalho a quem
recebe antes da recusa — conferir a assinatura, abrir o envelope, decifrar e
validar o manifesto (para o cartão mostrar o ficheiro) — e um cartão na janela.
O teto de 32 cartões limita a memória, não esse trabalho; um convite de um
estranho e uma troca de quem não é membro são iguais.

- Um balde por endereço de quem liga (no IPv6, pelo /64: mudar de endereço
  dentro da mesma rede é de graça): **10 pedidos, repostos a 1 a cada 6 s**.
- Gasta um o pedido que acaba **sem trabalho aceite**: na oferta, as recusas
  antes de reservar (assinatura, envelope, manifesto, por aceitar, revogado);
  um convite, sempre (quem convida ainda não é ninguém para este aparelho);
  uma troca que não troca (204) ou recusada. Uma oferta de um aceite, e uma
  troca entre membros, não gastam.
- Balde vazio: recusa `cheio` (503) **à entrada, antes de qualquer cifra**.
  *(Antes da cifra, mas não antes do corpo nem de uma rajada concorrente;
  passa a reservar à entrada na revisão de `arrumacoes`.)* Não
  há código novo: uma app de antes já entende `cheio`, e o texto passa a dizer
  «ocupado — tenta daqui a pouco».
- *O que cada lado observa.* Quem envia: «o destino está ocupado», como com
  transferências a mais; tenta outra vez mais tarde e passa. Quem recebe: nada
  — nenhum cartão nem evento além dos que o balde deixou. O preço: um aparelho
  aceite atrás do mesmo endereço que o atacante (NAT de convidados) também
  leva `cheio` enquanto o balde estiver vazio.
- *Se a ligação morrer a meio:* o balde já cobrou, ou não; nenhum dos lados
  guarda mais nada, e quem envia conclui «falhou», como antes.
- Memória: no máximo 1024 endereços; cheio, esquecem-se primeiro os baldes já
  cheios (não guardam nada), depois o mais antigo. Relógio monótono.

**Os outros:**
- *descoberta-3, infra-docs-6:* a `rede` deixa de escrever no terminal (a busca
  por nome imprimia «À procura de…»); o terminal di-lo ele. Um teste falha se
  voltar um `println!`.
- *descoberta-16:* o nome do aparelho corta-se a 63 bytes (sem partir
  carácteres) na origem e no anúncio: a biblioteca do mDNS entra em pânico com
  64 ou mais, e o aparelho deixava de ser descoberto sem aviso.
- *enviar-8, descoberta-13, infra-docs-5:* uma só porta, `PORTA_PADRAO`, no
  terminal e na app. Os guiões de ensaio ficam com as suas (testam a porta,
  não a definem).
- *enviar-7:* a barra do terminal fecha-se também quando a transferência falha
  ou é cancelada, e sai do mapa.
- *android-4:* sai o FileProvider do modelo do Tauri (todo o armazenamento
  externo e a cache, sem uso). Um teste impede que volte com pastas inteiras.
- *descoberta-11:* métricas com a pasta `0700` e o ficheiro `0600` (também um
  de antes), e rotação a 5 MiB (fica um anterior). Os nomes e endereços
  continuam: são do dono, e é para isso que servem.
- *descoberta-14, enviar-9:* o nome no macOS já vinha do `scutil` (`rede::nome`,
  partilhado pelo terminal e pela app); os caminhos do macOS já estão no
  COMO_CORRER.
- *receber-7:* qualquer coisa com o nome final (também uma ligação simbólica
  quebrada) é nome tomado: passa ao seguinte, em vez de falhar para sempre.
- *receber-8:* publica-se por ligação física (atómica, sem marcador vazio);
  onde não as há (Android, FAT), como antes. Depois, sincroniza-se a pasta.
- O recetor com a lista antiga em memória (inscrição, «Por fazer») ficou
  resolvido na revisão do painel (P1).

**Como ficou (2026-12-03, ramo `arrumacoes`).** Tudo o que está acima, com
testes: o contrato da `rede` sem escrita no terminal, o nome cortado, a barra
largada, o modelo do Android sem pastas inteiras, as permissões e a rotação
das métricas, a ligação quebrada no nome final, e o limite por endereço
(unitário e de ponta a ponta: dez recusas, a 11.ª leva `cheio` sem chegar à
janela, e as ofertas aceites não gastam).
- *De passagem, o `conduzir.py` deixou de falhar ao acaso* (cerca de 1 em 5).
  Três causas: o `tauri-driver` reaproveita a ligação ao `WebKitWebDriver` e,
  se este a fechou, o pedido cai ao ser enviado (repete-se: não chegou à
  app); a sessão pedida antes de o `WebKitWebDriver` estar à escuta (espera-se
  pela porta dele); e o `escrever("Grupo 1")` apanhava o campo «Grupo 1x»
  (rótulo exato). Os cliques e a escrita passaram a ir pelo DOM. 12 em 12.
- *Onde está provado:* Linux, numa só máquina, em loopback. A publicação por
  ligação física e o caminho sem ela (Android, FAT) só se ensaiaram no
  primeiro; o Windows (onde a métrica não tem modo Unix) fica para a
  integração contínua do fim do sprint. O clippy para Android arm64 passa.
