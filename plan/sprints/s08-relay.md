---
status: planeado
---

# S8 — Relay: funcionar sem Tailscale

### S8 — Relay: funcionar sem Tailscale

O relay entrega quando o destino está desligado ou noutra rede, distribui a
lista de membros (cada contacto renova-a, ver S7) e serve de sinalização aos
sprints S13 e S14. Num ramo próprio,
com o `main` sempre verde. Só membros depositam e levantam.

**Condições para dispensar o Tailscale:** domínio (ou DDNS), certificado TLS,
porta aberta numa ligação sem CGNAT (ou servidor alugado) e um aparelho sempre
ligado. As notificações de Android e iOS passam obrigatoriamente pelos serviços
da Google e da Apple, que não veem conteúdo.

#### O que o relay é — e o que não pode ser

**Não pode ser um `receber::servir`.** O recetor de hoje abre o envelope com a
sua identidade e verifica cada bloco contra o manifesto; o relay não é o
destinatário, não tem chave, e não pode ter. O relay é mais burro de propósito:
guarda **bytes opacos** com um identificador, e devolve-os. Não sabe o nome do
ficheiro (vai no manifesto selado), não sabe o tamanho em claro, não distingue um
vídeo de um PDF. Comprometê-lo não expõe ficheiro nenhum — é a razão de existir
deste desenho, e é ele que está exposto à internet.

Quem verifica continua a ser quem recebe: `open_chunk` + `verify_chunk` contra o
manifesto, exatamente como na LAN. **A garantia byte-exata não muda de dono.**

#### O identificador no relay não é a raiz de Merkle

Na LAN o identificador é a raiz de Merkle, e é bom que seja: duas tentativas do
mesmo ficheiro reencontram o trabalho a meio. No relay seria um erro por duas
razões:

1. **Confirmação de conteúdo.** Quem desconfie de que passou por ali um ficheiro
   concreto calcula-lhe a raiz e pergunta. Num relay exposto à internet, isso
   deita fora metade do que o ciframento comprou.
2. **Colisão entre pessoas.** Dois envios do mesmo ficheiro para destinatários
   diferentes partilhariam depósito.

Logo: **identificador aleatório de 128 bits**, gerado pelo relay. É também o que
vai no link sem instalação, e é por ser imprevisível que o link se aguenta.

#### Retoma: blocos de um lado, bytes do outro

A subida para o relay retoma como hoje (`?de=N`, em blocos) porque quem envia
conhece o manifesto. A descida retoma por `Range` **em bytes**, porque o relay
não sabe o que é um bloco. Quem recebe converte: o bloco *k* começa no byte
`k * (chunk_size + SEAL_OVERHEAD)` — todos os blocos selados têm tamanho fixo
menos o último. É esta conta que mantém o relay ignorante.

#### Peças, por ordem de dependência

- [ ] **R1 — depósito opaco.** `relay/` em axum: `POST /deposito` (devolve o id),
      `PUT /deposito/{id}?de=N` (subir, retomável), `GET /deposito/{id}`
      (cabeçalho: oferta selada e bytes já lá), `GET /deposito/{id}/blocos` com
      `Range` (descer, retomável), TTL com limpeza. Testável em loopback.
- [ ] **R2 — caixa autenticada.** O registo é a lista de membros do S7.
      `GET /caixa` assinada com Ed25519 e um instante, para o relay saber que é
      mesmo o dono a perguntar o que tem à espera. Sem isto, qualquer um lista a
      caixa alheia — não lê nada, mas fica a saber quanto e quando, e pode gastar
      a largura de banda de casa.
- [ ] **R3 — o cliente desce a escada.** Direto → relay, e ao abrir a app
      pergunta pela caixa. É aqui que o "o destino não está disponível" deixa de
      ser um beco.
- [ ] **R4 — dois nós ativo-ativo.** Cliente corre ambos em paralelo e fica com o
      primeiro. Blobs não replicam; só a lista de membros, pela versão.
- [ ] **R6 — push.** FCM no Android, Web Push no iOS. Precisa de contas e chaves
      de serviço — decisão do utilizador, não técnica.
- [ ] Binários musl para amd64 e arm64.

**Depende de decisões que ainda não estão tomadas:** como expor os servidores à
internet (domínio, IP público ou CGNAT). Enquanto não estiverem, R1–R4 fazem-se e
validam-se em loopback e na LAN; a ponta pela internet fica marcada como não
provada.
