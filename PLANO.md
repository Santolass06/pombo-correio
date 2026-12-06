# Pombo-Correio

O canivete suíço da família: partilhar ficheiros sem perder qualidade e ajudar à
distância quem precisa (encontrar o telemóvel, comandos remotos, ver o ecrã),
sem entregar conteúdo a serviços de terceiros.

---

## Contexto

As plataformas a servir são Android, iOS, iPadOS, macOS, Windows e Linux
(x86-64 e ARM64). O Quick Share depende de Bluetooth, que nem todos os
computadores têm, e não há uma forma única de enviar um ficheiro entre todas. As
alternativas de consumo recomprimem fotos e vídeos, o que é inaceitável.

O alojamento é em servidores próprios e modestos, x86-64 ou ARM64, ambos com
aceleração criptográfica por hardware.

### Requisitos

- Todas as plataformas acima, incluindo Linux ARM64.
- Pensada para uma **pessoa comum**, com um **modo fácil e de acessibilidade**
  em que quem não tem conhecimentos técnicos a consegue usar.
- Transferência **byte-exata**. Sem transcodificação, nunca.
- Vários caminhos independentes, com degradação automática.
- **Funcionar normalmente sem Tailscale**, na rede local e fora dela.
- O esforço fica nos dispositivos que transferem, não nos servidores.
- **Dois modos de confiança:** na rede local, cada aparelho aceita quem quer,
  sem administrador; numa família, administradores inscrevem e revogam à
  distância, e um aparelho comprometido revogado deixa de ser aceite por todos.
- **Convidados sem a app** enviam e recebem ficheiros por link ou QR, da forma
  mais privada possível para o dono.
- Ferramentas de apoio à família: encontrar o telemóvel, comandos remotos, ver o
  ecrã e falar.
- Nenhuma plataforma fica para trás (ver «Decisões fechadas»).

### Decisões fechadas

| Questão | Decisão |
|---|---|
| Conta Apple Developer | **Não**. O iOS continua plataforma-alvo, pela app web. |
| Stack | Rust + Tauri v2 + interface web. Ver justificação abaixo. |
| Exposição | Relay em servidor próprio, acessível pela internet (domínio e TLS). Tailscale só como ferramenta de administração. |
| Plataformas | Uma funcionalidade só fecha em **todas** as plataformas-alvo, ou com a impossibilidade escrita para cada uma. |
| Pertença | Duas camadas (S7): aceitação local entre aparelhos, e família com inscrição e revogação por administradores. Sem receber de quem não foi aceite nem é membro. |
| Trabalho descartado | As ideias aproveitam-se; o código refaz-se de raiz. |
| Onde se implementa | Máquina local, com os aparelhos de teste ao alcance. O ambiente web só planeia e revê. |
| Segredos | **Nenhum no repositório, que é público:** chaves de raiz e de administração, chave de assinatura Android, chaves de notificações. |

---

## Workflow

O guia operacional condensado — o que seguir a cada sessão — está em
**CLAUDE.md** (carregado automaticamente). Esta secção guarda a versão completa,
com a fundamentação e o histórico.

1. Trabalho dividido em **sprints**. Cada sprint acaba em algo que corre e se
   testa — não em código a meio.
2. **Commits por unidade coerente**, não só no fim do sprint. Um sprint são
   dias; um único commit gigante torna o `git bisect` inútil.
3. Fim de sprint: testes verdes, este documento atualizado, e uma **tag**
   `sprint-N` a marcar a fronteira. **Ramos e integração contínua (decidido a
   2026-12-01):** cada funcionalidade no seu ramo, junta à `main` à medida que
   fica pronta, depois de testada localmente o melhor possível. A integração
   contínua corre só no fim do sprint, a pedido, e passa antes da tag: custa tempo
   e tem limites. Consequência aceite: um erro que só apareça noutro sistema
   descobre-se no fim do sprint. Os alertas de dependências revêm-se na sessão de
   detalhe de cada sprint e atualizam-se num ramo; o Dependabot só avisa, não abre
   pedidos de alteração.
4. Este ficheiro é a **única** fonte de verdade do plano. Atualizado à medida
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
   estado ou timing.** Escreve-se aqui, por extenso e com trechos de código se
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

---

## Arquitetura

Descreve o alvo: o relay, os links e a pertença ainda não existem. O que a versão
atual faz está no `README.md`.

### Um só formato de fio

A simplificação central, e a que mais trabalho poupa: **os transportes não
diferem no protocolo, só na forma de alcançar o outro lado.**

Tudo é HTTP simples, e os browsers falam-no nativamente — o que o caminho sem
instalação exige de qualquer maneira.

Há duas metades, e ambas são precisas:

- **Subir** — quem envia empurra num `PUT` único com o corpo em fluxo. Retoma
  com `?de=N`. É o que liga dispositivo a dispositivo, e também dispositivo ao
  relay. Feito em S3.
- **Descer** — quem recebe puxa com um `GET` e `Range`. Só é preciso do relay
  para quem recebe. Entra no S8.

| Caminho | Como se alcança o outro lado | Passa pelo servidor? |
|---|---|---|
| **LAN** | Descoberta mDNS → IP local | Não |
| **Tailscale** | IP 100.x | Não |
| **Relay** | URL do nó de casa, conteúdo cifrado, com TTL | Sim, cifrado |
| **Link sem instalação** | URL curto enviado por WhatsApp/SMS | Sim, cifrado |

O Tailscale sai praticamente de graça: entrega endereços IP realmente
encaminháveis, por isso é o caminho da LAN sem alterar uma linha.

QUIC fica de fora até haver medição que o justifique. Traria multiplexação e
melhor comportamento em ligações com perdas, mas custa um segundo formato de
fio e não é falado por browsers. O LocalSend usa HTTP simples e chega-lhe.

**Os blocos são a unidade de verificação e retoma, não de pedidos.** Um pedido
HTTP por bloco seria o desenho ingénuo e mataria o débito pela internet: a 1 MiB
por bloco e gigabit são ~125 pedidos por segundo, e com 30 ms de latência
sequencialmente não passa de ~33 Mbps. Em vez disso é **um pedido só, com o
corpo em fluxo**, deixando o TCP encher o tubo; os blocos vão sendo verificados
à medida que passam. Retomar é recomeçar na fronteira do primeiro bloco por
verificar.

### Onde está mesmo o gargalo

Por ordem, do mais apertado ao mais folgado:

1. **Upload do servidor** nos caminhos pela internet (~50–500 Mbps).
2. **Disco.** Numa placa ARM, um cartão microSD faz ~50–100 MB/s e é o teto real; um
   NVMe pelo HAT PCIe passa dos 800 MB/s.
3. **LAN gigabit** — 125 MB/s.
4. **Cifra e hash** — BLAKE3 e ChaCha20 andam nos 500+ MB/s, 4 a 40× acima do
   fio. Nunca é o gargalo.

A RAM não entra na lista: o que sobra vai para page cache do Linux, que é
melhor uso do que bufferizar em espaço de utilizador. Encher memória com
ficheiros inteiros só tiraria cache ao sistema e serializaria ler → cifrar →
enviar, em vez de os sobrepor.

Nota sobre a escolha da cifra: com aceleração por hardware o AES-GCM bate o
ChaCha20 nos servidores, mas ambos estão muito acima do débito da
rede, por isso é indiferente. O desempate é o iOS — em WASM não há acesso às
instruções AES, e aí o ChaCha20 ganha com folga. Daí XChaCha20-Poly1305.

### Modelo de segurança

- Por dispositivo: um par **Ed25519** (assinar) e um par **X25519** (cifrar).
  Separados de propósito — reutilizar a mesma chave para assinatura e acordo de
  chaves é possível mas frágil, e a conversão Ed25519→X25519 abre um flanco
  desnecessário quando gerar dois pares custa microssegundos.
- Pertença em duas camadas: aceitação local e lista assinada pelos
  administradores (ver «S7 — Pertença e administração»).
- Chave aleatória por transferência, embrulhada para a chave pública de cada
  destinatário. **O relay só vê texto cifrado.** Isto importa precisamente
  porque o relay está exposto à internet: comprometê-lo não expõe ficheiro
  nenhum.
- Link sem instalação: `https://casa.exemplo/d/<id>#<chave>`. O fragmento `#`
  nunca é enviado ao servidor pelos browsers, por isso o modelo aguenta-se mesmo
  com o destinatário num browser. PIN opcional à parte.

### Alta disponibilidade sem replicar ficheiros

Os ficheiros em trânsito são **efémeros e reenviáveis**. Construir replicação de
blobs entre duas máquinas fracas seria pagar caro por nada.

- Os dois nós correm o mesmo binário, ativo-ativo, diferindo só na configuração.
- O cliente conhece ambos os endpoints e corre-os em paralelo, ficando com o que
  responder primeiro.
- **Blobs não são replicados.** O remetente carrega para o nó que estiver de pé;
  se esse cair a meio, reenvia para o outro.
- Só o registo de dispositivos é replicado — é pequeno e muda pouco.

### Porquê Rust + Tauri v2

A escolha de PWA para iOS decidiu tudo. Como a interface web **tem de existir de
qualquer forma** para o iPhone, a opção certa é a framework que reutiliza essa
mesma interface no desktop e no Android. O Flutter obrigaria a manter duas
interfaces para o mesmo produto.

```
core/     Rust. Protocolo, identidade, cifra, blocos. Compila nativo; wasm32 previsto (S9).
rede/     Rust. Descoberta, envio e receção; comunica por Evento.
cli/      O programa `pombo`.
ui/       TypeScript + Svelte. UMA interface, quatro consumidores:
          Tauri desktop · Tauri Android · PWA iOS (S9) · página de download.
          O invólucro Tauri v2 está em ui/src-tauri/.
relay/    Por criar (S8). Rust (axum + tokio), binários musl amd64 e arm64.
```

O `core/` compilado para WASM faz o iPhone correr exatamente a mesma lógica de
cifra e blocos que o Linux.

### Restrições descobertas na investigação

1. **Os bytes nunca atravessam o IPC do Tauri.** O IPC serializa tudo para
   string JSON e colapsa com payloads grandes. O Rust é dono do ficheiro do
   princípio ao fim; a WebView recebe apenas eventos de progresso. Regra
   arquitetural, não otimização.
2. **O Safari no iOS transcodifica HEIC→JPEG** quando o ficheiro vem da
   Biblioteca de Fotos via `<input type="file">`. Colide de frente com o
   requisito de não perder qualidade. Mitigação: encaminhar para a app
   **Ficheiros**, e não incluir `image/heic` no `accept`. Correção verdadeira só
   com app nativa.
3. **Android precisa de plugins**: `tauri-plugin-android-fs` (SAF e URIs
   `content://`) e `tauri-plugin-background-service` (foreground service).
4. **PWAs no ecrã principal funcionam na UE.** A Apple anunciou que as ia
   remover no iOS 17.4 e reverteu duas semanas depois, em março de 2024.

### O que ficou deliberadamente de fora

- **Bluetooth como transporte.** O iOS não expõe transferência de ficheiros
  arbitrários a apps de terceiros nem tem Web Bluetooth, e onde funciona dá
  ~1–2 Mbit/s. A LAN já cobre "estamos os dois em casa". A partilha rápida dos
  telemóveis só usa Bluetooth para *descobrir* e passa os bytes por Wi-Fi Direct
  (e foi nessa passagem que lhe acharam falhas). O Bluetooth para *encontrar e
  emparelhar* fica em «Ideias por implementar» («Perto de mim»).
- **BitTorrent.** O seu valor é *muitos seeders para um ficheiro popular*; em
  casa a fonte é sempre uma. As partes úteis — blocos, retoma, integridade,
  ligações múltiplas — estão dentro do protocolo via Merkle BLAKE3, sem arrastar
  `libtorrent`.
- **Furo de NAT / WebRTC.** Era o degrau mais caro do plano original e é apenas
  uma *otimização* sobre o relay: poupa largura de banda de casa quando os dois
  lados estão fora. Adiado até o relay doer. `ponytail: relay gasta o upload de
  casa duas vezes quando ambos estão remotos; WebRTC se isso incomodar.`
- **QUIC.** Ver acima.

---

## Ideias por implementar

Não são sprints. São direções discutidas e consideradas fazíveis, guardadas
para não se perderem — com as armadilhas já marcadas, para a ideia não voltar
mais bonita do que é.

### Perto de mim: encontrar e emparelhar por Bluetooth (proposto a 2026-12-02)

Como a partilha rápida dos telemóveis (Quick Share, AirDrop): ver quem está ao
pé, mesmo sem rede em comum, e enviar com um toque. O Bluetooth só **encontra e
emparelha**; os bytes vão pelos caminhos que já existem: a rede local se houver,
senão o relay, como um **link de uso único** (o do S9) entregue por Bluetooth em
vez de por mensagem. Assim não se herda a passagem para Wi-Fi Direct, onde
apareceram as falhas do Quick Share (CVE-2024-38271).

O que se aproveita do Quick Share e do Samsung Quick Share:

- **Visibilidade por níveis:** os aparelhos da família veem-se sempre; para os
  outros, «visível para todos durante 10 minutos», que volta sozinho ao
  anterior.
- **Entre os próprios aparelhos não se pergunta:** na família, recebe-se sem
  pergunta (já é assim no S7).
- **QR para quem não pode usar Bluetooth:** o Quick Share envia para iPhone por QR
  com o ficheiro cifrado na nuvem até 24 h. Aqui, o QR do S9 pelo relay.
- **Link com prazo e limites** (o da Samsung dura 2 dias): já está no S9.
- Não se aproveita: a ligação ao AirDrop (protocolo fechado da Apple) nem a
  «partilha privada» da Samsung, que ela própria está a retirar.

Por plataforma (a confirmar com ensaio, como tudo em «Limites por plataforma»):

| | Anunciar | Procurar |
|---|---|---|
| Android | sim (permissões de Bluetooth do Android 12+) | sim |
| Linux | sim, BlueZ (crate `bluer`) | sim |
| macOS | sim em primeiro plano; em segundo plano o anúncio só é legível por aparelhos Apple | sim |
| Windows | API de anúncio existe; dados próprios por confirmar | sim |
| iPhone (app web) | **não**: o Safari não tem Web Bluetooth | **não**: usa o QR |

Riscos: anúncios por Bluetooth deixam seguir um aparelho de perto (por isso
identificadores que mudam e só no modo visível); emparelhar à distância de um
quarto não prova quem é (mostra-se o número, como no S7). Depende do S9 (link de
uso único) e da camada local do S7. Entra **logo a seguir ao S9**, como S9b
(decidido a 2026-12-02): reaproveita quase todo o link.

### Relay como capacidade, não como dispositivo

Hoje o relay são servidores fixos. A generalização certa: **qualquer
nó estável e alcançável anuncia a capacidade de relay**, e a rede escolhe quem
está de pé. Os servidores sempre ligados são só os que mais provavelmente qualificam. Encaixa no
desenho ativo-ativo que o S8 já tem — é a forma certa de o desenhar, não uma
funcionalidade à parte.

- **Ranquear por adequação**, não aceitar qualquer voluntário: tempo de
  atividade, alcançabilidade, e *não estar a bateria*.
- **Telemóvel-como-relay é permitido em último recurso, mas não se desenha a UX
  à volta dele.** Falha exatamente no cenário que o motiva — "sem energia em
  casa, dou host no Android" é o telemóvel a bateria, em dados móveis atrás de
  CGNAT, com o SO a matar processos em segundo plano. No iOS nem servidor pode
  correr. É o pior nó possível precisamente quando lhe pegarias.

### Mandar remotamente um dispositivo de confiança começar a dar host

Anda em cima do canal de notificações autenticado que o S8 precisa de ter, por
isso não é grátis mas está no caminho. **Inegociável: o comando tem de ser
assinado por um dispositivo de confiança.** Abrir serviços por ordem remota é
uma superfície de ataque apetitosa; a assinatura Ed25519 que já temos resolve.
É o S13.

### Suporte remoto: ver o ecrã + voz

Caso de uso concreto e valioso: **ver o ecrã de outra pessoa e falar com ela para
a ajudar**. É um segundo produto, mas reutiliza a base de identidade,
emparelhamento e descoberta (`core/` e parte do `rede/`) — só a camada de
transporte é que muda.

- **Precisa de WebRTC** (o mesmo que adiámos no furo de NAT — passa a ter dois
  motivos para existir) e de plugins nativos de captura de ecrã no Android.
- **A voz é quase de borla** depois de haver vídeo: é mais uma faixa na mesma
  ligação. O instinto de juntar voice chat está certo.
- **Vários a assistir funciona para números pequenos.** Um emissor para N
  participantes são N ligações diretas; para poucos chega. Só dezenas de
  espetadores exigiriam um servidor a redistribuir, que uma máquina modesta não
aguentaria — mas não é o caso.
- **O muro é o iPhone.** Uma PWA no iOS **não captura o próprio ecrã** — o Safari
  deixa *ver* um ecrã partilhado, não *partilhar* o dele. Ajudar com o Windows
  ou o Android de alguém: fácil. Ajudar com o *iPhone* dele: exige app iOS
  nativa (99 €/ano). É o dispositivo onde mais se precisa de ajuda e o único que
  a PWA não alcança — e é isto, não a partilha de ficheiros, que justificaria a
  conta Apple.

### Controlo remoto — decisão separada, marcada de propósito

"Ajudar alguém" tende a virar *"clicar por ele"*, e isso é **controlo remoto**,
não partilha de ecrã. Salto enorme de complexidade e de superfície de segurança,
e proibido pela raiz no iOS. Ver+voz resolve ~70% dos casos ("carrega no botão
azul em cima"); controlar resolve o resto mas é outro monstro. Fica marcado à
parte para não entrar disfarçado de screen sharing.

---

## TODO — ASAP

- [x] **Não listar o próprio dispositivo na descoberta.** Feito: `procurar`
  recebe a impressão digital própria (`impressao_curta`) e descarta o anúncio que
  coincide. Pela impressão, não pelo IP (múltiplo e mutável) nem pelo nome (que
  se repete entre aparelhos distintos).

## Diagnóstico

Registo de métricas em `<dados>/metricas/eventos.jsonl` (`rede/src/metricas.rs`),
uma linha JSON por acontecimento. Existe porque validar entre dispositivos é
difícil: quem desenvolve não vê os outros aparelhos. A peça central é o
**tempo por fase** da receção — `rede_ms`, `decifra_ms`, `verifica_ms`,
`disco_ms` — que aponta o gargalo sem adivinhação. Ver `COMO_CORRER.md`.

Foi criado precisamente para o problema em aberto abaixo.

## Resolvido

- **Velocidade a 2 MB/s entre duas máquinas Linux.** Era o tráfego a passar pelo
  relay do Tailscale em vez da rede local. Cada dispositivo anuncia por mDNS o IP
  da LAN (`192.168.x`) **e** o do Tailscale (`100.x`), e `escolher_ip` ordenava
  por texto — `"100..."` vem antes de `"192..."`, por isso escolhia sempre o
  Tailscale. Estando ambos na mesma rede, o tráfego saía e voltava pelo DERP do
  Tailscale (~2 MB/s) em vez dos ~100 MB/s da LAN. A pista decisiva foi ser
  **igual nos dois sentidos**: disco ou CPU seriam assimétricos, a rede não.
  Corrigido em `preferencia`: a gama CGNAT do Tailscale fica abaixo de qualquer
  outro IPv4, mas continua a ser usada quando é o único caminho.

## Notas de comportamento

- **Cancelar reflete-se nos dois lados, por um canal à parte.** O aviso de
  cancelamento não pode viajar pela ligação da transferência — é essa que está a
  ser cortada, e o aviso morreria com ela (foi o bug relatado). Cada dispositivo
  corre um servidor, por isso quem cancela abre uma ligação **nova** ao outro
  (`POST /cancelar/{id}`) para lho dizer. Quem envia anuncia a sua porta de
  servidor na oferta (`porta_resposta`), para quem recebe o saber avisar; o CLI a
  enviar não tem servidor e manda porta 0 (não é avisado — mas o Ctrl+C basta).
  O 409 fica como reforço para o caso de a resposta ainda chegar. Provado por
  `cancelar_reflete_nos_dois_lados_pelo_canal`, com dois servidores reais.

---

## Rumo (decidido a 2026-11-30)

Por esta ordem, sem saltar: cada fase fecha antes da seguinte, e no fim de cada
uma há revisão do diff por um agente.

### Fase A — Corrigir os defeitos confirmados (reabre S3 e S5)

**Feita a 2026-11-30, em loopback** (D1 a D13). Falta a revisão do diff e, na
Fase D, prová-la entre máquinas.

D1 a D12 (tabela em «Verificação de 2026-11-30»), um de cada vez, com desenho
escrito antes nos que têm duas pontas ou timing (regra 8). Inclui um campo de
versão do protocolo na `Oferta`.

**Fecha quando:** nenhum teste de `falhas.rs` está em `ignore`, o D12 tem teste
e o clippy dá zero. Fica «corrigido em loopback».

#### Desenho da Fase A (escrito antes do código)

**Estado de uma receção, por identificador** (num só mapa, trinco síncrono nunca
detido através de um `await`): *a verificar* → *oferta pendente* (com uma
**sessão** própria de cada oferta) → *a receber* → fora do mapa.

**Oferta (`POST /transferencia`).**
1. Versão do protocolo diferente → recusa com «atualiza a app». `chunk_size`
   diferente de 1 MiB → manifesto recusado (senão o remetente dita a memória que
   o recetor gasta).
2. Já *a verificar* ou *a receber* → **423** «ocupado», sem eventos nem tocar no
   parcial. Uma oferta *pendente* é substituída: ganha a mais recente.
3. Verifica o parcial bloco a bloco contra o manifesto e **trunca no primeiro
   bloco incompleto ou errado** (D1, D2, D4).
4. Se estão todos (inclui o ficheiro vazio), publica já e responde
   `tenho = total` (D3, D7). Senão responde `tenho` e a sessão.

**Publicar.** Um de cada vez: sincroniza o parcial; escolhe `nome`, `nome (1)`,
…; se um candidato já tem o mesmo conteúdo, fica esse e apaga-se o parcial; senão
publica-se por ligação física (*hard link*: atómica, falha se o nome existir)
e sincroniza-se a pasta. Onde não há ligações físicas (o Android não as
permite, nem o FAT), cria-se em exclusivo e renomeia-se por cima (D5).

**Blocos (`PUT …/blocos?de=N&sessao=S`).** Sessão desconhecida ou outra receção
ativa → **423** sem eventos (D6). A receção corre numa tarefa própria, que não
morre com o pedido, e tem **uma só saída**: qualquer erro limpa o estado e emite
`Falhou`; cancelamento emite `Cancelado` (D9, D10). Sem bytes durante o prazo de
inatividade → falha (D11). Uma oferta pendente sem `PUT` expira com `Falhou`; um
cancelamento sobre uma pendente fecha-a logo.

**Quem detém a reserva é a tarefa que faz o trabalho**, não o pedido: a
verificação (bloqueante) e a receção correm em tarefas próprias que levam consigo
a reserva e a largam quando acabam. Se o pedido for largado a meio, ninguém começa
um segundo trabalho sobre o mesmo parcial.

Todos os prazos vêm de uma `Prazos` entregue a quem serve e a quem envia, para os
testes os encurtarem.

**Quem envia.** Prazo de ligação; prazo curto no `/identidade` (D8); prazo da
oferta proporcional ao tamanho (o recetor pode estar a verificar gigabytes); no
`PUT`, desiste se nenhum bloco sair durante o prazo de inatividade (maior que o
do recetor, para a resposta dele chegar primeiro) e, depois do último, espera um
prazo proporcional ao tamanho. O envio devolve o **desfecho**; o CLI sai com 1 na
falha e 2 no cancelamento (D12).

Num corte silencioso, a biblioteca HTTP desiste por si ao fim de 30 s sem a
rede confirmar nada, por isso quem envia pode acabar antes do seu prazo.

**O que cada lado observa:**

| Situação | Quem envia | Quem recebe |
|---|---|---|
| normal | oferta → progresso → enviado | oferta → progresso → recebido |
| já lá está tudo | oferta → enviado | oferta → recebido |
| ocupado (423) | erro «já está a ser recebido» | nada |
| corte, bloco errado, disco cheio | falhou | falhou, parcial guardado |
| emissor calado | (parado) | falhou ao fim do prazo |
| recetor calado | falhou ao fim do prazo | — |

**Pré-mortem.** *Se a ligação morre agora:* durante a verificação, ela acaba na
mesma, a reserva só então se larga (até lá, repetir dá 423) e fica uma oferta
pendente que a repetição substitui ou que expira; entre a resposta e o `PUT`, a pendente
expira; durante o `PUT`, os dois mostram falha e o parcial retoma; depois do
último bloco e antes da resposta, o recetor tem o ficheiro, o emissor mostra
falha, e repetir encontra o mesmo conteúdo sem o duplicar.

**Compatibilidade.** Muda o formato de fio (versão e sessão). Não fala com
nenhuma app anterior, e di-lo com uma mensagem em vez de falhar a meio.

### Fase B — Camada de testes

1. Falhas injetadas: juntar disco cheio e parcial de outro ficheiro.
2. Compatibilidade: ofertas, manifestos e identidades fixos no repositório,
   capturados no fim da Fase A.
3. Processos reais: `kill -9` em ciclo e comparação byte a byte.
4. Integração contínua: Linux, Windows, macOS, ARM64 e Android; wasm32 quando
   existir.
5. Propriedades no `core` (`proptest`, dependência só de desenvolvimento).
6. Mutação (`cargo-mutants`) no `core` e em `receber.rs`.
7. Interface com a ponte Tauri simulada: todo o cartão acaba num estado final.
8. Fuzz do que chega da rede.

**Fecha quando:** tudo corre com um comando e na integração contínua.

### Fase C — Inventário do material

Para cada aparelho: sistema, arquitetura, como se acede e o que se pode provar
nele. O inventário fica **fora do repositório**, que é público.

**Compilar para Android:** JDK 17, SDK e NDK.
**Chave de assinatura:** fora do repositório e com cópia noutro sítio. Ver
`COMO_CORRER.md`.

### Fase D — Validação entre dispositivos e sistemas

Matriz com o que já existe (enviar, receber, retomar, cortar a rede, descobrir),
em cada par possível, **só em aparelhos de teste**.

Os aparelhos em uso real ficam como estão **até ao fim do S7**: o tronco ainda
aceita ficheiros de qualquer aparelho da rede, e o APK publicado (compilado do
trabalho descartado) já pedia aceitação. Depois do S7 há **uma única**
reinstalação, já com a chave de release (um APK assinado com outra chave obriga
a desinstalar, e a identidade perde-se). **Antes disso, exportar os recebidos**
de cada aparelho: vivem na pasta privada da app e desinstalar apaga-os.

**Fecha quando:** cada célula está «validada» ou «impossível hoje, porquê». Só
então o S3, o S5 e o S6 voltam a ficar fechados. **Fechada a 2026-12-01**: ver
«Fecho do S3, S5 e S6».

**Por abrir:** nada; o que ficou por verificar está em «Fecho do S3, S5 e S6».

#### Resultados a 2026-11-30

| Par | Estado | Script |
|---|---|---|
| Linux ↔ Linux, LAN sem Tailscale | **validado** nos dois sentidos; de cá para lá com retoma, cortes de cada lado, parcial estragado, nomes, descoberta e envio pelo nome | `scripts/processos.sh --remoto` |
| Linux → Android 16 (Wi-Fi) | **validado**: 200 MiB, vazio, nomes, ecrã apagado, app morta a meio, Wi-Fi desligado a meio, retoma | `scripts/android.sh` |
| Android → Linux | **validado** um envio de 100 MB pelo seletor. Lento (0,46 MB/s), como um envio em bruto sem a app: é a ligação do aparelho, causa por apurar | à mão |
| Windows 11 (terminal) ↔ Linux, LAN | **validado** nos dois sentidos: descoberta, 600 MiB, nomes que o Windows recusa, vazio, nome repetido, cortes de cada lado, parcial estragado e retoma. O antivírus bloqueia o programa por assinar: foi preciso uma pasta excluída | `scripts/windows.sh` |
| Windows 11 (janela) ↔ Linux | **validado**: a janela desenha-se e é utilizável; recebe 300 MB, vazio e nomes repetidos; cancelar do lado de quem recebe, com parcial guardado e retoma idêntica (6 GiB) | à mão |
| Windows 11 (janela) → Android | **validado** um envio pequeno | à mão |
| macOS | compila e passa os testes na integração contínua; **por validar** no aparelho | — |
| iPhone | nada antes do S9 | — |

**D16 (corrigido e confirmado a 2026-11-30): o Android apagava a localização das
fotos e vídeos enviados.** Foto com coordenadas inventadas, escolhida no seletor da app (origem
`com.android.providers.media.documents`) no Android 16: chega com o mesmo tamanho,
14 bytes a zero e a latitude e longitude vazias. O resumo BLAKE3 é calculado sobre
o que o Android entrega, por isso a verificação passa. Fere o requisito de byte
exato. Os vídeos MP4 também eram alterados.

**Confirmado numa instalação de raiz** no tablet, com `scripts/android-envia.sh`
(foto JPEG e vídeo MP4 com coordenadas, pelo seletor e pela folha de partilha da
app «Ficheiros», a receber noutra máquina pela LAN):

- permissão **recusada**: os quatro chegam alterados e a app mostra o alerta;
- permissão **concedida**: os quatro chegam idênticos e sem alerta, em duas
  corridas seguidas.

A app só declara `ACCESS_MEDIA_LOCATION`, e não acesso à biblioteca
(`READ_MEDIA_IMAGES`/`VIDEO`). Ao permitir, o Android concede também, por si,
`READ_MEDIA_VISUAL_USER_SELECTED`.

Validado a 2026-12-01, com uma foto: «acesso limitado» e partilha a partir da
galeria do aparelho de teste. Por validar: um vídeo nessas duas condições; outras
galerias, que podem retirar a localização por iniciativa própria; Android
anterior ao 16.

**Desenho da correção do D16** (ensaiado no tablet a 2026-11-30). Basta ter a
permissão `ACCESS_MEDIA_LOCATION`: com ela, o mesmo endereço que o seletor
devolve já entrega o ficheiro original, foto ou vídeo; converter para o endereço
de média ou pedir `requireOriginal` não é preciso. A app não declara
acesso à biblioteca de fotos. A app pede-a ao arrancar; o diálogo do Android fala em «fotos e vídeos».
Sem ela o envio faz-se na mesma, com um **alerta visível** quando o ficheiro é
foto ou vídeo (decidido a 2026-11-30: avisar chega, não se recusa o envio).
*Pré-mortem:* a permissão muda a meio de um envio → o Android reinicia a app, o
envio falha e retoma-se.

Em aberto: a assinatura digital dos programas de Windows, para os antivírus não
os bloquearem; o envio a partir da janela do Windows para Linux.
A interface precisa de acabamento visual (S16).

### Auditoria de 2026-12-01

Cada achado confirma-se aqui antes de se corrigir. O relatório fica fora do
repositório. Depois das correções, a integração contínua passou nas
cinco plataformas e repetiu-se entre máquinas: no tablet Android 16,
`android.sh` e `android-envia.sh` completos; no Windows (terminal),
`windows.sh` nos dois sentidos. Nos emuladores a app foi instalada
com as permissões já concedidas (`adb install -g`): o arranque com recusa não se
ensaiou.

| Achado | Estado | Prova |
|---|---|---|
| Um parcial alterado entre a oferta e os blocos publica um ficheiro errado como sucesso | corrigido | `falhas.rs`, loopback |
| Um nome acabado em `.parcial` apaga o ficheiro; ligação simbólica no parcial | corrigido | `falhas.rs`, loopback |
| Android 11 rebenta ao arrancar (tipo do serviço) | corrigido | emulador: rebentava no 11; agora arranca e recebe no 11 e no 14. O 10, 12 e 13 não se ensaiaram |
| Android 7 rebenta ao arrancar (Jackson 2.15 do Tauri) | resolvido pelo mínimo | o mínimo passa a ser o 8, e o Jackson do Tauri fica como vem |
| Cópias de segurança levavam a identidade; partilha `file://` podia enviá-la | corrigido | teste Rust; o filtro Kotlin só por leitura |
| Identidade: escrita não atómica, permissões, ligações, corrida | corrigido | `core/tests/identidade.rs`, Linux |
| Envio que falha depois da oferta fica «a passar» | corrigido | `falhas.rs` |
| Ofertas pendentes sem limite | corrigido (32) | `falhas.rs` |
| Caracteres de controlo no terminal | corrigido | teste de unidade |
| Dependências com falhas conhecidas | atualizadas (também a 2026-12-01: `vite`, `devalue`, `postcss`, `source-map-js`, `serde_with`); ficam `quick-xml` e `glib` (via Tauri; o `glib` só no Linux, sem correção possível enquanto o Tauri usar o GTK 3) e avisos sem correção | `cargo audit`; alertas do Dependabot |
| «Sigilo futuro» do envelope | texto corrigido; decidir antes do S8 | — |
| Firewall bloqueia a receção | documentado em `COMO_CORRER.md` | — |
| Endereço do Docker ganha ao da rede local | não se confirma: o `mdns-sd` só anuncia, em cada interface, os endereços dela | leitura da biblioteca |
| **Envio para um impostor** | **confirmado no código; por corrigir: primeiro ponto do S7** | — |

**Janela em branco em WebView antigo** (achado ao validar, anterior a esta
auditoria): o código da interface pede o Chrome 85 ou mais recente; no emulador
do Android 11 (WebView 83) a janela fica vazia, no 14 (113) desenha. Os
telemóveis atualizam o WebView pela loja. Decidir com a versão mínima do
Android.

Estado por identificador:

- **Corrigidos:** receber-1, 2, 6; enviar-1, 6; exploits-4; UI-TAURI-2; CORE-2,
  3, 6; CORE-1 (dependências); android-1, 2, 3; infra-docs-01; descoberta-12, 15;
  receber-5 (em Unix), UI-TAURI-3, enviar-9 (provado na integração contínua de
  macOS, não num aparelho).
- **Em parte:** android-5 (recusa `file://`; ainda se apaga uma partilha
  pendente com outro pedido); CORE-4 (texto; o desenho decide-se no S8); CORE-8
  (só o terminal); UI-TAURI-4 (política de conteúdos; os caminhos e endereços que
  a janela pede continuam por conferir); exploits-5 (cada transferência cancela-se
  à parte; o identificador continua a ser o do conteúdo, para o S7).
- **Não se confirma:** descoberta-04.
- **Destino confirmado (abaixo):** exploits-2, enviar-4, descoberta-01, 02,
  UI-TAURI-5.
- **S7:** exploits-1, 3; enviar-3; android-10; UI-TAURI-1.
- **Adiados:** revistos a 2026-12-02; o destino de cada um está em «S7 —
  Pertença e administração», «Achados da auditoria: onde ficam».

Para o S7: ofertas e cancelamentos sem autenticação; o aceite do destino não é
conferido (um destino falso diz que já tem tudo); o identificador é a raiz do
conteúdo; o tamanho do manifesto não entra na raiz.

#### Cinco correções antes do S7 (desenho, escrito antes do código)

**1. Envios e receções do mesmo conteúdo.** O identificador é a raiz do conteúdo,
por isso o mesmo ficheiro para dois destinos, ou a sair e a entrar ao mesmo tempo,
partilha-o. O registo de cancelamentos passa a guardar uma entrada por
transferência (lado, identificador, sessão, sinal) e cada uma retira só a sua.
O aviso `POST /cancelar/{id}` leva `?sessao=`, que os dois lados já conhecem; sem
ela vale para todas as do identificador, como até aqui. Na janela, cada cartão tem
uma chave própria; repetir um envio substitui o cartão **acabado** do mesmo
conteúdo e sentido, nunca um a decorrer.
- *O que cada lado observa:* cancelar um envio para B não mexe no envio para C nem
  numa receção do mesmo conteúdo.
- *Pré-mortem:* o aviso perde-se → como até aqui: quem envia fica a saber pela
  resposta ao envio, ou os prazos fecham os dois lados.

**2. Estado «à escuta».** A ponte guarda o estado da receção (a arrancar; à escuta,
com porta e anúncio; falhou, com o motivo) e atualiza-o antes de o emitir. A janela
regista primeiro o ouvinte e só depois pergunta; uma resposta «a arrancar» não
apaga o que já tenha chegado.
- *Falhas:* porta ocupada → «Não está a receber», com o motivo.
- *Fica por resolver:* um cartão de transferência emitido antes do ouvinte, ou antes
  de a janela recarregar, continua a perder-se.

**4. Releitura do parcial.** Quem recebe lembra o resultado da última verificação,
com o tamanho, a hora de alteração, o ficheiro e, em Unix, a hora de mudança de
estado (que não se repõe sem privilégios). Só se salta a releitura se nada disso
mudou, e só se guarda quando o parcial não mudou durante a própria verificação.
No Windows continua a reler sempre: sem essa segunda hora, um programa que reponha
a de alteração passaria despercebido, e a publicação não volta a conferir.
- *Falhas:* a app reinicia → perde a lembrança e relê.

**Provado a 2026-12-01.** Os testes das correções 1 a 4 foram vistos falhar sem
elas; o do nome no macOS só tem onde falhar na integração contínua.

| Onde | O quê |
|---|---|
| Linux, uma só máquina | `scripts/testar.sh` completo |
| Janela em release, Linux (WebKitGTK) | estado «à escuta» depois de recarregar; porta ocupada à vista; barra de progresso; a política só bloqueou um guião injetado de propósito |
| Android 14, emulador (Chromium) | a mesma política: só o guião injetado |
| Android 16, tablet, por Wi-Fi | a política e o estado, como acima; cancelar a receção pelo botão, repetir e retomar até ficar idêntico; `scripts/android.sh` completo |
| Android 16, tablet → Linux, por Wi-Fi | `scripts/android-envia.sh`; o mesmo ficheiro de 1,5 GB para dois destinos ao mesmo tempo, dois cartões; cancelar um: esse destino recebe o aviso, o outro acaba idêntico; repetir retoma e fica idêntico |
| Integração contínua (Windows, macOS, Linux x64 e arm64, Android) | tudo passa; o teste do nome passa também no registo de macOS e de Windows |

Por provar: o aviso no sentido contrário (quem recebe cancela na app e avisa a app
de quem envia) entre duas máquinas; o nome num aparelho com macOS; estas mudanças
em Windows fora da integração contínua.
Visto no tablet: quando quem recebe cancela um envio feito pelo terminal, este pode
dizer «a ligação ao destino terminou» em vez de «Cancelado» (o terminal não tem
servidor para ser avisado). Visto também: enquanto a app resume um ficheiro grande,
antes de o oferecer, não mostra cartão nenhum.

#### Fecho do S3, S5 e S6 (fechado a 2026-12-01)

**Fechados a 2026-12-01 no commit `1321d9c`.** Nesse commit correram `testes`
(Linux x64 e ARM64, Windows, macOS e Android: o job do Android teve de ser repetido
porque o Maven Central respondeu «demasiados pedidos», e passou à segunda) e
`codeql` (Actions, JavaScript e TypeScript, Rust e Kotlin), tudo verde.

Decisões do dono do projeto, a 2026-12-01:
- A revisão geral do diff foi dispensada: a da auditoria chegou. Passa a haver uma
  revisão por sprint.
- Avançar sem verificar a janela do Windows → Linux.
- As etiquetas `sprint-3` e `sprint-6` ficam onde estão, em commits antigos. O
  commit de fecho é este; só se cria a `sprint-5`, nele.

**Dívida de validação**, a tratar quando houver aparelho:
- macOS num aparelho, e Linux ARM64 num aparelho;
- iPhone e iPad (S9);
- a janela do Windows → Linux com as correções de 2026-12-01;
- o corte do Wi-Fi do tablet com o código atual (validado a 2026-11-30, por cabo);
- Android anterior ao 16 (só emulador no 11 e no 14), e um vídeo com «acesso
  limitado»;
- a descoberta entre as duas máquinas Linux (o ensaio foi pela internet).

| Célula | Como se fecha | Estado |
|---|---|---|
| Linux ↔ Linux entre máquinas, com o código atual | `scripts/processos.sh --remoto`, mais um guião temporário no sentido contrário | **validado** a 2026-12-01 nos dois sentidos, com o terminal compilado numa segunda máquina a partir de `6d8079e`: 30 MiB, recetor e emissor mortos a meio com retoma, parcial estragado, dois envios em simultâneo, nome repetido, porta fechada. Foi pela internet (Tailscale, cerca de 2 MB/s) e **sem testar a descoberta** |
| Linux → Android 16, com a interface atual | `scripts/android.sh` (`SEM_CORTE_WIFI=1` com o `adb` por Wi-Fi) | **validado, menos o corte do Wi-Fi** (2026-12-01, `adb` por Wi-Fi): com a app compilada numa segunda máquina a partir de `6d8079e` e assinada aqui (mesmo certificado da instalada), descoberta, 60 MiB, vazio, nome repetido, ecrã apagado, app morta a meio e retoma. O corte do Wi-Fi do tablet não se repetiu com o código atual (ver «Dívida de validação») |
| Android 16 → Linux, com a interface atual | `scripts/android-envia.sh` | **validado** a 2026-12-01, por Wi-Fi, com a mesma app: foto e vídeo, pelo seletor e pela folha de partilha, idênticos e com a localização. Uma tentativa anterior falhou porque o tablet deixou de ver o computador na rede durante cerca de vinte minutos; a seguinte passou sem mudar nada na app, por isso se assume um problema da rede |
| Cancelar na app que recebe avisa a app que envia, entre máquinas | app Linux envia, cancela-se no tablet | **validado** a 2026-12-01, por Wi-Fi: 150 MB, cancelado no tablet a meio; a app que enviava passou a «Cancelado» |
| Android: fotos com «acesso limitado» e partilha a partir da galeria | à mão no tablet | **validado** a 2026-12-01 no Android 16, com uma foto com coordenadas inventadas e o acesso limitado ligado: três envios (um pela partilha da galeria, outro pelo seletor da app) chegaram idênticos, com a localização e sem alerta |
| Windows (terminal) ↔ Linux, com as cinco correções | os cenários de `scripts/windows.sh`, com o lado Linux numa segunda máquina comandada por SSH, e o `pombo.exe` compilado de `cbb8961` (o código do terminal não mudou desde então) | **validado** a 2026-12-01, pela rede local: descoberta nos dois sentidos; para o Windows 600 MiB a 102 MB/s, nomes que o Windows recusa, vazio, nome repetido, cortes de cada lado, parcial estragado e retoma; do Windows 200 MiB a 65 MB/s e porta fechada |
| Windows (janela) → Linux | à mão, com a app compilada de `cbb8961` | **não verificado**: decisão do dono do projeto a 2026-12-01, avançar sem. A janela validou-se a 2026-11-30, antes das correções de 2026-12-01 |
| macOS num aparelho | — | impossível hoje: sem aparelho à mão |
| Linux ARM64 num aparelho | — | impossível hoje: nenhuma máquina alcançável; só integração contínua |
| iPhone e iPad | — | nada antes do S9 |

#### Destino confirmado (primeiro ponto do S7)

Decidido a 2026-12-01: não se faz à parte, antes dos sprints; é a primeira coisa
do S7. Feito no ramo `destino-confirmado` (ver «Como ficou», no fim desta secção).

Hoje quem envia cifra para a chave que o endereço devolver: quem responder lá
fica com o ficheiro.

- Quem envia guarda a lista dos destinos confirmados: a impressão digital
  **completa** (32 bytes) e o nome. Nunca a que vem no anúncio mDNS.
- A confirmação faz-se **dentro do envio**, sobre a mesma identidade para a qual
  se vai cifrar, antes de selar o que quer que seja. Pedir a identidade duas
  vezes deixaria trocá-la pelo meio.
- Destino desconhecido: nada se envia. A app mostra o número de segurança e pede
  para o comparar com o que o outro aparelho mostra; confirmado, guarda e envia.
  No terminal, o envio falha mostrando o número, e repete-se com
  `--confirmar "<número>"`.
- Mesmo nome com outra chave: aviso destacado de que o aparelho mudou (app
  reinstalada ou impostor). Nunca se substitui sozinho.
- *O que cada lado observa:* o destino só vê o pedido da identidade; quem envia
  não abre transferência nenhuma antes de confirmar.
- *Pré-mortem:* a ligação cai entre a identidade e a confirmação → nada saiu; a
  confirmação fica e o envio repete-se.
- Reinstalar (a troca de chave de assinatura depois do S7) muda as identidades:
  cai no aviso de aparelho mudado.
- Não protege quem confirme sem comparar. Quem envia para nós trava-se com a
  aceitação na receção; as duas juntas são a camada local do S7.

**Como ficou (2026-12-02).**
- A lista é `destinos.json`, ao lado de `conhecidos.json`, gravada por inteiro
  (escreve ao lado e troca); `conhecidos.json` passou a gravar-se da mesma
  maneira. Ilegível conta como vazia: volta a pedir, nunca deixa passar.
- O envio recebe um «porteiro» que decide sobre a identidade acabada de pedir,
  antes de selar a chave. Recusado, devolve `PorConfirmar` (identidade e se o
  nome já era de outra chave) e o destino não vê oferta nenhuma.
- A janela mostra um cartão com o número e «São iguais — enviar» / «Não enviar»;
  os ficheiros escolhidos ficam à espera do lado do Rust (no Android não se volta
  a abrir o seletor). O número volta ao Rust e confere-se com a identidade que o
  destino apresentar no novo envio, não com a que mostrou antes.
- No terminal sai com o código 3 e mostra o número e a linha a repetir.
- Os guiões de ensaio leem o número do próprio recetor (`pombo identidade`); o
  do Android, que não o consegue ler da app, aceita o que o endereço responde.
- Provado em loopback: testes de `rede` (destino novo, número errado, impostor
  com o mesmo nome; vistos falhar sem a verificação), do terminal e da ponte, e
  `scripts/testar.sh` completo. Por validar: a janela e o envio entre máquinas.

### Sprints seguintes

Numeração nova. Os números S6.1 e S9 a S14 do trabalho descartado, e os do ramo
`s7-relay`, **não** correspondem a estes.

| Sprint | Conteúdo | Ideia anterior | Depende de |
|---|---|---|---|
| S7 | Pertença e administração; recusas por código e textos num só sítio | S9 (confiança), refeita | Fases A–D |
| S7b | Código, protocolo e ficheiros em inglês (os textos da interface ficam) | novo | S7 junto à `main` |
| S7c | Cifra híbrida pós-quântica no envelope (ver «Cifra pós-quântica»); depois, vetores fixos e a reinstalação única | novo | S7b |
| S8 | Relay: funcionar sem Tailscale | S7 | S7c |
| S9 | Navegador: convidados por link/QR e iPhone | S7-R5 e S8 | S8 |
| S9b | Perto de mim: encontrar e emparelhar por Bluetooth (ver «Ideias por implementar») | novo | S7, S9 |
| S10 | Dia-a-dia | S11 | S7 |
| S11 | Clipboard | S10 | S7; relay no S8 |
| S12 | Família: simplicidade e atualizações | S12 | S9 |
| S13 | Apoio à distância | S14 (K1, K2, K6) | S7, S8 |
| S14 | Ecrã partilhado e voz | S13 | S7, S8 |
| S15 | Extras opcionais | S14 (K3, K4, K5) | S8 |
| S16 | Aspeto final: visual e animações; app em português e inglês | novo | todos os anteriores que se façam |

A correção de falhas do antigo S6.1 passou para a Fase A.

#### App em inglês (decidido a 2026-12-01)

Abrange a janela, o terminal e a notificação do Android; o português continua.

- **S7:** as recusas de quem recebe deixam de atravessar a rede como texto, que
  quem envia mostra tal como chega, e passam a **código de erro**, antes de os
  vetores de compatibilidade ficarem fixos (primeira instalação a sério). Os
  textos juntam-se num só sítio, para os ecrãs novos nascerem traduzíveis.
- **S16 (aspeto final):** tradução e escolha entre português e inglês, que por
  omissão segue a língua do aparelho. Fica no fim porque é quando os ecrãs
  existem todos e já não mudam: traduzir antes obrigava a traduzir duas vezes.
  Até lá o catálogo do S7 mantém os ecrãs prontos a traduzir. Decidido a
  2026-12-02.

#### Cifra pós-quântica (decidido a 2026-12-03)

*Porquê.* A 2 de dezembro de 2026, oito empresas (entre elas Apple, Google,
Microsoft, Cloudflare e Anthropic) apoiaram a orientação do governo dos EUA
de migrar «o mais depressa possível» para os algoritmos pós-quânticos do
NIST. O motivo prático é *colher agora, decifrar depois*: quem grava tráfego
hoje pode lê-lo quando houver capacidade para partir a criptografia de curvas.
Fontes: a declaração conjunta, publicada pelos signatários, e a imprensa do
dia. O resultado teórico sobre reticulados (a família do ML-KEM) que veio com
a notícia foi dado como sem ameaça prática; é razão para **híbrido**, não
para esperar.

*O que nos toca.* O envelope embrulha a chave da transferência com uma X25519
efémera de quem envia contra a X25519 **fixa** de quem recebe. Quem gravar uma
transferência (rede de casa, Tailscale, o relay do S8) e um dia partir essa
X25519 lê o ficheiro, e fotos e documentos de família valem décadas. As
assinaturas Ed25519 não se colhem: só servem a quem as falsificar quando
houver capacidade, e mudam-se depois. XChaCha20-Poly1305, BLAKE3 e Argon2id
ficam.

*Desenho (S7c).*
- A chave de cifra da identidade passa a ser **X-Wing** (X25519 + ML-KEM-768,
  draft-connolly-cfrg-xwing-kem), tal como especificado, com o combinador
  dele: não se inventa combinador. Segredo: a semente de 32 bytes do X-Wing,
  no ficheiro `identidade`. Pública: 1216 bytes, no `/identidade` (não cabe no
  anúncio mDNS, que só leva a impressão curta, como hoje).
- `PublicIdentity.encrypting` passa a ser a chave X-Wing; a impressão digital
  (e o número de segurança) cobre-a inteira. Muda o número de todos os
  aparelhos: por isso entra antes da reinstalação única.
- `Envelope` v2: o texto cifrado X-Wing (1120 bytes) em vez da chave efémera;
  a chave que embrulha deriva do segredo X-Wing com BLAKE3 em modo
  `derive_key("pombo-envelope-v2")`, ligada à chave pública de quem recebe, e
  embrulha a chave da transferência com XChaCha20-Poly1305, como hoje.
- Sai o `shared_key` estático-estático da identidade (só os testes o usam; um
  KEM não o tem). O CORE-7 (X25519 de ordem baixa) fica coberto pelas regras
  do X-Wing.
- Dependência nova: a implementação do X-Wing / ML-KEM da RustCrypto, se
  estiver madura nessa altura (confirmar estado e auditoria); senão `ml-kem`
  com o combinador do draft escrito à mão e conferido com os vetores dele.
- `VERSAO` sobe; o limite da oferta (64 MiB) já chega para o kilobyte a mais.

*O que cada lado observa.* Igual a hoje: a oferta leva o envelope; quem
recebe abre-o ou recusa. Uma versão diferente dá `versao_diferente` (426),
que já existe; com a reinstalação única não há mistura em uso.

*Falhas.* Um texto cifrado estragado não rebenta: o ML-KEM tem rejeição
implícita (dá uma chave errada), a abertura falha e quem recebe responde
`nao_e_para_mim`, como num envelope para outro. Uma chave pública com o
tamanho errado recusa-se ao ler a identidade (CORE-5).

*Pré-mortem:* se a ligação morrer a meio da oferta, nada muda: o envelope vai
inteiro na oferta, e a retoma reabre-o como hoje.

*Testes.* Os vetores do draft X-Wing no `core`; ida e volta do envelope;
envelope mexido e para outro aparelho; identidade com chave de tamanho errado;
os vetores de compatibilidade do envelope v2 fixam-se a seguir, no mesmo
sprint.

*Fica para depois.* Assinaturas ML-DSA (identidade e lista da família), antes
de os prazos públicos apertarem; a raiz em papel continua possível, porque o
ML-DSA também nasce de uma semente de 32 bytes. No relay (S8), TLS com troca
de chaves híbrida (X25519MLKEM768).

### Limites por plataforma

Do conhecimento atual das plataformas; **cada um confirma-se com um ensaio** no
sprint respetivo, antes de prometer.

| Capacidade | Android | iPhone/iPad (app web) | Windows, macOS, Linux |
|---|---|---|---|
| Enviar e receber na rede local | sim | não: sem descoberta nem servidor, passa pelo relay | sim |
| Receber com a app fechada | com serviço em segundo plano | não, só um aviso | com a app a correr |
| Tocar para encontrar | por provar | não | não se aplica |
| Comandos remotos | limitados ao que o sistema permite a uma app | não em segundo plano | sim |
| Partilhar o ecrã | com consentimento em cada sessão | **não** | sim; Wayland pede aprovação |
| Ver um ecrã partilhado | sim | sim | sim |
| Clipboard automático | só receber; enviar com um toque | só com toque | sim; GNOME limitado |

Uma app nativa para iOS (conta Apple, 99 €/ano) permite partilhar o ecrã e
trabalhar melhor em rede, mas não elimina todas as restrições em segundo plano.

### Decidido a 2026-11-30 (segunda ronda)

1. **Sem conta Apple.** O mínimo no Android é o 8.
2. **O relay corre num servidor próprio.** Um nó só: o R4 (dois nós) fica em
   aberto. Fica aceite que os convidados veem o IP desse servidor.
3. **Comandos remotos:** detalham-se no S13.
4. **Administração:** resolvida no detalhe do S7 (2026-12-02): raiz em papel, de 1
   a 3 administradores, retirada com espera.

**Antes de cada sprint há uma sessão de detalhe.** As fases A a D
estão aprovadas para avançar já.

## Sprints

- [x] **S1 — Primitivas do núcleo**
- [x] **S2 — Cifra e identidade em disco**
- [x] **S3 — Transferência sobre HTTP** (fechado a 2026-12-01, em `1321d9c`)
- [x] **S4 — Descoberta e dispositivos conhecidos** (o QR passou para o S7 e o S9)
- [x] **S5 — Interface e desktop** (fechado a 2026-12-01, em `1321d9c`; ver «Fecho do S3, S5 e S6»)
- [x] **S6 — Android** (fechado a 2026-12-01, em `1321d9c`)
- [ ] S7 a S16 — ver «Rumo»

### Verificação de 2026-11-30

Feita sobre o `9a106e2`, o tronco nessa data; o trabalho posterior foi descartado.
Tudo o que se segue foi provado em Linux x86-64, **numa só máquina**. O `core`
**não compila** hoje para wasm32 (`getrandom` sem `wasm_js`); fica para o S9.

| Sprint | Reverificado | Por provar ou em falta |
|---|---|---|
| S1 | testes do `core` | — |
| S2 | testes do `core`; identidade a `0600` | — |
| S3 | e2e; 400 MB a 329 MB/s em release; `kill -9` do recetor (5×) e do emissor com retoma idêntica; dois envios em simultâneo | defeitos abaixo; ARM64, Windows, LAN e Tailscale não se repetiram |
| S4 | mDNS e envio por nome na mesma máquina; não se lista a si próprio; aviso só na primeira vez | descoberta entre máquinas |
| S5 | `svelte-check`; app em release desenha a interface e recebe 40 MB idênticos | Windows; envio a partir da app (exige gesto); tag `sprint-5` |
| S6 | o teste `partilha_pendente`; as peças existem no código | tudo o que é no aparelho |

**Defeitos confirmados e corrigidos na Fase A** (loopback), cada um com um teste
em `rede/tests/falhas.rs` ou `cli/tests/e2e.rs`, visto falhar antes e passar
depois:

| # | Sprint | Defeito | Teste |
|---|---|---|---|
| D1 | S3 | parcial a meio de um bloco → ficheiro corrompido, sem erro | `parcial_com_meio_bloco_a_mais_chega_igual` |
| D2 | S3 | parcial completo por renomear → ficheiro corrompido | `parcial_completo_por_renomear_chega_igual` |
| D3 | S3 | o mesmo, com tamanho múltiplo do bloco → dado por enviado, nunca publicado | `parcial_completo_de_tamanho_exato_e_publicado` |
| D4 | S3 | byte alterado no parcial passa para o ficheiro final | `byte_alterado_no_parcial_nao_chega_ao_ficheiro` |
| D5 | S3 | mesmo nome substitui o ficheiro anterior | `mesmo_nome_com_outro_conteudo_nao_apaga_o_anterior` |
| D6 | S3 | dois `PUT` ao mesmo id corrompem o ficheiro | `dois_envios_em_simultaneo_nao_corrompem` |
| D7 | S3 | ficheiro vazio é dado por enviado e não chega | `ficheiro_vazio_chega` |
| D8 | S3 | destino que não responde prende quem envia (40 s sem desistir) | `destino_mudo_nao_prende_quem_envia` |
| D9 | S5 | ligação cortada não emite `Falhou` no recetor | `ligacao_cortada_a_meio_emite_falhou` |
| D10 | S5 | bloco inválido não emite `Falhou` | `bloco_adulterado_emite_falhou` |
| D11 | S5 | emissor parado deixa o recetor à espera (40 s) | `emissor_parado_liberta_o_recetor` |
| D12 | S3 | o CLI saía com código 0 quando o envio falhava a meio | `disco_cheio_no_destino_sai_com_codigo_de_erro` |
| D13 | S3 | ficheiros acima de uns 5 GB eram recusados (413) | `oferta_de_um_ficheiro_de_20_gib_e_aceite` |
| D14 | S1 | um manifesto a declarar 4 PiB com um só bloco passava a validação (contador de 32 bits) | `validate_recusa_um_tamanho_que_da_a_volta_ao_contador` |
| D15 | S3 | um nome com o byte nulo fazia a receção falhar sempre | `qualquer_nome_recebido_da_um_ficheiro_dentro_da_pasta` |

Por desenho, resolve-se no S7: qualquer dispositivo da rede envia ficheiros sem
aceitação, e `/cancelar/{id}` não é autenticado.

### S1 — Primitivas do núcleo ✅

Identidade e endereçamento por conteúdo. 18 testes.

`core/src/identity.rs` · `core/src/chunk.rs` · `core/src/error.rs`

**Feito**
- Ed25519 + X25519, com serialização para persistir.
- Impressão digital derivada de **ambas** as chaves.
- Número de segurança em 6 grupos de 5 dígitos, ao estilo do Signal.
- Derivação de chave partilhada com separação por contexto.
- Blocos de 1 MiB, Merkle BLAKE3, manifesto com validação e verificação por
  bloco.

**Dificuldades e detalhes**

- **`read()` curto não é fim de ficheiro.** Um `Read` pode devolver menos bytes
  do que os pedidos sem ter acabado — acontece sempre com sockets. A versão
  ingénua cortaria blocos irregulares e o manifesto não reproduziria entre o
  remetente e o destinatário. O leitor enche o buffer até ao limite antes de
  fechar um bloco. Fixado pelo teste `leitura_fragmentada_nao_altera_o_manifesto`,
  com um leitor artificialmente lento.
- **O índice do bloco entra no hash.** Sem isso, blocos de conteúdo igual são
  intermutáveis e o ficheiro pode ser reordenado mantendo todos os hashes
  válidos. Teste: `bloco_certo_no_indice_errado_e_recusado`.
- **Em níveis ímpares o último nó sobe inalterado, não duplicado.** Duplicar é o
  que o Bitcoin faz e arrasta a ambiguidade CVE-2012-2459, em que duas listas
  diferentes produzem a mesma raiz. Teste:
  `merkle_distingue_listas_de_comprimento_impar`.
- **Folhas e nós internos usam chaves de derivação distintas**
  (`pombo-chunk-v1` vs `pombo-node-v1`), contra segunda pré-imagem.
- **A impressão digital cobre a chave de cifra.** Se cobrisse só a de
  assinatura, seria possível trocar a chave de cifra sem a impressão digital
  mudar — e a verificação em voz alta deixaria de proteger contra substituição.
  Teste: `fingerprint_cobre_a_chave_de_cifra`.
- **Contexto:** `rustup` estava instalado sem toolchain default. Resolvido com
  `rustup default stable` (1.97.1).
- **Contexto:** o `git init` inicial foi feito em `Desktop/Projects/`, que é a
  pasta-mãe de vários projetos. Desfeito e refeito dentro de `pombo-correio/`.
  Nada se perdeu — não havia commits.

### S2 — Cifra e identidade em disco ✅

Selagem de blocos, envelope para o destinatário, identidade persistida.
35 testes no total.

`core/src/crypto.rs` · `core/src/identity.rs`

**Feito**
- Chave aleatória por transferência, com bytes do CSPRNG do sistema.
- Selagem de blocos com XChaCha20-Poly1305, nonce aleatório por bloco e o
  índice como dados associados.
- Envelope com par efémero, à maneira do `age`.
- Identidade gravada em disco a `0600`, com `load_or_create`.

**Dificuldades e detalhes**

- **Par efémero em vez de DH estático-estático.** Quem envia gera um par novo
  para cada envelope e destrói-o a seguir. É o desenho do `age`. **Correção de
  2026-12-01:** isto *não* dá sigilo futuro contra o roubo do destinatário, como
  aqui se dizia: a chave estática dele reabre qualquer envelope guardado. O que
  protege é o lado de quem envia. Antes do relay (S8), que guarda envelopes,
  decidir se é preciso chave por transferência ou apagar após a entrega.
- **Nonce aleatório por bloco, e não um contador.** É a decisão que mais
  interage com a retoma. Um contador obrigaria a persistir o seu estado entre
  sessões, e retomar uma transferência ao fim de dias com o contador errado
  repetiria um nonce — falha catastrófica num AEAD. Os 192 bits do nonce do
  XChaCha20 tornam a escolha aleatória segura e eliminam o estado por completo.
  É esta a razão de ser XChaCha20 e não ChaCha20 simples.
- **O índice do bloco entra como dados associados**, autenticado sem ser
  cifrado. É o que impede trocar de posição blocos já selados, sem os conseguir
  abrir. Teste: `indice_errado_nao_abre`.
- **As permissões são postas na criação, não depois.** `OpenOptions::mode(0o600)`
  em vez de gravar e fazer `chmod` a seguir — a segunda ordem deixaria uma
  janela em que o material secreto esteve legível a toda a gente. Teste:
  `ficheiro_de_identidade_fica_0600`.
- **Formato da identidade em disco:** 32 bytes de assinatura, 32 de cifra, e o
  nome a seguir em bruto. Sem serializador nem cabeçalho — dois campos fixos e
  um resto. Há teste com acentos, porque os nomes de aparelhos os têm.
- **API da `chacha20poly1305` 0.11 mudou.** `generate_nonce` e
  `XNonce::from_slice` deixaram de existir, e a `rand` 0.10 tirou o `OsRng` de
  `rand::rngs`. Resolvido chamando `getrandom::fill` diretamente: é o CSPRNG do
  sistema sem camadas pelo meio, e deixa de haver acoplamento entre as versões
  da `rand` e da `aead`.

### S3 — Transferência sobre HTTP ✅ fechado a 2026-12-01 (ver «Fecho do S3, S5 e S6»)

`cli/src/protocolo.rs` · `cli/src/receber.rs` · `cli/src/enviar.rs` ·
`cli/src/progresso.rs` · `cli/src/main.rs` · `cli/tests/e2e.rs`

**Feito**
- [x] Servidor `axum` no lado de quem recebe: `/identidade`, `/transferencia`,
      `/transferencia/{id}/blocos`.
- [x] CLI: `pombo receber`, `pombo enviar <ficheiro> <destino>`,
      `pombo identidade`.
- [x] Retoma, com o identificador da transferência a ser a raiz de Merkle.
- [x] Teste de integração com dois processos e um socket.
- [x] Progresso ao vivo nos dois lados: percentagem, blocos e débito.
- [x] **Validado em rede real, x86-64 → ARM64.**

**Matriz validada em máquinas reais** (anterior à verificação de 2026-11-30; o
estado atual de cada par está em «Fase D»)

| | Linux x86-64 | Linux ARM64 | Windows |
|---|---|---|---|
| envia | ✅ | ✅ | ✅ |
| recebe | ✅ | ✅ | ✅ |
| retoma | ✅ | ✅ | ✅ |

Mais: LAN, Tailscale, dois envios em simultâneo, matar cada um dos lados a meio,
e nomes com espaços e com caracteres que o Windows recusa.

**Medido**
- Localhost: 400 MB a ~127 MB/s.
- LAN, x86-64 → ARM64: `1GB.txt` cortado e retomado no bloco 321 de 1024.
- LAN, Windows → PC: 164 MB a 112,9 MB/s.
- Matar o recetor a meio: 160 de 1145 blocos preservados, retomado, idêntico.
- Os 48 testes passam em ARM64 e em Windows sem alterações. A precaução de usar
  `to_le_bytes` explicitamente em toda a parte pagou-se: nada a corrigir entre
  arquiteturas.

**Duas coisas que só apareceram fora do Linux**

- **O Windows nem arrancava.** `pasta_dados` procurava `HOME` ou
  `XDG_DATA_HOME`, que o Windows não define. Passou a `%APPDATA%`, e o nome do
  dispositivo a `%COMPUTERNAME%` em vez de `/etc/hostname` — senão todas as
  máquinas Windows apareceriam como "dispositivo" na lista, que é o que torna a
  lista inútil.
- **Nomes com `:` não gravam em Windows.** Carimbos temporais como
  `2026-06-22 23:04:58.mkv` saem assim de gravadores de ecrã em Linux e Android.
  Sem tratamento, a transferência corria até ao fim, verificava todos os blocos,
  e falhava só no `rename` final. Também se tratam pontos e espaços finais, que
  o Windows remove em silêncio, e os nomes de dispositivo do MS-DOS. Aplicado só
  em Windows — em Unix estes caracteres são legítimos — mas compilado em toda a
  parte, para a lógica ter testes onde é mais cómodo corrê-los.

**Em aberto:** em Windows a identidade fica com as permissões por omissão da
pasta, porque o `0600` é `#[cfg(unix)]`. O `%APPDATA%` já é por utilizador, mas
não é a mesma garantia.

**Progresso: onde é contado, e porquê importa**

No emissor o `passo` vem **depois** do `yield`. O fluxo é preguiçoso, por isso
só se retoma a execução quando o bloco anterior saiu mesmo pela ligação. Contar
antes do `yield` mostraria o ritmo a que se lê do disco — números bonitos e
falsos, que esconderiam exatamente o problema que o progresso serve para
apanhar.

Fora de um terminal não se desenha nada. O `\r` só faz sentido num ecrã; num
ficheiro de registo encheria tudo de lixo, e o teste de integração lê esta saída
linha a linha.

**Desvios ao plano, e porquê**

- **Empurrar em vez de puxar com `Range`.** O plano previa quem recebe a puxar
  com pedidos `Range`. Ficou ao contrário: só quem recebe tem servidor, e quem
  envia empurra num `PUT` único com o corpo em fluxo. A retoma faz-se com um
  parâmetro `?de=N` em vez de um cabeçalho `Range`.
  A razão é que empurrar é necessário de qualquer maneira — no caminho do relay
  quem envia também empurra — enquanto puxar só é preciso do relay para quem
  recebe. Fazer primeiro a metade que serve os dois casos evita escrever dois
  servidores. O `GET` com `Range` entra no S8, para a descida do relay.
  O princípio que interessava mantém-se: **um pedido só, com o corpo em fluxo**,
  em vez de um pedido por bloco.
- **Sem TLS nesta fase.** O conteúdo já vai selado ponta-a-ponta desde S2, o
  Tailscale já cifra por WireGuard, e a rede local é de confiança. TLS aqui só
  acrescentaria gestão de certificados sem tapar nenhum buraco real. Entra em
  S8, onde o relay fica exposto à internet e existe um certificado a sério.
- **O manifesto passou a ir selado.** Consequência direta de dispensar o TLS:
  sem isso, o nome do ficheiro viajaria em claro mesmo com os blocos cifrados —
  e o nome costuma dizer mais sobre o conteúdo do que os próprios bytes. O
  envelope continua em claro, porque é a chave embrulhada e só o destinatário a
  abre.

**Dificuldades e detalhes**

- **O nome do ficheiro é reduzido ao último componente.** Vem de outra máquina,
  e um `..` ou uma barra à frente escreveriam fora da pasta de destino.
- **A assinatura é verificada antes de abrir seja o que for.** A oferta traz
  uma assinatura Ed25519 sobre o manifesto selado; sem a validar primeiro, o
  servidor estaria a decifrar material de qualquer um.
- **O fluxo não chega alinhado com os blocos.** Os pedaços que saem do corpo
  HTTP têm tamanhos arbitrários e não coincidem com as fronteiras dos blocos
  selados. O recetor acumula até ter um bloco inteiro antes de tentar abri-lo —
  o mesmo problema do `read` curto, noutra camada.
- **A retoma é keyed pela raiz de Merkle**, não pelo nome. Duas tentativas do
  mesmo ficheiro reencontram o trabalho a meio mesmo que o nome mude, e
  ficheiros diferentes com o mesmo nome não se misturam.
- **Blocos completos contam-se pelo tamanho do ficheiro parcial**
  (`tamanho / chunk_size`), sem ficheiro de estado à parte. Só é correto porque
  os blocos se escrevem em ordem e todos têm tamanho fixo menos o último.
- **`plain_len` no múltiplo exato.** Com um ficheiro de tamanho múltiplo exato
  do bloco, `size % chunk_size` dá zero mas o último bloco está cheio, não
  vazio. Teste: `multiplo_exato_do_bloco_nao_da_ultimo_vazio`.
- **Teste a fechar o tubo do stdout.** A primeira versão do teste lia a saída do
  recetor até encontrar a porta e largava o leitor. O `println!` seguinte do
  recetor apanhava EPIPE e o processo morria a meio da transferência. O teste
  passou a drenar a saída numa thread.
- **`try_stream!` não aceita anotação de tipos** e o `wrap_stream` da `reqwest`
  é genérico demais para os inferir. Resolvido com uma função identidade tipada.

### S4 — Descoberta e dispositivos conhecidos ✅

Acabaram-se os endereços escritos à mão na rede local.

`cli/src/descoberta.rs` · `cli/src/conhecidos.rs`

**Feito**
- [x] mDNS: anunciar ao receber, descobrir ao enviar.
- [x] `pombo dispositivos` lista quem está à espera.
- [x] `pombo enviar <ficheiro> "Nome do dispositivo"` — sem endereço.
- [x] Registo de dispositivos conhecidos, com aviso na primeira vez.
- [ ] QR — adiado para S5, onde há ecrã para o mostrar.

**Decisões**

- **O endereço literal continua a funcionar e nem toca no mDNS.** É o caminho do
  Tailscale e de tudo o que esteja fora da rede local — o mDNS é multicast e não
  atravessa routers. Só se procura na rede quando o que o utilizador escreveu
  não se parece com um endereço, o que também evita esperar três segundos à toa.
- **O número de segurança só aparece na primeira vez.** Mostrá-lo a cada
  ficheiro de um dispositivo já conhecido ensinaria a ignorá-lo, que é a pior
  coisa que se pode fazer a uma verificação. Se o nome mudar, diz-se qual era
  antes; se a identidade for outra, volta a ser um dispositivo novo.
- **O registo é indexado pela impressão digital, nunca pelo nome.** O nome é
  escolhido pelo dono e muda quando lhe apetecer; a impressão digital deriva das
  chaves e só muda se o aparelho for realmente outro — que é o caso a detetar.
  Teste: `a_identidade_manda_e_nao_o_nome`.
- **Falhar a anunciar não impede receber.** Numa rede que bloqueie multicast,
  escrever o endereço continua a funcionar; abortar seria trocar uma comodidade
  perdida por uma falha total.
- **A impressão digital anunciada no TXT não serve para autenticar** — qualquer
  um pode anunciar o que quiser. Serve para distinguir dois dispositivos com o
  mesmo nome. Quem autentica é o envelope, que só o dono da chave abre.

**Dificuldades e detalhes**

- **O conjunto de endereços não tem ordem.** Uma máquina com Wi-Fi, cabo e
  Tailscale anuncia vários, e a biblioteca entrega-os num `HashSet`. Pegar no
  primeiro dava endereços diferentes a cada execução — na primeira corrida saiu
  um IPv6 global, na seguinte podia sair outro. Agora escolhe-se IPv4 primeiro,
  com desempate textual: numa rede doméstica o IPv4 funciona sempre, enquanto o
  IPv6 depende do router e da firewall. O `loopback` é descartado, porque um
  dispositivo que anuncie `127.0.0.1` está a falar de si próprio.
  Teste: `a_escolha_nao_depende_da_ordem_de_entrada`.
- **O nome de anfitrião mDNS tem de ser único na rede**, e o nome legível não
  serve porque pode repetir-se. Usa-se `pombo-<16 dígitos da impressão>.local.`,
  que além de único não tem caracteres a escapar.
- **O anúncio é retirado ao sair** (`Drop`). Sem isso, um dispositivo desligado
  continuaria a aparecer na lista dos outros durante minutos, e quem lhe
  enviasse falhava sem perceber porquê.
- **Um ficheiro de conhecidos corrompido não impede receber.** Perde-se a
  memória de quem já cá passou, o que é um incómodo e não uma falha.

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

### S6 — Android ✅ fechado a 2026-12-01 (ver «Fecho do S3, S5 e S6»)

Testado num tablet com Android 16, ARM64, por USB (adb).

**Feito e provado**
- [x] Compila para ARM64, instala e arranca no tablet.
- [x] A interface **renderiza** (verificado pelo DOM via DevTools da WebView — o
      `screencap` mostra preto porque não captura a camada de hardware da
      WebView, mas o conteúdo está lá, tema escuro incluído).
- [x] O servidor escuta em `0.0.0.0:53318`.
- [x] **Recebe um ficheiro do PC byte-exato** (hash confirmado), com métricas por
      fase a funcionar. ~3,4 MB/s em debug (cripto lenta, como no desktop).

**Descoberta que muda o desenho**
- **Algumas versões do Android de fabricante bloqueiam ligações de entrada para apps sob restrição de bateria.**
  Sintoma: ping passa, porta fechada dá RST, mas a porta da app dá *timeout* —
  o SYN chega e é descartado localmente. Confirmado: tirar a app da restrição
  (`dumpsys deviceidle whitelist +`) fez a ligação externa passar (200 em 9 ms).
  **Consequência:** o *foreground service* deixa de ser só para "ecrã desligado"
  — é necessário para a app **aceitar ligações de todo** de forma fiável.

**Peça A — foreground service ✅ (serviço nativo, não o plugin)**

Provado no tablet: app em segundo plano + ecrã desligado + **sem** isenção de
bateria → recebe um ficheiro byte-exato. `isForeground=true`, tipo `specialUse`.

- **O `tauri-plugin-background-service` foi abandonado.** A arquitetura headless
  dele exige que a app exporte símbolos JNI (`Java_..._HeadlessBridge_startCore`
  etc.) que não temos; sem eles rebentava no `onStartCommand` e o `START_STICKY`
  reiniciava o processo **sem a atividade** — logo sem o servidor Rust, que vive
  no `setup`. Foi ativamente pior do que não ter serviço. Risco de plugin jovem
  que o plano já previa.
- **Substituído por um serviço Kotlin nativo** (`RecetorService.kt`, ~70 linhas):
  chama `startForeground()` diretamente, `START_NOT_STICKY` (um reinício sem
  atividade ficaria sem servidor; um FGS raramente é morto, e se for a pessoa
  reabre), `stopWithTask` (pára quando a app é retirada). Arrancado pela
  `MainActivity`. O servidor Rust continua no `setup`.

**Peça B — MulticastLock ✅ (no mesmo serviço)**

Adquirido no `onCreate` do `RecetorService`, libertado no `onDestroy`. Provado:
o PC passou a descobrir o tablet por mDNS (`dispositivo — <endereço na rede local>`), que
antes não aparecia.

**Peça C — enviar do Android ✅ validado pelo utilizador**

`tauri-plugin-android-fs` v29 dá `open_file_readable(uri) -> std::fs::File` e
`get_name(uri)`. Implementado:
- Abstração `Fonte` em `rede` (`FonteCaminho` desktop/CLI; `FonteAndroid` no
  app), sem quebrar os chamadores: `enviar(&Path)` é um invólucro sobre
  `enviar_fonte(&dyn Fonte)`. 23 testes de `rede` verdes.
- Comando `enviar_android`: abre o seletor SAF em `spawn_blocking`, resolve o
  URI num `std::fs::File`, e envia. O frontend chama-o quando o user agent é
  Android; no desktop mantém o diálogo por caminho.
- Compila (desktop e Android), instala, e **receber não regrediu** (hash igual).
- **Seletor validado**: o utilizador tocou "Enviar ficheiro" no tablet, escolheu
  e o ficheiro chegou. Confirmou-se depois, por adb, que a suspeita anterior
  estava certa — o SAF precisa de um gesto real; invocá-lo pelo DevTools não
  abre nada, e um `input tap` só funciona com a app em primeiro plano (com ela
  em segundo plano o toque vai parar ao ecrã inicial).

**Peça C.1 — os 3 segundos antes do seletor ✅**

O utilizador reportou o envio "muito lento" — mas a abrir o seletor, não a
transferir. Medido no relógio do tablet, com o toque dele e depois com um
`input tap` sintético:

| | toque do utilizador | toque sintético |
|---|---|---|
| toque → `Intent` OPEN_DOCUMENT | 3,149 s | 3,064 s |
| `Intent` → seletor desenhado | 0,528 s (a frio) | 0,104 s (a quente) |

Ou seja: **o Android fazia a parte dele em ~100 ms; os 3 segundos eram nossos.**
A causa era `enviar_android` chamar `descoberta::resolver()` antes de abrir o
seletor, e o `resolver` esperar a janela inteira do mDNS — `from_secs(3)`, fixa,
sem sair mais cedo ao encontrar. Bate ao milissegundo.

O absurdo era a busca ser desnecessária: a lista já tem o endereço e até o
mostra no cartão. A interface passava só `v.nome` e o Rust deitava o endereço
fora para o redescobrir. **O mesmo acontecia no desktop** (`enviar_ficheiro`),
onde passava despercebido porque o seletor abre primeiro e os 3 s ficavam
escondidos dentro do "a enviar".

Correção — `descoberta::resolver_com_dica(dica, nome, impressao, ...)`:
1. Confirma num pedido curto a `/identidade` quem está no endereço da dica.
2. Serve → devolve na hora (milissegundos).
3. Não serve → só aí paga a busca por nome.

A confirmação da impressão digital **não é decoração**: ao passar a guardar
endereços, abre-se a hipótese de um IP ter mudado de dono desde que a lista foi
feita, e entregar o ficheiro ao dispositivo errado é bem pior do que demorar.
Continua a não ser autenticação (quem autentica é o envelope) — serve só para
detetar que o endereço envelheceu. O tempo de ligação é curto de propósito: um
IP calado só desistiria ao fim de minutos, muito pior do que a busca evitada.

Provado em loopback, com sabotagem deliberada a confirmar que cada teste apanha
a sua regressão (`rede/tests/dica_de_endereco.rs`). O caminho de recurso — a
busca por mDNS quando a dica não serve — **não** está provado em teste, porque
depende de multicast; só se dá por validado entre máquinas reais.

**Peça D — partilhar de outra app para o Pombo-Correio ✅**

O caminho inverso do C: em vez de abrir o seletor de dentro da app, é a Galeria
(ou o Ficheiros, ou o WhatsApp) que oferece "Pombo-Correio" na folha de partilha.

*Desenho — o que cada lado observa, e quando*

O Android entrega os ficheiros como URIs `content://` num `Intent`, e a permissão
de leitura vale **enquanto a atividade que o recebeu viver**. Não é persistível
(`takePersistableUriPermission` só funciona para `OPEN_DOCUMENT`), por isso o URI
não pode ser guardado para outra sessão. Isto decide o desenho todo.

1. **Kotlin** (`MainActivity`) apanha o intent — em `onCreate` se a app estava
   fechada, em `onNewIntent` se já estava aberta (`launchMode="singleTask"`) — e
   escreve os URIs, um por linha, em `<dados>/partilha-pendente`. Mesmo truque do
   `nome-dispositivo`: sem ponte JNI nova, só um ficheiro.
2. **Rust** (`partilha_pendente`) lê **e apaga** o ficheiro, e resolve o nome
   legível de cada URI pelo plugin.
3. **Interface** guarda a lista em memória, mostra "a partilhar: N ficheiros" e
   troca o botão de cada dispositivo — em vez de abrir o seletor, envia estes.
4. **Rust** (`enviar_partilhados`) envia-os **um a um**, cada um a sua
   transferência com o seu identificador e o seu botão de cancelar.

*Onde a interface volta a perguntar:* ao montar (arranque a frio) e no
`visibilitychange` (a app estava em segundo plano e a partilha trouxe-a à frente
— o `onNewIntent` corre antes do `onResume`, por isso o ficheiro já lá está).

*Pré-mortem — o processo morre entre a partilha e a escolha do destino:* o URI em
memória perde-se e o ficheiro em disco descreveria uma permissão que já não
existe. Por isso **cada intent reescreve o ficheiro, e um intent que não é
partilha apaga-o**: o ficheiro nunca descreve nada senão o intent atual. Sem esta
regra, uma partilha nunca consumida ressuscitaria numa sessão seguinte e falharia
com um erro de permissão incompreensível. É o que
`partilha_pendente_consome_uma_vez` protege.

*Cancelar um de três não afeta os outros:* cada ficheiro leva o seu próprio sinal
de cancelamento, criado dentro do ciclo.

*Provado no tablet, com a folha de partilha a sério*

Conduzido pela app **Ficheiros** do sistema (`uiautomator`), não por um intent
fabricado — a distinção interessa, ver abaixo:

| | resultado |
|---|---|
| O Android lista "Pombo-Correio" ao partilhar | ✅ (`SEND` e `SEND_MULTIPLE`) |
| Um ficheiro: nome certo na app, e chega ao PC | ✅ `prova-partilha.bin`, SHA-256 igual |
| Dois ficheiros de uma vez | ✅ 3 MB + 500 kB, ambos com SHA-256 igual |

**Um intent fabricado por `adb` não serve de teste.** A primeira tentativa foi
`am start -a SEND --grant-read-uri-permission`, e falhou com "não consegui abrir
o ficheiro" — mas por razão nenhuma nossa: o `dumpsys activity permissions` não
mostrava concessão para a app, porque o `shell` não pode conceder um URI do
MediaStore a terceiros. O sintoma (o nome a aparecer como "ficheiro", e depois a
abertura a falhar) era indistinguível de um bug real, e teria mandado corrigir
código que estava certo. Com a partilha a sério, a concessão aparece no
`dumpsys` e tudo funciona à primeira.

**Segunda armadilha, do mesmo género:** um `input tap` acertava numa caixa "Abrir
com" esquecida por cima da app — a `uiautomator` mostrava a app e o toque ia para
outro lado. Este caminho **não** precisa de gesto real (ao contrário do seletor
SAF da peça C, que precisa), por isso passou-se a carregar no botão pelo DOM via
DevTools, que é determinista.

#### Desenho do que falta (send e receive igualmente importantes)

Plugins verificados a existir e atuais: `tauri-plugin-android-fs` v8.1.0 (URIs
`content://`) e `tauri-plugin-background-service` (foreground service). O
`MulticastLock` fica por código Kotlin nativo — nenhum plugin o cobre.

**Peça A — Foreground service (a fundação)**

Porquê: sem ele, algumas versões do Android bloqueiam as ligações de entrada (descoberta desta
fase) e a app não recebe com o ecrã desligado.

- Plugin `tauri-plugin-background-service`: notificação persistente, `START_STICKY`
  (o SO tenta reiniciar sob pressão de memória), `service_label` (texto da
  notificação), `foreground_service_type`.
- **Decisão a fechar — `foreground_service_type`:** `dataSync` encaixa na
  semântica mas o Android 15 limita-o a ~6 h/dia, o que corta um aparelho que se
  quer sempre disponível; `specialUse` é flexível (só exige justificação, e nós
  não distribuímos pela Play Store). **Recomendação: `specialUse`.**
- Ciclo de vida: arranca quando a app abre, ou por um interruptor "receber em
  segundo plano" nas Definições. O servidor axum e o mDNS correm no processo da
  app, que o serviço mantém vivo. Para: ação na notificação / interruptor.
- **Decisão a fechar — ligado por omissão?** Num tablet sempre ligado à
  corrente, sim. Num telemóvel, o utilizador pode querer desligado. Proposta:
  interruptor nas Definições, ligado por omissão.
- *O que cada lado observa:* serviço a correr → quem envia liga e funciona. Sem
  serviço → quem envia dá timeout → "o destino não está disponível, abre o
  Pombo-Correio nele" (mensagem já existente).
- *Pré-mortem (processo morto pelo SO a meio da receção):* a ligação cai, quem
  envia mostra "a ligação terminou", o parcial fica em disco → a retoma salva-o;
  o `START_STICKY` tenta repor o serviço.

**Peça B — mDNS `MulticastLock` (acoplada a A)**

Porquê: sem o lock, o Android filtra o multicast — o tablet não recebe as
consultas nem as respostas, logo não vê ninguém nem responde a quem o procura.

- Código Kotlin, dentro do serviço de A (onde já há contexto Android):
  ```kotlin
  val lock = (getSystemService(WIFI_SERVICE) as WifiManager)
      .createMulticastLock("pombo")
  lock.setReferenceCounted(false); lock.acquire()   // release() ao parar
  ```
- Sem ponte para o Rust: adquire-se no `onCreate` do serviço, liberta-se no
  `onDestroy`. Acoplado ao ciclo de A por isso.
- *Fallback:* se falhar, o IP direto continua a funcionar (o `resolver` aceita
  endereço literal). A descoberta é comodidade, não requisito.

**Peça C — Enviar do Android (URI `content://`)**

O seletor devolve um `content://`, e `enviar` abre por caminho. O
`tauri-plugin-android-fs` resolve-o: `open_file(uri, Read)` devolve um
**`std::fs::File` real** e `get_name()` dá o nome — muito mais simples do que
copiar para cache ou fazer ponte com streams Java.

- *Desafio:* `enviar` lê a fonte **duas vezes** — uma para o manifesto (hash de
  tudo), outra para o streaming (com `seek` para a retoma). Um `content://` não
  é um caminho, mas o `std::fs::File` do plugin é *seekable* e reabrível.
- *Desenho:* abstração `Fonte` em `rede`, para manter o específico de Android na
  borda e o `rede::enviar` agnóstico:
  - `nome()`, `tamanho()`, e abrir um leitor fresco em `offset` (`Read + Seek`).
  - `FonteCaminho(PathBuf)` — desktop/CLI, como hoje.
  - `FonteAndroid` — guarda o URI; reabre via o plugin. A resolução do URI faz-se
    na **camada de comando Tauri** (onde o `AppHandle`/plugin existe), não dentro
    do `rede`.
- *Retoma no envio Android:* o `std::fs::File` é seekable → funciona. Risco: se
  algum URI não for seekable, cai-se para ler-e-descartar até ao offset (anotar).
- *Nome:* `get_name()`; o saneamento no recetor já existe.

**Peça D — Share sheet (depois de C)**

`intent-filter` `ACTION_SEND`/`SEND_MULTIPLE` no manifesto → outra app "partilha
para o Pombo-Correio". O conteúdo chega como `content://`, mesmo tratamento de C.
Prioridade menor.

**Ordem**

1. **A + B** juntos — a fundação; recebe de forma fiável e torna a descoberta
   possível.
2. **C** — enviar do Android.
3. **D** — share sheet.

**Riscos**

- Plugins jovens: antes de integrar cada um, um *spike* curto a validar que se
  comporta; o fallback é Kotlin escrito à mão (serviço nativo), mais trabalho.
- Bateria: o serviço persistente gasta. Mitigado pelo interruptor e por o alvo
  ser um tablet à corrente.
- Todo o código de Android fica atrás de `#[cfg(target_os = "android")]` — o
  desktop e o CLI não mudam.

### S7 — Pertença e administração

Desenho decidido na sessão de detalhe de 2026-12-02. Substitui a proposta
anterior (um só administrador com uma lista que manda em tudo).

**Primeiro ponto.** «Destino confirmado» (em «Auditoria de 2026-12-01»): fecha o
envio para um impostor. Já não é provisório: é metade da camada local abaixo.

#### Duas camadas

1. **Local, sem administrador (o padrão).** Como a partilha rápida dos
   telemóveis: dois aparelhos confiam um no outro quando se aceitam, frente a
   frente ou por telefone, comparando o número de segurança. Quem envia confirma
   o destino («Destino confirmado»); quem recebe pergunta na primeira receção
   «aceitar este aparelho?», com o número à vista. Funciona na rede local, sem
   relay e sem família criada. No terminal, a receção de um desconhecido recusa
   e mostra o número; aceita-se com `--aceitar "<número>"`.
2. **Família, gerida.** Uma lista de membros assinada pelos administradores.
   Quem está na lista é aceite por todos os membros sem aceitação local. É o que
   permite gerir à distância e, com o relay (S8), usá-lo fora de casa.

**A revogação ganha sempre.** Uma revogação assinada por um administrador
sobrepõe-se à aceitação local: um telemóvel roubado e revogado deixa de ser
aceite também por quem o tinha aceitado à mão. As impressões revogadas
guardam-se **para sempre** depois de vistas e nunca expiram com a lista. Só a
**concessão** expira.

#### Papéis

- **Raiz.** Uma chave Ed25519 que **só existe em papel**. Ao criar a família, a
  app gera-a, mostra-a como código para imprimir ou escrever (32 bytes em grupos
  legíveis, com controlo de erros; formato a fixar), confirma que ficou guardada
  pedindo parte dele, e apaga-a do aparelho. Nomeia e retira administradores.
  Usa-se só para recuperar.
  - **Também em ficheiro, mas sempre cifrado** com uma palavra-passe (a app
    sugere uma gerada, 5 a 6 palavras ao acaso, e recusa as fracas); nunca em
    claro. Quem roubar o ficheiro pode tentar adivinhá-la com tempo e sem
    limite, daí a exigência. A app recomenda guardá-lo numa pen fora do
    computador e avisa contra pastas sincronizadas com a nuvem (não o consegue
    impedir). Recuperar: abrir o ficheiro e escrever a palavra-passe, o mesmo
    que escrever o código do papel.
  - Esta palavra-passe não é a «da família» recusada abaixo: só protege o teu
    ficheiro e só tu a sabes. Esquecê-la torna o ficheiro inútil, por isso o
    papel continua recomendado como segunda cópia.
- **Administradores, de 1 a 3.** Cada um assina com uma chave de administração
  própria, gerada no seu aparelho e separada da identidade do aparelho.
  Inscrevem e revogam membros. A app sugere, sem obrigar, um segundo
  administrador.
- **Membros.** Aparelhos inscritos.
- **Convidados** (S9): não são membros.

**Retirar um administrador:**

- Por outro administrador: pedido assinado, com **espera de 48 h** (com teste).
  Todos os administradores são avisados e o visado pode cancelar **em qualquer
  altura**, também depois das 48 h. É uma **saída negociada**: serve para quem
  sai de acordo, ou para quem não está a usar o aparelho. **Contra a vontade do
  visado, só a raiz retira** — também um administrador desonesto ou um aparelho
  de administração roubado (que pode sempre cancelar o pedido).
- Pela raiz: **na hora**, sem espera. É o caminho para um telemóvel roubado ou um
  computador avariado: num aparelho novo, com o código em papel, retira-se o
  administrador perdido e nomeia-se o aparelho novo.
- **O último administrador nunca se retira** (o Tailscale passou a impedir o
  mesmo depois de um cliente ficar com a rede congelada).
- Não há palavra-passe da família: todos os administradores a saberiam (não
  trava nenhum deles) e qualquer coisa derivada dela guardada no relay deixava
  quem o comprometesse adivinhá-la com tempo e tornar-se administrador.

#### A lista

Conteúdo: identificador da família, chave pública da raiz, administradores
(nomeados pela raiz), membros (impressão completa, nome, permissões),
revogações, validade e o registo de ações (abaixo). Cada alteração é assinada
por quem a faz.

- **Junta-se, não se substitui.** Dois administradores podem alterar ao mesmo
  tempo. Ficar com a versão mais alta perderia uma das alterações; por isso as
  listas juntam-se: concessões somam-se, revogações somam-se e a revogação ganha
  à concessão do mesmo aparelho. Juntar é comutativo e idempotente (teste com as
  duas ordens).
- **Validade escolhida pelos administradores, dentro da lista assinada:** 30, 90
  (por omissão) ou 365 dias, ou «nunca». Nunca é definição de cada aparelho:
  um aparelho roubado punha-se em «nunca». «Nunca» mostra o aviso de que a
  revogação passa a depender de os outros aparelhos se ligarem.
- **Conta-se a partir de quando o aparelho a recebeu**, não por datas. Assim nem
  o relógio de quem assina nem uma hora errada no aparelho contam; só um salto
  para trás contaria, e o aparelho guarda o maior instante que já viu e nunca
  desconta (no Android há ainda o tempo desde o arranque).
- **Renova-se sozinha:** cada contacto com um membro com a lista em dia (e, no S8,
  com o relay) recomeça a contagem. Quem raramente abre a app não precisa de o fazer.
- **Ao expirar:** os membros que só eram aceites pela lista deixam de o ser; a
  aceitação local continua; as revogações continuam. Não há escolha entre fechar
  e degradar: degrada-se por desenho.
- **Registo de ações:** quem inscreveu, revogou, nomeou ou retirou quem, e quando
  (pelo relógio de quem assina, só para mostrar). Visível a todos os
  administradores; torna visível um administrador desonesto.

**Desenho da lista (2026-12-02, ramo `lista-assinada`).**

*Forma.* A lista **é** o registo de ações: um conjunto de atos assinados. Cada
ato leva `corpo` (JSON: família, ordem, quando, ação) e `autor` (chave Ed25519
pública), e a assinatura cobre `"pombo-familia-v1\0" ‖ corpo` tal como viaja —
não é preciso serialização canónica, porque os bytes assinados são os que se
guardam. A família identifica-se pela chave pública da raiz; o corpo repete-a,
para um ato de uma família não servir noutra. A identidade de um ato é o
BLAKE3 de autor e corpo. Ações:

- `nomear` (administrador), assinada pela raiz. Retirar é do ramo dos
  administradores.
- `inscrever` e `revogar` (impressão digital completa do aparelho, e nome para
  mostrar), assinadas por um administrador nomeado.
- `validade` (30, 90, 365 dias ou nunca; outro valor invalida o ato), assinada
  por um administrador.

*Junção.* União de conjuntos: comutativa, associativa e idempotente por
construção. O estado deriva dos atos: membro = inscrito e não revogado (a
revogação ganha); validade = a do ato com maior `ordem`, desempatada pela
identidade do ato. A `ordem` é um relógio de Lamport (1 + a maior que o autor
viu); `quando` é a hora de quem assina, só para mostrar.

*Validação.* Um ato vale se a assinatura confere (`verify_strict`), se é desta
família e se o autor pode fazer aquela ação (a raiz nomeia; os nomeados fazem
o resto). Uma lista que **chega** com um só ato inválido recusa-se inteira e a
nossa fica como estava. Ao **ler do disco** guarda-se o que valer, para um
ficheiro tocado não levar as revogações todas.

*Validade, contada no aparelho.* Guarda-se quando a lista foi recebida ou
renovada, pelo relógio do aparelho, e o maior instante já visto; o «agora» é o
maior dos dois, por isso um relógio atrasado não estica a validade (adiantado,
encurta-a — o lado seguro). Por omissão, 90 dias. Expirada, os inscritos
deixam de ser aceites por ela; as revogações continuam. Renovar é chamado pela
troca de listas (ramo da inscrição) e pelo relay (S8), e só vale com um par que
seja membro desta lista, em dia; entrar (`seguir`) só sem família e com uma
lista que tenha administrador; juntar nunca renova. O tempo desde o arranque
do Android fica por fazer.

*Revogações para sempre.* Nenhum ato se apaga: a junção só acrescenta. A
revogação sobrepõe-se à aceitação local nos dois sentidos: quem recebe recusa
com o código `revogado`; quem envia não cifra para um destino revogado, mesmo
confirmado à mão. Um membro dentro da validade passa sem comparação nos dois
sentidos: o administrador comparou ao inscrever.

*O que cada lado observa:*
- quem recebe de um revogado: nada no ecrã, só a recusa por código; o revogado
  vê «este aparelho foi revogado pela família»;
- quem envia para um revogado: o envio falha antes de abrir transferência, com
  o mesmo texto do lado de quem envia;
- quem recebe de um membro: recebe sem pergunta, como de um aceite;
- lista expirada: os membros voltam a ser desconhecidos, perguntados como tal.

*Falhas:*
- a gravação falha ao juntar: a memória fica como estava (grava-se primeiro);
- lista de outra família: recusada;
- ficheiro ilegível: sem família (a aceitação local continua; as revogações só
  voltam quando um membro as trouxer) — fica escrito, não escondido;
- dois administradores mudam a validade ao mesmo tempo: os dois lados escolhem
  a mesma, pela regra acima;
- inscrever e revogar o mesmo aparelho ao mesmo tempo: fica revogado.

*Pré-mortem:* se a ligação morrer a meio de uma troca, cada lado fica com a sua
lista ou com a junção inteira — juntar é um passo só, em memória e em disco.

**Como ficou.** `core/src/familia.rs` (atos, `Lista`, junção, validação, quem
pode o quê) e `rede/src/familia.rs` (`familia.json`, validade, relógio que não
recua). `Aceites` e `Destinos` ouvem a lista (`com_familia`); o CLI e a app
carregam-na. Novo código no fio: `revogado` (403). Testes: junção nas duas
ordens e repetida, revogação contra inscrição simultânea, atos de quem não
pode, um ato estragado recusa a lista (e ao ler do disco fica o resto), ato de
outra família, ação de versão mais nova, expiração com relógio para trás e ao
reabrir, e na rede: membro sem pergunta, revogado recusado mesmo aceite,
destino revogado sem oferta. Verificado em loopback; a lista ainda não chega a
aparelho nenhum (não há como criar a família), por isso nada disto foi visto
entre máquinas.

*Neste ramo não entram:* criar a família e guardar a raiz (ramo da raiz),
retirar administradores e o limite de três (ramo dos administradores), a troca
de listas e a inscrição (último ramo). A lista lê-se de `familia.json`, na
pasta de dados.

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

#### Administradores (desenho, 2026-12-03, ramo `administradores`)

Decidido com o dono (2026-12-03): as 48 h contam-se em cada aparelho; o
cancelamento do visado vale sempre; um administrador retirado deixa a valer só
os atos dele que quem o retirou conhecia.

*Ações novas* (assinadas, na mesma lista; uma versão anterior guarda-as como
desconhecidas e passa-as adiante):
- `retirar { admin, nome, mantem }`, pela raiz: vale na hora e para sempre (a
  mesma chave não volta; nomeia-se outra).
- `pedir_retirada { admin, nome, mantem }`, por um administrador: vale quando
  **este aparelho** o viu há 48 h e não há cancelamento.
- `cancelar_retirada { pedido }`, pelo visado ou pela raiz: anula o pedido,
  **em qualquer altura** — também depois das 48 h, e então o administrador
  volta. É a única regra que dá o mesmo resultado em todos os aparelhos sem um
  relógio comum. Para tirar alguém contra a vontade, ou um aparelho roubado,
  usa-se a raiz.

`mantem` é a lista dos atos do visado que continuam a valer: os que quem
retira tinha quando assinou. Os outros, incluindo os que ele assine depois com
uma ordem antiga, ficam na lista (a junção é união) mas não contam: um ladrão
com a chave de um administrador retirado não inscreve nada.

**Exceção, as revogações (decidido a 2026-12-03, achado D3 da revisão):** as
revogações de quem alguma vez esteve em funções contam sempre, com ou sem
`mantem`. Sem isto, um administrador desonesto pedia a retirada de outro com
`mantem` vazio e desfazia-lhe as revogações: um aparelho roubado voltava a
ser membro se o visado não estivesse lá para cancelar. O preço: uma chave de
administrador roubada revoga mesmo depois de retirada (a ordem é de quem
assina, e não separa o antes do depois); quem foi revogado assim volta com
outra identidade. Revogar a mais custa disponibilidade; desfazer uma revogação
custava segurança.

**Limite ao preço (decidido a 2026-12-03, revisão do painel; desfeito na
revisão da inscrição, no mesmo dia — ver «Revisão da inscrição»: o preço
voltou a ser o de cima):** os atos de
retirada levam `alcance`, os aparelhos (membros e revogados) que quem retira
conhecia ao assinar. Uma revogação de uma chave já retirada só conta contra
esses: a chave roubada não revoga quem se inscreveu depois de ela sair. Contra
quem já lá estava continua a contar (não se sabe se veio antes ou depois). Uma
lista anterior sem `alcance` lê-se vazia: a chave retirada deixa de revogar
alguém, o que só desfaz revogações dessa chave assinadas *depois* da saída — as
de antes estão no `alcance` de quem a retirou, se as conhecia.

*Quem é administrador* (deriva da lista e dos pedidos cumpridos neste
aparelho): os nomeados pela raiz, menos os retirados pela raiz; depois, os
pedidos cumpridos e não cancelados aplicam-se por ordem (`ordem`, identidade):
salta-se um pedido cujo autor já não é administrador e **um que deixasse a
família sem administradores** (o último nunca sai, nem pela raiz). No fim,
contam os três primeiros por ordem de nomeação. Validar um ato continua a
pedir só que o autor tenha sido nomeado: a lista junta-se sem depender do
relógio; o estado é que muda.

*Onde se conta o tempo.* No `familia.json`, `pedidos_vistos` guarda, para cada
pedido, o instante (do relógio que não recua) em que este aparelho o viu pela
primeira vez. Um ficheiro de uma versão anterior, sem isso, conta os pedidos a
partir de agora (o lado seguro).

*Ao assinar* recusa-se o que não faria nada: nomear um quarto administrador,
retirar o último, pedir a retirada de quem não é administrador, cancelar um
pedido que não é contra quem cancela.

*Terminal:* `pombo familia nomear` (com a raiz: nomeia este aparelho; é a
recuperação de um aparelho de administração perdido), `pombo familia retirar
NOME` (pedido, como administrador) ou `--raiz` (na hora), `pombo familia
cancelar` (os pedidos contra este aparelho; com `--raiz NOME`, contra outro), e
o `estado` mostra os pedidos e quanto falta.

*O que cada lado observa:*
- quem pede vê «pedido; vale daqui a 48 h se ninguém cancelar»;
- o visado, ao ver a lista com o pedido, vê-o no `estado` (o aviso na app é do
  painel) e pode cancelar;
- os outros aparelhos contam as suas 48 h desde que o veem; até lá o visado
  continua a administrar;
- retirado, os atos dele fora de `mantem` deixam de contar em cada aparelho
  que já cumpriu a espera.

*Falhas:*
- dois administradores pedem a retirada um do outro: aplicam-se por ordem e o
  segundo salta-se (não pode deixar a família sem administradores);
- um aparelho cumpre a espera antes de outro: durante essa diferença discordam;
  quando ambos cumprem, concordam;
- o cancelamento chega depois de o pedido valer: o administrador volta, e os
  atos dele contam outra vez;
- a gravação falha ao assinar: nada muda (grava-se primeiro).

*Pré-mortem:* se a ligação morrer a meio de uma troca, cada aparelho fica com
a sua lista ou com a junção inteira; um pedido visto só por um lado começa a
contar no outro quando lá chegar.

*Fica de fora:* fazer chegar a lista aos outros aparelhos (ramo da inscrição);
o aviso no ecrã (painel).

**Como ficou (2026-12-03, ramo `administradores`).** `core`: ações `retirar`,
`pedir_retirada`, `cancelar_retirada`; `Lista::{administradores, membros,
revogados, pertenca, dias_de_validade}` recebem os pedidos cumpridos
(`Cumpridos`); `pedidos`, `atos_de`, `porque_nao` (o que assinar não faria);
`MAXIMO_DE_ADMINISTRADORES`. `rede`: `pedidos_vistos` no `familia.json`,
`ESPERA_DA_RETIRADA`, `Familia::{assinar, cumpridos, falta}`,
`gravar_administracao`. Terminal: `pombo familia {nomear, retirar, cancelar}` e
o `estado` com os pedidos. Testes: a raiz retira na hora e o que o retirado
assina depois (mesmo com ordem antiga) não conta; a chave retirada não volta;
o pedido só vale cumprido, e o cancelamento do visado vale mesmo depois, com
os atos dele de volta; pedidos cruzados não deixam ninguém sem
administradores, nem a raiz retira o último; um quarto nomeado não
administra; a espera conta-se neste aparelho, sobrevive a reabrir e, para um
pedido que chega tarde, começa quando chega; as ações novas juntam-se nas
duas ordens. `scripts/familia.sh` faz o percurso com dois aparelhos na mesma
máquina, passando a lista por cópia. Verificado em loopback e só nesta
máquina; a lista não viaja ainda entre aparelhos.

**Revisão de `administradores` (2026-12-03), corrigida no ramo `painel`.** Sem
quebra criptográfica. Corrigido:
- *D1 (alta):* o pedido de retirada decide-se com os três em funções
  **naquele instante**. Um quarto nomeado, ou alguém que voltou a ser quarto
  depois de outro cancelar, não pede nem sofre retiradas. Antes, a vista
  cortava para três só no fim, e o quarto retirava alguém e entrava; o
  terminal recusava, mas a lista assinada aceitava. Testes: quarto autor,
  pedido contra o quarto, despromoção depois de um cancelamento; a mutação
  que tira a verificação do autor passa a ser apanhada.
- *D2:* a espera de um pedido que chega no ficheiro grava-se ao abrir; já não
  recomeça a cada arranque.
- *D3:* as revogações sobrevivem sempre à retirada (ver acima).
- *D4:* a ordem satura em vez de dar erro: um ato com a ordem no fim já não
  congela a lista (nem a raiz conseguia assinar).
- *D5:* `nomear` assina a lista antes de gravar a chave: uma falha a meio já
  não deixa uma chave órfã, nem por cima de uma antiga.
- *D6:* `disco::ler_com_limite` só abre ficheiros normais: um FIFO no
  `familia.json` ou no `administracao` já não prende.
- *D7:* `pombo familia reparar` guarda o `familia.json` tal como está ao lado
  e grava só os atos que valem. O aviso diz como sair.

#### Painel da família na app (desenho, 2026-12-03, ramo `painel`)

Uma aba nova, **Família**. A lógica fica na `rede` (como o resto: a app e o
terminal só diferem no que mostram): `familia::Painel` é o retrato para
mostrar — validade, administradores, pedidos e quanto falta, membros,
revogados, registo de ações, se este aparelho administra e o problema do
`familia.json` — e as ações (nomear este aparelho, pedir ou fazer a retirada,
cancelar, revogar, mudar a validade) passam a funções da `rede` que o terminal
também usa. O `pombo familia estado` passa a mostrar o `Painel`; `pombo
familia registo` mostra o registo; `revogar` e `validade` entram no terminal.

*Ecrãs:*
- **Sem família:** o que é, e «Criar família». Criar mostra o código (14
  grupos numerados) e o aviso; «Já o escrevi» pede dois grupos ao acaso;
  depois, opcional, «Guardar também num ficheiro cifrado» (palavra-passe
  sugerida ou escolhida, escrita duas vezes). A fundação vive no Rust entre os
  passos; desistir larga-a e não fica nada.
- **Problema no `familia.json`:** aviso no topo da app e na aba (o L11).
- **Com família:** validade; administradores (este aparelho marcado); pedidos
  com as horas que faltam; membros; revogados; registo. Quem administra vê os
  botões: pedir a retirada, revogar (em dois toques: é para sempre), validade,
  cancelar um pedido contra si. Com a raiz (código escrito, ou ficheiro e
  palavra-passe): nomear este aparelho, retirar já, cancelar um pedido.

*A raiz e os ficheiros na app.* O código e a palavra-passe passam pela ponte
(são texto pequeno; os bytes de ficheiros continuam a não passar). O Rust
abre os seletores — o diálogo do sistema no desktop, o seletor do Android no
Android — e lê ou grava ele próprio: ler o ficheiro da raiz guarda-o no Rust
até à palavra-passe chegar; gravar escolhe o sítio **antes** de criar a
família, cria, e só então escreve (no Android, se criar falhar, apaga o
documento vazio que o seletor criou).

*O que cada lado observa:* só este aparelho. Os outros sabem das mudanças
quando a lista lhes chegar (ramo da inscrição); o painel di-lo.

*Falhas:*
- desistir a meio da criação, ou fechar a app: a fundação perde-se, nada
  gravado (como no terminal);
- o seletor de gravar cancelado: pergunta-se antes de criar, por isso nada
  muda; o ficheiro escolhido já existe (desktop): recusa-se, nada muda;
- a escrita do ficheiro falha depois de criar: a família existe, diz-se que o
  papel vale e que o ficheiro não ficou;
- a raiz é de outra família, ou a palavra-passe está errada: diz-se, nada muda;
- uma ação que não faria nada: a mensagem do `porque_nao`, nada muda.

*Fica de fora:* inscrever aparelhos e fazer a lista chegar aos outros (ramo da
inscrição); exportar a raiz de papel para ficheiro na app (o terminal faz).

**Como ficou (2026-12-03, ramo `painel`).**
- `rede::painel`: `Painel` e as ações (`nomear_este`, `retirar`,
  `cancelar_pedidos`, `revogar`, `mudar_validade`, a raiz do papel ou do
  ficheiro, a leitura com limite do ficheiro). O terminal passou a usá-las;
  `pombo familia revogar`, `validade` e `registo` são novos.
- O `porque_nao` recusa também a validade fora das opções ou igual à atual, e
  revogar ou inscrever um aparelho já revogado.
- A app: aba Família (`ui/src/lib/Familia.svelte`) e `ui/src-tauri/src/familia.rs`;
  o problema do `familia.json` fica à vista em todas as abas. Revogar pede dois
  toques. Sair da aba larga a família a nascer e o ficheiro da raiz escolhido.
- `scripts/conduzir.py` conduz a app por WebDriver (`tauri-driver` com o
  `WebKitWebDriver`), numa pasta de dados de ensaio: carrega em botões pelo
  texto, escreve, lê o ecrã. Corre no `testar.sh` quando há ecrã. Ensaia criar
  (grupo errado recusado, o código sai do ecrã), a validade, o registo e o
  aviso de um `familia.json` estragado.
- *Onde está provado:* desktop Linux, numa só máquina, build debug. O seletor
  de gravar e de abrir (diálogo nativo e o do Android) não se conduz por
  WebDriver: o caminho com ficheiro cifrado na app só está compilado (também
  para Android), não ensaiado. Fica para os aparelhos.
- *De passagem, uma corrida no cancelamento de uma oferta ainda sem blocos:*
  com o botão carregado e o ciclo da oferta por o ver (fatias de 100 ms), o
  `PUT` dos blocos que chegasse nesse intervalo levava o 409 com quem envia a
  mandar o corpo; a ligação caía-lhe antes de o ler, e concluía «falhou». O
  `blocos` passa a anunciar (e a entregar o aviso assinado) antes de
  responder. O teste `cancelar_reflete_nos_dois_lados_pelo_canal` falhava
  cerca de 1 vez em 10–15; depois, 80 em 80 (loopback).

**Revisão de `painel` (2026-12-03), corrigida no ramo `inscricao`.** Sem
quebra criptográfica. Decidido com o dono: as 48 h são uma saída negociada (o
texto mudou, o protocolo não) e as revogações de um retirado limitam-se ao
`alcance` (ver «Administradores»; o `alcance` saiu na revisão seguinte).
Corrigido:
- *P1 (maior):* app e terminal no mesmo `familia.json` já não perdem atos um do
  outro. Ao ler, a `Familia` vê se o ficheiro mudou (tamanho, data, inode) e
  junta-o ao que tem; se a memória tinha atos que o disco não, regrava-o. A
  escrita faz-se com uma tranca (`familia.trava`) e junta primeiro o disco, se
  mudou. Teste com duas instâncias no mesmo ficheiro.
- *P2:* o `quando` mostrado limita-se a 31-12-9999 e a data na interface dá
  «?» se não se formatar (um `u64::MAX` assinado partia a aba).
- *P3:* o painel deixou de ser quadrático (revogados por conjunto, pedidos
  calculados uma vez) e leva só as 200 linhas mais recentes do registo, com o
  total; a vista lê-se fora da thread da janela. 10 000 revogações: abaixo de
  3 s em debug (teste).
- *P4:* «expirada» à vista na app e no terminal, com o que a faz voltar.
- *P5:* «Reparar» também na app, no cartão do problema.
- *P6:* no Android, o ficheiro da raiz relê-se depois de escrito; se falhar ou
  não conferir, apaga-se. *Compilado (clippy para arm64), não provado em
  aparelho.*
- *P7:* um pedido cujo autor ou visado saiu, ou que deixaria o último, diz «já
  não se aplica» e não conta horas.
- *P8:* «Nunca» mostra o aviso, na app e no terminal.
- *P9:* a reserva vê-se, e a raiz retira-a antes de entrar.
- *P10–P12:* revogar avisa que não retira a chave de administração e nomeia o
  aparelho; o segundo toque desarma com outra ação ou ao fim de 8 s; o
  terminal escolhe por chave sem duplicados; plurais.
- *P13:* o `conduzir.py` compila a app com a interface embutida, em vez de
  carregar a de quem estiver na porta do Vite.
- *P14:* `quick-xml` atualizado (`cargo update -p plist`).
- *P16, P17:* testes da chave que não grava depois da lista e do cancelamento
  pela raiz.

#### Entrar na família

No S7, em pessoa ou por telefone: o aparelho novo mostra um QR ou o número; o
administrador confirma, assina a inscrição e entrega a lista, que o aparelho
passa a seguir (fixa nesse momento a chave da raiz). O convite à distância por
link ou código é do S9.

**Reinstalar a app cria uma identidade nova.** O aparelho volta a ser
convidado, e a app sugere ao administrador revogar a antiga.

#### Inscrição, troca de listas e renovação (desenho, 2026-12-03, ramo `inscricao`)

Decidido com o dono: inscrição em pessoa pelo **número de segurança** (o QR
fica para o convite à distância, no S9); as listas trocam-se **a cada
transferência**; a validade renova-se com **presença de um administrador**.

*Inscrever (caminho feliz).* O aparelho novo N está ligado, sem família. No
aparelho A de um administrador: «Inscrever um aparelho» lista os da rede (os
do ecrã de dispositivos); escolhe-se N. A vai buscar a identidade de N
(`/identidade`, conferida com a impressão digital do anúncio) e mostra o
número de N; compara-se com o que N mostra nas Definições. «São iguais»: A
assina `inscrever` (com a chave de administração) e manda a N um **convite**,
`POST /familia/convite`, com a lista, a identidade de A e a assinatura de A
(identidade) sobre `"pombo-convite-v1\0" ‖ sha256(lista) ‖ impressão de N`
(desde a revisão da inscrição, também a da chave de administração de A, que
tem de estar em funções).
N confere a assinatura, que a lista tem uma inscrição de N que vale, e que N
não está noutra família; mostra «A convida este aparelho para a família
<início da raiz>» com o **número de A**, para comparar, e responde 202. N
aceita: segue a lista e **fixa a raiz** (`familia-raiz`, ao lado). No
terminal, `pombo receber` recusa convites e mostra o número;
`--entrar "<número de A>"` aceita o convite desse aparelho.

*O que cada lado observa:* A vê «convite entregue; aceita no outro aparelho»
(202), e N já está na lista de A. N vê o cartão do convite; depois de aceitar,
a aba Família com a lista. Se N recusar, ou nunca responder, fica inscrito na
lista de A sem ter entrado: A vê-o como membro e pode revogá-lo. Para N, um
convite recusado não deixa nada.

*Falhas do convite:*
- N não responde, ou a ligação cai antes do 202: A diz que o convite não
  chegou; a inscrição fica na lista de A (repetir não assina outra vez, o
  `porque_nao` vê-a; reenvia-se o convite).
- N já está numa família: 409 `ja_em_familia`; A di-lo.
- Assinatura que não confere, lista sem inscrição válida de N, ou lista sem
  administradores: 403 `assinatura_invalida` (não se criou um código à parte);
  N não mostra nada.
- Convite repetido: o cartão de N é um por aparelho que convida (substitui).
- N aceita depois de A ter revogado N noutra cópia: N segue a lista que tem;
  a revogação chega na troca seguinte e corta.

*Fixar a raiz (fecha o L7).* Ao entrar (aceitar o convite) ou ao criar,
grava-se `familia-raiz` com a chave pública da raiz. Ao abrir, um
`familia.json` de outra raiz não se segue e dá o problema de sempre (como já
faz com a chave de administração). A troca e os convites de outra raiz
ignoram-se.

*Trocar listas.* Depois de um envio que acabou bem, quem enviou faz
`POST /familia/troca` ao destino com a sua lista; o destino junta-a se for da
mesma raiz e responde com a sua; quem enviou junta a resposta. A junção é
união de atos assinados, conferidos um a um: não precisa de saber quem
manda. Quem não tem família, ou é de outra, responde 204 e não junta nada.
*Privacidade:* responde-se com a lista a quem apresentar uma lista da mesma
raiz — qualquer aparelho que já tenha sido da família. Fica escrito.

*Renovar (fecha o L1).* A validade recomeça quando entra, por troca ou por
assinatura própria, um **ato novo que conta** assinado pela raiz ou por um
administrador em funções. O contacto com um membro, sozinho, já não renova.
Os aparelhos de administração assinam um ato `presenca` quando o último seu
tem mais de 7 dias (pelo relógio de quem assina; ao arrancar e antes de cada
troca). Uma família parada renova-se assim enquanto um administrador ligar o
aparelho; um revogado noutro lado não renova ninguém.

*Pré-mortem (se a ligação morrer agora):* a meio da troca, cada lado fica com
a sua lista ou com a junção completa (aplica-se de uma vez); a troca é depois
da transferência, que já acabou e não muda. A meio do convite: N não mostra
nada ou mostra o cartão; A não sabe e diz que não chegou; repete-se.

*Fica de fora:* o QR e o convite à distância (S9); a troca sem transferência
(periódica, com quem se vê na rede); o aviso «revogado; N de M aparelhos já
sabem» precisa de saber o que os outros têm, e fica para o S8 (relay).

**Como ficou (2026-12-03, ramo `inscricao`).**
- `core`: ato `presenca` (só de nomeados; a raiz não precisa), que não muda o
  estado e não aparece no registo do painel. `Lista::renova(novos, cumpridos)`
  diz se algum ato novo conta e é da raiz ou de um administrador em funções;
  `Lista::ultima_presenca`, `Lista::ids`.
- `rede::familia`: `juntar` e `assinar` renovam só por `renova`; o `renovar`
  por contacto saiu (L1 fechado). `presenca(caminho_admin)` assina quando a
  última tem 7 dias ou mais. `seguir` grava `familia-raiz` antes da lista, e
  `carregar` confere-a como já conferia a chave de administração (L7 fechado
  para quem entra por convite; quem já seguia uma lista sem pino só a fixou a
  partir da revisão seguinte, no primeiro arranque).
- `rede::protocolo::ListaEntregue`: a lista, a identidade de quem a entrega e
  a assinatura sobre domínio (`pombo-convite-v1\0` ou `pombo-troca-v1\0`) ‖
  impressão de quem recebe ‖ lista. Um convite não serve de troca, nem para
  outro aparelho. Recusa nova `ja_em_familia` (409).
- `rede::troca`: `conferir_convite`, `atender_troca`, `convidar`, `trocar`,
  `aceitar`, `identidade_em`. **Mais apertado do que o desenho:** a troca
  também é assinada, e só se responde e junta quando quem pede é membro da
  lista de quem responde; um revogado leva 403 `revogado`, quem está fora 204.
  Assim um ex-membro não tira listas frescas.
- Servidor: `POST /familia/convite` (202, e `Evento::Convite`) e
  `POST /familia/troca` (200 com a lista ou 204); `servir_em_familia`.
- CLI: `pombo familia inscrever <destino> [--confirmar N]` (sem número mostra-o
  e sai com 3; já numa família, 5); `pombo receber --entrar "<número>"`;
  troca depois de cada envio bem-sucedido; presença ao arrancar o `receber`.
- App: cartão do convite na aba Família (aceitar/recusar; em memória, um por
  quem convida, até 8), «Inscrever um aparelho» com os aparelhos à vista e o
  número a comparar; troca no fim de cada lote de envios; presença ao arrancar.
- Testes: `core` (renovar só com atos de quem administra; presença de
  retirado não renova), `rede::familia` (presença semanal, renovar quem a
  recebe, pino), `rede::troca` e `rede/tests/convite.rs` (dois servidores em
  loopback: convite, aceitar, convite repetido, troca nos dois sentidos,
  revogado sem troca), `scripts/familia.sh` (dois `pombo` em loopback) e
  `scripts/conduzir.py` (um `pombo` administrador convida a app, que aceita
  pelo cartão).
- **Onde está provado:** só em loopback, nesta máquina, com a app em debug.
  Entre máquinas fica para a validação.
- **Por fazer, sabido:** a sugestão de revogar a identidade antiga quando um
  aparelho reinstalado volta a entrar; o aviso de lista a expirar aos
  administradores; os convites da app perdem-se ao fechá-la. No terminal,
  correr `pombo familia …` com um `pombo receber` aberto na mesma pasta de
  dados deixa o recetor com a lista antiga em memória, e a próxima troca dele
  grava-a por cima — fechar o recetor antes (vai para as arrumações).

#### O que cada lado observa

- **Quem envia** a um desconhecido não abre transferência nenhuma: vê o número
  para comparar.
- **Quem recebe** de um desconhecido vê «aceitar este aparelho?» com o número; de
  um membro, recebe sem pergunta; de um revogado, recusa sempre.
- **O revogado** recebe uma recusa por código («revogado»), que mostra como
  texto na sua língua.
- **O administrador** vê «revogado; N de M aparelhos já sabem».
- **Quem entra** vê o pedido, o número e um botão; os textos destes ecrãs escrevem-se
  antes do código.
- **Lista prestes a expirar:** aviso aos administradores 30 dias antes.

#### Pré-mortem

- O revogado está desligado: não interessa, quem o recusa são os outros.
- Dois membros só na rede local, sem a lista nova: aceitam o revogado até a
  revogação lhes chegar por qualquer membro que a tenha. A validade limita a
  concessão; a aceitação local feita antes da revogação também cai quando ela
  chega.
- A ligação cai a meio da troca de listas: cada lado fica com a sua ou com a
  junção completa, nunca a meio (a junção aplica-se de uma vez).
- Um administrador e a raiz perdem-se juntos: a família recria-se e os aparelhos
  voltam a emparelhar. Quem roubar o papel é raiz: guarda-se como um passaporte.
  O ficheiro roubado só vale com a palavra-passe.
- Relógio do aparelho muito errado: não afeta a validade (conta-se por duração);
  só o registo mostra horas erradas.

**O que a revogação não faz.** Não apaga ficheiros já recebidos. A ordem «apaga a
identidade» só é cumprida se o aparelho ainda correr a app verdadeira; num
aparelho comprometido não há garantia. A proteção real é os outros recusarem.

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

#### Revisão da inscrição: o que muda (desenho, 2026-12-03, ramo `arrumacoes`)

Decidido com o dono (2026-12-03), depois da revisão de `inscricao`: sai o
`alcance` (volta a D3 inteira); o convite passa a ser assinado também pela
chave de administração; a troca de listas passa a ser também periódica, na
rede local; a família só se usa depois da reinstalação única (a lista não
ganha versão).

*Sem `alcance`.* As revogações de quem esteve em funções contam sempre (D3).
O `alcance` era escolhido por quem retira: uma cópia atrasada desfazia uma
revogação, e um `familia.json` de antes perdia-as todas. O preço volta a ser o
já aceite: uma chave retirada e roubada revoga também aparelhos inscritos
depois, e esses voltam com outra identidade. Um ato do ramo `inscricao` com o
campo lê-se na mesma (o campo ignora-se).

*Convite assinado pela chave de administração.* O `ListaEntregue` de um
convite leva, além da assinatura da identidade de A (que dá o número a
comparar), a chave de administração de A e a assinatura dela sobre
`"pombo-convite-admin-v1\0" ‖ impressão de N ‖ impressão de A ‖ lista`. N
confere as duas, e que essa chave está **em funções** na lista que chegou. O
cartão mostra o nome de A, «administrador <nome na lista>», o início da raiz
da família e o número de A. Um ex-membro sem chave já não põe um cartão.
*(A revisão de `arrumacoes` mostrou que um retirado com uma cópia de antes, e
um aparelho de administração revogado com a chave ainda em funções, punham;
o segundo fecha-se, o primeiro diz-se e avisa — ver «Revisão de
`arrumacoes`».)* Um convite sem esta assinatura é
`assinatura_invalida` (não há apps em uso que falem o formato antigo). A troca
continua assinada só pela identidade (é entre membros).

*Inscrever só depois do «sim» (sem membro fantasma).* A assina a inscrição
numa **cópia** da lista e manda o convite com ela; só grava a cópia na sua
lista com o 202. Com 409 `ja_em_familia`, ou sem resposta, a lista de A fica
como estava.
- *O que cada lado observa:* com 202, A vê «convite entregue» e N já está na
  lista de A; com 409, «esse aparelho já está noutra família» e nada mudou;
  sem resposta, «não chegou» e nada mudou.
- *Pré-mortem:* se a ligação morrer depois de N receber e antes de A ler o
  202, N tem o cartão e A não gravou. Se N aceitar, a lista de N tem a
  inscrição. *(Isto era falso: A respondia 204 a quem não tinha como membro.
  Corrigido na revisão de `arrumacoes`: A junta a lista de N se ela o fizer
  membro.)* Se A reenviar
  antes disso, assina outra inscrição igual: a lista fica com duas, e N é
  membro na mesma.

*Troca periódica na rede local.* A app e o `pombo receber` trocam listas com
os membros que veem na rede: 30 s depois de arrancar e depois a cada 10
minutos. Cada volta procura no mDNS (3 s), e para cada aparelho anunciado vai
buscar a identidade, confere-a com a impressão curta do anúncio e, se for
membro da lista deste aparelho, troca (como depois de um envio).
- *O que cada lado observa:* nada à vista; as listas juntam-se dos dois lados.
  Uma revogação chega em casa, a quem estiver ligado, em até 10 minutos (mais
  a volta seguinte de quem a recebeu), numa rede sem adversário. *(Com
  anúncios hostis a volta podia durar minutos; a revisão de `arrumacoes` pôs
  teto e orçamento.)* Um revogado leva 403 de quem já sabe e
  não aprende nada; quem ainda não sabe aprende-o com o próximo membro
  informado que o veja. Fora de casa continua a depender das transferências
  até ao S8 (relay).
- *Falhas:* um aparelho que não responde, ou que não nos tem como membro (204),
  salta-se até à volta seguinte; nenhuma falha pára o ciclo. As trocas de um
  membro não gastam o limite por endereço; um 204 gasta uma ficha por volta.
- *Pré-mortem:* a meio de uma troca, cada lado fica com a sua lista ou com a
  junção completa, como na troca depois de um envio.

*O aparelho de cada administrador (P14).* `nomear` passa a levar a impressão
do aparelho que vai guardar a chave (`aparelho`, opcional: os atos antigos não
a têm). O painel diz qual aparelho administra quem. Revogar esse aparelho
avisa que a chave não sai com ele e aponta para «Retirar» (com a raiz, ou o
pedido de 48 h); um revogado que ainda guarde uma chave em funções fica com
um aviso por baixo dos membros. E uma chave cujo aparelho foi revogado **deixa de renovar** a
validade (as presenças dela não contam para a renovação): um aparelho de
administração roubado e revogado não mantém a família viva.

*Família só depois da reinstalação única.* A lista não tem versão; aparelhos
com binários diferentes podem discordar de quem está revogado. Nenhuma
família real existe antes da reinstalação única do fim do S7, e é aí que se
cria a primeira.

*Os outros achados* (P6–P13, O3): o convite confere-se fora do executor
(`spawn_blocking`), como a troca; a trava `familia.trava` só se abre se for um
ficheiro normal (sem seguir ligações); o `carregar` relê e junta sob a trava
antes de gravar os pedidos vistos; um membro sem pino fixa a raiz no primeiro
arranque com uma lista que vale (confia nesse ficheiro, e só nesse); aceitar
um convite só tira o cartão depois de gravar; o painel leva no máximo 500
membros (com o total); a troca depois de um envio tem 5 s e um 403 diz-se; o
`pombo familia inscrever` confere a impressão do anúncio. *(Dizia-se também
que assinar e juntar no cliente corria fora do executor; só a leitura corria.
Fica feito na revisão de `arrumacoes`. A presença ao arrancar continua
síncrona, uma vez, antes de servir.)*

**Como ficou (2026-12-03, ramo `arrumacoes`).** Verificado em loopback e com
a app em build debug numa só máquina; a troca periódica entre máquinas reais
fica para a validação do fim do S7.
- `core::familia`: sem `alcance` (`contam` volta a D3; um ato com o campo
  lê-se). `Nomear` ganha `aparelho` opcional; `Lista::aparelho_de`; `renova`
  ignora as chaves cujo aparelho foi revogado.
  `ChaveDeFamilia::assinar_mensagem` e `confere_mensagem`.
- `rede::protocolo`: `ListaEntregue::convite` e `admin: PeloAdmin` (chave e
  assinatura); `chave_de_quem_convida` confere as duas assinaturas.
- `rede::troca`: `conferir_convite` exige uma chave em funções e devolve o
  nome do administrador e o início da raiz; `convidar` assina numa cópia e só
  grava com o 202; `trocar` tem 5 s, lê a resposta fora do executor e diz o
  403; `trocar_na_rede` e `trocar_periodicamente` (30 s, depois 10 min), na
  app e no `pombo receber`.
- `rede::familia`: trava só num ficheiro normal; `carregar` grava juntando
  sob a trava (`gravar_juntando`); pino no primeiro arranque.
- `rede::painel`: `Aparelho.administra`, `membros_total` e no máximo 500
  membros (este aparelho primeiro, depois por nome).
- `rede::receber`: o convite confere-se em `spawn_blocking`.
- App: cartão do convite com o administrador e a família; aceitar só tira o
  cartão depois de entrar; etiqueta «administra», aviso ao revogar e por
  baixo dos revogados; nota dos membros cortados.
- CLI: `--entrar` e o aviso do convite dizem o administrador e a família;
  `familia inscrever` confere a impressão do anúncio (`descoberta::encontrar`);
  `revogar` escolhe da lista inteira; `estado` diz quem administra.
- `scripts/conduzir.py`: as janelas de ensaio abrem no workspace 1, em
  silêncio.
- Testes novos: convite sem a chave de administração, com uma chave
  estranha e de um retirado; convite a quem já tem família ou não responde
  deixa a lista igual; 403 na troca; troca periódica confere a impressão do
  anúncio; FIFO na trava; `carregar` não apaga um ato gravado entretanto;
  pino no primeiro arranque; chave de aparelho revogado não renova; painel
  com 601 membros.
- Fica por fazer: o ensaio da app como administrador a inscrever um `pombo`
  pelo `conduzir.py` (D-I11); a presença ao arrancar continua síncrona no
  arranque (corre uma vez, antes de servir).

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

#### Transição

Os aparelhos em uso real ficam como estão até ao fim do S7; depois há **uma
única** reinstalação (identidades novas, assinatura nova) e os vetores de
compatibilidade fixam-se nessa altura — depois do S7b (nomes em inglês) e do
S7c (envelope híbrido pós-quântico), que mudam o fio e a identidade.

Na reinstalação sai a compatibilidade que só servia os aparelhos de agora: o
401 sem código para «por aceitar» (o RFC 9110 guarda o 401 para credenciais;
passa a 403 com o código). Um teste-arame
(`o_401_antigo_sai_na_reinstalacao`) falha quando a versão do protocolo mudar.
*Feito no S7b:* a versão passou a 3, o arame disparou e o 401 saiu; quem envia
decide só pelo código.

#### Revisão de `arrumacoes`: o que muda (desenho, 2026-12-04, ramo `nucleo`)

Sem quebra criptográfica, mas dois achados maiores. Decidido com o dono
(2026-12-04): o 202 perdido fecha-se na troca, juntando quando quem entrega
passa a membro; a cópia velha de um retirado fica dita e avisada.

*O 202 perdido (P1).* Se o 202 se perder, N entra e A não grava. Até aqui, a
troca de N com A dava 204, porque A não o tem como membro. Passa a ser assim:
numa troca de quem A tem como `Fora`, A confere a lista que chegou, junta-a
numa **cópia** e vê se quem a entrega passa a membro na vista de A. Se
passar, grava e responde como a um membro. Se não, descarta e responde 204.
- É seguro porque a lista é a união de atos assinados, e a vista é a de A
  depois da união. Uma cópia velha não desfaz uma revogação. Um ato de uma
  chave retirada, assinado depois da retirada, não conta.
- *O que cada lado observa:* N vê a troca correr (200) e a lista de A chega-lhe.
  A passa a ter N como membro. Quem não passa a membro vê 204, como antes.
- *Custo:* a verificação de uma lista de alguém que não é membro. Gasta uma
  ficha do limite por endereço (abaixo), e devolve-a se passar a membro.
- *Pré-mortem:* se a ligação morrer a meio, A gravou ou não. Se não gravou, a
  troca seguinte de N repete.

*Convite de um retirado, ou de um aparelho revogado (P2).*
- `conferir_convite` passa a exigir que quem entrega (`de`) seja membro na
  lista que traz. Se a nomeação da chave diz o aparelho, tem de ser esse, e
  não pode estar revogado.
- Isto fecha o aparelho de administração revogado e a chave usada por outra
  identidade.
- *Não se fecha offline:* um administrador retirado, com uma cópia de antes
  da retirada e o próprio aparelho. N não tem a lista atual.
  - O cartão passa a dizer a data do ato mais recente da lista («lista de
    3 dez»): uma data velha é sinal.
  - N, já dentro, marca a família como **desconhecida** quando membros com
    quem troca respondem 204 e nenhum ainda respondeu 200: dois, ou o único
    outro membro se só houver um. Com o P1 fechado, um 204 quer dizer «na
    minha vista atual não és membro». Fica só em memória (desde que a app
    arrancou).
  - O painel avisa («nenhum membro reconhece este aparelho: pede um convite
    novo») e oferece **sair da família**. Sair guarda o `familia.json` e o
    pino ao lado (`.saida-<instante>`), sem apagar, e só num aparelho sem
    chave de administração desta família.

*A lista vai cifrada para quem a recebe (P3).* A impressão curta do anúncio é
pública e a `/identidade` não se autentica: um impostor com a identidade
pública de um membro recebia a lista. A lista da troca e do convite passa a ir
num envelope para a chave do destinatário: a mesma cifra das transferências,
com o domínio `pombo-lista-v1`.
- No fio: `de`, `envelope`, `selada` (em hexadecimal) e, no convite, `admin`.
- As assinaturas não mudam: são sobre a lista em claro e o destinatário. Quem
  recebe decifra e só depois confere.
- Um impostor recebe bytes que não abre. Quem recebe de um impostor não
  consegue abrir o envelope (`nao_e_para_mim`).
- `LIMITE_DA_ENTREGA` passa a 34 MiB: 16 MiB de lista, em hexadecimal.
- *Transição:* uma app de antes manda a lista em claro e a nova não a lê (400).
  Nenhuma família real existe antes da reinstalação única.

*A volta periódica com orçamento (P4).*
- Antes de qualquer pedido, só se consideram os anúncios cuja impressão curta
  é a de um membro (não revogado) da lista deste aparelho, até 16 por volta.
- As identidades buscam-se em paralelo (até 4 de cada vez), com prazo de 3 s
  cada e 30 s para a volta inteira.
- O intervalo conta-se do início da volta, e uma volta atrasada não empurra a
  seguinte.
- *O que se observa:* um anúncio mudo custa no máximo 3 s, dentro dos 30 s
  da volta. Copiar a impressão de um membro continua possível, mas já não leva
  a lista (P3).

*O limite por endereço admite à entrada (P5).*
- Uma camada antes da leitura do corpo, nas três rotas, **reserva** uma ficha.
  Sem ficha, responde 503 `cheio` com `Retry-After: 6`, sem ler o corpo.
- Devolve-se a ficha quando o pedido acaba em trabalho aceite: uma oferta de
  quem foi aceite, uma troca entre membros (ou que fica entre membros, P1).
- Uma rajada de 64 pedidos concorrentes deixa passar 10.

*Fora do executor, e sem verificar duas vezes (P6).*
- O cliente da troca e o convite assinam e juntam em `spawn_blocking` (as
  funções passam a receber `Arc<Familia>`).
- `Lista::juntar` sai logo, sem verificar nada, quando a outra não traz atos
  novos: é o caso de quase todas as trocas.

*Retoques.*
- P7: a app diz, como o terminal, que nada mudou no `JaEmFamilia`.
- P8: um nome final que seja ligação simbólica, válida ou não, passa ao nome
  seguinte.
- P9: a app revoga também por nome ou impressão, para os membros que o painel
  não mostra.
- O3: um `familia.json` que desaparece com a app aberta é regravado com a
  lista da memória (sair da família faz-se pela app ou pelo terminal, não
  apagando o ficheiro).
- O4: a troca passa a ter 5 s sem receber nada e 60 s no total, em vez de 5 s
  no total.
- O5: os revogados no painel também param em 500, com o total.
- Ficam ditos: O1 (uma nomeação de antes, sem aparelho, renova como sempre) e
  O6 (sem versão da lista; um binário de antes aceita um convite sem conferir
  a chave de administração; só existe em ensaio). O2 (FIFO ou ligação no
  lugar da trava) já estava dito. O7 (o `terminal.py` falha às vezes no
  Ctrl+C) é anterior a este ramo e fica para quando se mexer no terminal.

**Como ficou (2026-12-04, ramo `nucleo`).** Verificado em loopback, com o
`testar.sh` e com a app em build debug numa só máquina (o convite cifrado do
`pombo` para a app passa no `conduzir.py`). Entre máquinas reais fica para a
validação do fim do S7.
- `core`: `Lista::juntar` sai sem verificar quando não há atos novos;
  `Lista::mais_recente`; `seal_list`/`open_list` (domínio `pombo-lista-v1`).
- `rede::protocolo`: `ListaCifrada` (`ListaEntregue::cifrar`,
  `ListaCifrada::abrir`).
- `rede::troca`: convite e troca vão cifrados; `conferir_convite` exige que
  quem entrega seja membro e, se a nomeação o diz, o aparelho da chave;
  `atender_troca` junta a lista de quem passa a membro; `convidar` e
  `trocar` recebem `Arc<Familia>` e assinam, cifram, decifram e juntam em
  `spawn_blocking`; o cliente da troca tem 5 s de leitura e 60 s no total;
  a volta periódica filtra pelos membros (até 16), 4 de cada vez, 3 s por
  identidade e 30 s por volta, com `interval` que salta voltas perdidas;
  `Convite::atualizada`.
- `rede::familia`: `reconhecido`, `nao_me_reconhece`, `desconhecida`, `sair`
  (guarda o ficheiro e o pino ao lado); `fundir` guarda a lista da memória se
  o ficheiro desaparecer com o pino lá; depois de sair noutro processo, a
  escrita seguinte recusa-se em vez de ressuscitar a família.
- `rede::limite`: `reservar` (ver e gastar sob o mesmo trinco) e `devolver`.
- `rede::receber`: a camada `por_endereco` reserva antes do corpo (503 com
  `Retry-After: 6`); oferta aceite e troca entre membros devolvem a ficha;
  uma ligação simbólica no nome final nunca conta como o mesmo ficheiro.
- `rede::painel`: `revogados` até 500 (os que guardam chave primeiro) e
  `revogados_total`; `desconhecida`; `revogar_por_nome` e `escolher`
  (passaram do CLI para aqui).
- App: data da lista no cartão; aviso de família desconhecida com «Sair da
  família» (dois toques); revogar por nome quando os membros estão cortados;
  `JaEmFamilia` diz que nada mudou; nota dos revogados cortados.
- CLI: `pombo familia sair`; data da lista no aviso do convite; o `estado`
  avisa da família desconhecida e dos revogados cortados.
- Testes novos: cada condição do convite isolada (chave retirada, chave de
  outro aparelho, quem entrega não é membro, quem entrega revogado); o 202
  perdido fecha na troca; a cópia velha de um retirado avisa e deixa sair;
  limite antes do corpo (503 e `Retry-After`); rajada de 64 passa 10; as
  trocas entre membros não esgotam o limite; volta com 50 anúncios mudos
  acaba em menos de 6 s e só contacta o membro; o ficheiro que desaparece;
  `desconhecida`; a lista cifrada só abre quem a recebe; ligação válida no
  nome final. Mutações nas condições novas: todas partem um teste.

#### S7b: o código em inglês (desenho, 2026-12-04, ramo `english-code`)

Para o projeto ser mantível por mais pessoas, o código passa a inglês. Isto
inclui funções, variáveis, tipos, comentários, nomes de ficheiros e pastas,
comandos do terminal, o fio, os nomes em disco e os rótulos de cifra. Os
**textos que uma pessoa lê** ficam em pt-PT até aos catálogos do S16: a
interface, as mensagens de erro, a saída e a ajuda do terminal. O PLANO, o
CLAUDE.md e as mensagens de commit também ficam em pt-PT. O identificador da
app (`pt.pombo.correio`) não muda: mudá-lo fazia dela outra app no Android.

Decidido com o dono (2026-12-04): os rótulos de cifra e os nomes em disco
mudam, com migração onde ela é possível; a pasta dos recebidos passa a
`received`; os comandos do terminal passam a inglês (`pombo receive`,
`pombo family enroll`); faz-se já, por cima do `nucleo`.

*Fases, e como se prova que nada partiu.*
0. **Fotografias** do que sai para fora, gravadas como testes no código de
   antes: as rotas, os códigos de recusa, o JSON de cada mensagem do fio e de
   cada ação da lista, os nomes em disco, o JSON de cada estrutura que vai
   para a interface e os nomes dos comandos do Tauri.
1. **Só por dentro:** nomes internos, comentários e ficheiros. As fotografias e
   os vetores de compatibilidade têm de ficar **iguais, byte a byte**; nos
   tipos do fio, os campos novos levam `#[serde(rename = "<antigo>")]`. Um
   commit por crate. As mudanças de nome de ficheiros vão em commits à parte,
   para o git seguir o histórico.
2. **Para fora, de propósito:** tiram-se os `rename` e mudam-se as rotas, os
   códigos, os rótulos, os nomes em disco e os comandos. A diferença nas
   fotografias é a lista exata do que mudou para fora; os vetores
   regeneram-se; o `api.ts` acompanha, e o `conduzir.py` prova que a
   interface ainda mostra tudo. Uma comparação de todas as cadeias de texto,
   antes e depois, confirma que nenhum texto de interface mudou sem querer.

*Migrações (fase 2), e o que cada aparelho observa.*
- **Identidade** (`identidade`, formato 2) → `identity`, formato 3, com o
  rótulo `pombo-identity-v3`. As chaves não mudam, por isso o número de
  segurança também não: os outros não notam nada. Ao abrir, se só existir a
  antiga, lê-se (com o rótulo antigo), grava-se a nova por inteiro e em disco,
  relê-se e compara-se; só então se apaga a antiga.
  - *Pré-mortem:* se a energia falhar a meio, ou fica só a antiga (repete-se no
    arranque seguinte), ou ficam as duas (vale a nova, e a antiga apaga-se se
    tiver as mesmas chaves; se tiver outras, fica e diz-se). Nunca se apaga
    uma identidade sem a outra estar lida.
- **Família** (`familia.json`, `familia-raiz`, `administracao`): os atos são
  assinados sobre bytes com nomes em português (o `tipo` de cada ação, os
  rótulos). Mudar isso invalida as assinaturas, e só quem tem as chaves pode
  voltar a assinar. **Não se migra:** os três ficheiros ficam postos de lado
  (`.pre-s7b`), e o aparelho fica sem família e com um aviso. Não há famílias
  reais antes da reinstalação única; as de ensaio criam-se outra vez. Pela
  mesma razão, um código da raiz em papel de uma família de ensaio deixa de
  servir.
- **Aceites e destinos** (`aceites.json`, `destinos.json`): o conteúdo já está
  em inglês (as identidades). Muda só o nome do ficheiro (`trusted.json`,
  `destinations.json`).
- **Recebidos** (`recebidos/`) → `received/`: muda-se o nome da pasta se a nova
  não existir. Se existirem as duas, usa-se a nova e a antiga fica onde está
  (diz-se no arranque).
- **O fio:** não há compatibilidade com o formato de antes, como já acontecia
  com a lista cifrada. Atualizam-se os aparelhos todos juntos.

*Glossário (ortografia americana, a das bibliotecas do Rust).* Uma palavra
por conceito, sempre a mesma:

| pt | en | pt | en |
|---|---|---|---|
| família | family | membro | member |
| aparelho, dispositivo | device | identidade | identity |
| impressão digital | fingerprint | número de segurança | safety number |
| raiz | root | chave de administração | admin key |
| administrador | admin | nomear | appoint |
| retirar (administrador) | remove | pedido de retirada | removal request |
| pedidos que já valem (cumpridos) | matured | reserva (de administradores) | standby |
| revogar | revoke | inscrever, inscrição | enroll, enrollment |
| convite, convidar | invitation, invite | aceitar, recusar | accept, reject |
| recusa (código) | rejection | lista | list |
| ato | entry | ação | action |
| pertença | membership | fora | outsider |
| validade, expirada | validity, expired | presença | presence |
| registo | log | painel | panel |
| troca (de listas) | exchange | juntar, fundir | merge |
| pino | pin | trava | lock |
| enviar, envio | send | receber, receção | receive |
| transferência | transfer | oferta | offer |
| aceite (resposta) | acceptance | aceites (de quem se recebe) | trusted |
| destino | destination | descoberta, anúncio | discovery, announcement |
| bloco | chunk | manifesto | manifest |
| selar, cifrar, decifrar | seal, encrypt, decrypt | assinar, assinatura | sign, signature |
| conferir | verify | limite, balde, ficha | limit, bucket, token |
| reservar, devolver | reserve, refund | cheio | full |
| evento, ouvinte | event, listener | desfecho | outcome |
| prazo | deadline | parcial | partial |
| dados (pasta) | data dir | caminho, ficheiro, pasta | path, file, dir |
| reparar | repair | sair | leave |
| desconhecida | unknown | fundação | founding |
| código (da raiz), grupo | code, group | palavra-passe | password |
| mostrável | displayable | algarismos | digits |
| porteiro | gatekeeper | propósito | purpose |

*Não muda:* o serviço mDNS (`_pombo._tcp`) e a chave `fp`, o nome do binário
(`pombo`) e as crates `pombo-correio-*`, exceto `-rede`, que passa a `-net`
(e a pasta `rede/` a `net/`).

*O que muda para fora, nome a nome (fase 2, 2026-12-04).* Nos tipos que se
serializam, o nome que sai passa a ser o do campo em Rust (já em inglês, em
`snake_case`); as listas abaixo são o resto.
- **Rotas:** `GET /identidade` → `/identity`; `POST /transferencia` →
  `/transfer`; `PUT /transferencia/{id}/blocos?sessao=&de=` →
  `/transfer/{id}/chunks?session=&from=`; `POST /cancelar/{id}?sessao=` →
  `/cancel/{id}?session=`; `POST /familia/convite` → `/family/invitation`;
  `POST /familia/troca` → `/family/exchange`.
- **Fio:** `VERSION` passa de 2 a 3. Os códigos de recusa e os `tipo` das ações
  da lista passam ao nome da variante em `snake_case` (`different_version`,
  `not_yet_accepted`, `appoint`, `request_removal`…); a etiqueta `tipo` passa a
  `kind`. Os vetores passam a `v3/`.
- **Rótulos:** `pombo-lista-v1` → `pombo-list-v1`; `pombo-familia-v1` →
  `pombo-family-v1`; `pombo-ato-v1` → `pombo-entry-v1`; `pombo-raiz-grupo-v1`
  → `pombo-root-group-v1`; `pombo-raiz-v1` (derivação e formato do ficheiro)
  → `pombo-root-v1`; `pombo-administracao-v1` → `pombo-admin-key-v1`;
  `pombo-convite-admin-v1` → `pombo-invitation-admin-v1`; `pombo-convite-v1`
  → `pombo-invitation-v1`; `pombo-troca-v1` → `pombo-exchange-v1`;
  `pombo-cancelar-v1` → `pombo-cancel-v1`; a soma da identidade,
  `pombo-identidade-v2` → `pombo-identity-v3`. Os que já estão em inglês
  (`chunk`, `node`, `empty`, `envelope`, `manifest`, `id`, `dh`) ficam: o `id` é
  o da impressão digital, por isso os números de segurança não mudam.
- **Disco (pasta de dados):** `identidade` → `identity`; `identidade.trinco` →
  `identity.lock`; `aceites.json` → `trusted.json`; `destinos.json` →
  `destinations.json`; `recebidos/` → `received/`; `*.parcial` → `*.partial`;
  `metricas/eventos.jsonl` → `metrics/events.jsonl` (e os nomes dos eventos);
  `familia.json` → `family.json`; `familia-raiz` → `family-root`;
  `administracao` → `admin-key`; `familia.trava` → `family.lock`; a cópia de
  `reparar`, `familia.json.estragado-*` → `family.json.broken-*`; a de sair,
  `.saida-*` → `.left-*`; os temporários de gravação, `.novo` → `.new`. Todos
  os nomes vivem em `net/src/data_dir.rs` (`DataDir`), por onde passam o
  terminal e a app, e que faz a mudança no arranque. No Android,
  os ficheiros que a atividade escreve para o Rust: `nome-dispositivo` →
  `device-name`, `sem-localizacao` → `no-media-location`, `partilha-pendente`
  → `pending-share`; o canal de notificação `pombo_rececao` →
  `pombo_reception` (o antigo apaga-se).
- **Ponte (IPC):** os campos e as etiquetas dos eventos e das estruturas da
  janela (`tipo` → `kind`, `estado` → `state` e os valores), e os nomes das
  ações no registo do painel, iguais aos do formato da família (`appoint`,
  `enroll`, ...); o `api.ts` e as fixtures acompanham.
- **Terminal:** `receber` → `receive`, `enviar` → `send`, `dispositivos` →
  `devices`, `identidade` → `identity`, `familia` → `family` (`criar` →
  `create`, `estado` → `status`, `raiz` → `root`, `nomear` → `appoint`,
  `retirar` → `remove`, `cancelar` → `cancel`, `revogar` → `revoke`,
  `validade` → `validity`, `registo` → `log`, `reparar` → `repair`,
  `inscrever` → `enroll`, `sair` → `leave`); opções `--dados` → `--data`,
  `--porta` → `--port`, `--aceitar` → `--accept`, `--entrar` → `--join`,
  `--confirmar` → `--confirm`, `--ficheiro` → `--file`, `--exportar` →
  `--export`, `--raiz` → `--root`. O texto da ajuda e da saída fica em pt-PT.
- **Android, fora da app:** a variante de teste passa de `.teste` a `.test`
  (outro pacote: a antiga desinstala-se à mão nos aparelhos de ensaio); o
  ficheiro de assinatura passa a `signing.properties`, com `file`, `password`
  e `alias`, e o Gradle ainda aceita o antigo (`assinatura.properties`), para
  não partir a compilação de quem já o tem.

*Mais migrações, e o que se observa.*
- **Parciais de antes** (`*.parcial`): não se renomeiam. Uma receção que
  estava a meio recomeça do zero depois de atualizar, e o parcial antigo
  fica na pasta (como os outros que se abandonam).
- **Métricas:** a pasta antiga fica onde está, sem se tocar; as novas vão para
  `metrics/`. São só diagnóstico local.
- **Ficheiros do Android:** a atividade escreve os nomes novos a cada
  arranque e apaga os antigos; o Rust só lê os novos.
- *Pré-mortem do fio:* um aparelho por atualizar e um atualizado não se falam.
  Cada um recebe 404, de corpo vazio, à primeira rota, e mostra «o destino
  recusou por um motivo que esta versão não conhece — atualiza a app». Nada
  fica a meio de nenhum lado: a recusa vem antes de qualquer parcial.

*Como ficou (2026-12-06).* Fase 1 (nomes internos, com fotografias, vetores e
ajuda iguais byte a byte) e fase 2 (o que muda para fora, como na lista
acima), em commits por unidade no ramo `english-code`.
- **Pasta de dados num só sítio:** `DataDir` (`net/src/data_dir.rs`) tem os
  nomes e faz a mudança no arranque, para o terminal e para a app. A
  identidade só se apaga depois de a nova se reler com as mesmas chaves; com
  duas diferentes ficam as duas, com aviso. A família de antes fica posta de
  parte (`.pre-s7b`), porque os atos estão assinados sobre os nomes antigos.
- **Identidade no formato 3** (contexto da soma `pombo-identity-v3`); o 2 lê-se
  e regrava-se. Vetor `identity-v3`; o número de segurança não muda
  (ensaiado no binário com o vetor `identity-v2`).
- **Registo do painel com um enum** (`LogAction`) em vez de texto: no passo
  da ponte, o terminal ficou a comparar os nomes antigos sem nada falhar.
- **Verificado em loopback, numa máquina:** testes do workspace, clippy,
  `npm run check`, `npm test`, `scripts/test.sh` completo (processos,
  família, terminal, app por WebDriver, rede simulada), mutações no código
  novo da identidade e da pasta de dados. Comparadas as cadeias com a árvore
  de antes do sprint: nenhum texto visível se perdeu além das menções aos
  comandos. APK de teste compilado e assinado.
- **Validado entre máquinas reais (2026-12-06), na LAN de casa:**
  - *Migração no Android 16 (tablet, ARM64):* a versão nova instalada por
    cima da variante de teste antiga, com a mesma chave. `identidade` →
    `identity` (formato 3), `nome-dispositivo` → `device-name`, `recebidos/`
    → `received/`; o canal antigo de notificação ficou apagado. O número de
    segurança é o mesmo antes e depois.
  - `android.sh` (PC x86-64 → tablet), sem o corte de Wi-Fi porque o `adb`
    ia por Wi-Fi; `android-send.sh` (tablet → servidor de casa, x86-64),
    pelo seletor e pela partilha da app Ficheiros, que usa `pending-share`;
    `processes.sh --remote` (PC → servidor, x86-64↔x86-64), com `kill -9`
    dos dois lados, retoma e descoberta por nome.
- **Por validar:** `windows.sh` (o Windows está desligado) e macOS.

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

#### Fica para depois

- **S8:** a lista distribuída e renovada pelo relay; o relay só serve membros.
- **S9:** convite à família por link ou código, e ficheiro por link para quem não
  tem a app.

#### Achados da auditoria: onde ficam (revisto a 2026-12-02)

Conferidos contra o código da `main` (`a1247f0`). Os pormenores ficam no
relatório, fora do repositório.

- **Já resolvidos pela Fase A:** UI-TAURI-1 (cada cartão tem chave própria);
  exploits-1 e 5 (cancelar exige a sessão da transferência e, desde o ramo
  `cancelamento-assinado`, a assinatura do outro lado).
- **Resolvem-se com o desenho do S7:** exploits-3 (aceitação na receção);
  receber-3 e 4 (a oferta pendente à espera da decisão tem de fechar bem, por
  código); descoberta-9, UI-TAURI-12 e 15 (o «já vi este aparelho» passa a ser
  a confiança local, registada só depois de aceite); enviar-3 (validar o
  `Aceite`: a raiz, o número de blocos e a sessão já se conferem; falta o
  recibo assinado que distinga «já tenho tudo» de uma mentira); enviar-11 (o e2e do terminal cobre as recusas por código);
  android-10 (texto claro e cancelamento: o cancelamento assinado no S7, o TLS
  no S8).
- **Antes de os vetores ficarem fixos (fim do S7):** CORE-5 (validar a
  identidade ao ler), CORE-7 (recusar chaves X25519 de ordem baixa), CORE-11
  (`verify_strict`), CORE-9 (limites do manifesto no `core`), CORE-12 (vetores
  com mais de um bloco), CORE-10 (apagar
  segredos da memória; pesa mais agora, com a chave da raiz e as de
  administração).
- **Gravação em disco, junto com a nova confiança local:** descoberta-7 e 8
  **feitos** a 2026-12-02 (o `conhecidos.json` deu lugar a `destinos.json` e
  `aceites.json`, gravados como a identidade: de uma só vez, `0600`, sem seguir
  ligações simbólicas, lidos com limite de 1 MiB); receber-7 e 8 feitos nas
  «Arrumações» (publicação por ligação dura, e uma ligação quebrada no nome
  passa ao nome seguinte).
- **Arrumações pequenas, num ramo à parte no S7:** descoberta-3 e infra-docs-6
  (a `rede/` ainda escreve no terminal); descoberta-16 (limitar o comprimento do
  nome); enviar-8, descoberta-13 e infra-docs-5 (uma só constante de porta);
  enviar-7 (barra do terminal); android-4 (tirar o FileProvider, que não se usa);
  descoberta-11 (métricas `0600`); descoberta-14 (nome e pasta no macOS:
  conferir se o enviar-9 já o cobriu).
- **No fim do S7, com a integração contínua:** infra-docs-2 (formato,
  `shellcheck`, auditoria de dependências), 3 (ações fixas por commit), 4 (versão
  mínima do Rust), 16 (soma de verificação do Gradle); android-9 (lint por nível
  de API).
- **S10 (dia-a-dia):** UI-TAURI-6, 7, 8, 9, 10, 13, 14, 16, 17; enviar-2 (sobe de
  gravidade quando houver fila e vários destinos), 5, 10; receber-9 e 10;
  descoberta-10; android-6 (pedir notificações).
- **S16:** UI-TAURI-11 (acessibilidade e língua).
- **Dívida de validação:** android-8 (a ensaiar em Android anterior ao 16).
- **Aceites:** android-7 (decisão do S6); CORE-13 (sem gerador aleatório, parar
  é o certo); descoberta-5, 6 (IPv6 de ligação local e nome repetido, raros em
  casa; revêem-se se aparecerem); infra-docs-7, 8, 10, 11, 15 (scripts de
  ensaio: corrigem-se quando se lhes mexer). Já feitos: infra-docs-12, 13; o 14
  e o 9 conferem-se ao tocar no PLANO e no Android.
- **Alerta do glib** (Dependabot): só no Linux, via GTK 3 do Tauri, sem
  correção enquanto o Tauri não passar ao GTK 4; o nosso código não usa a
  parte afetada. Fica aberto e revê-se em cada sprint.

#### Aceitação na receção (desenho, 2026-12-02)

- Quem recebe guarda os aparelhos aceites em `aceites.json` (impressão completa e
  nome). O `conhecidos.json` deixa de se usar: registava qualquer um que enviasse,
  sem comparação, e não pode passar a valer como aceitação.
- A decisão faz-se na oferta, depois de conferir a assinatura e abrir o
  manifesto (para mostrar o nome e o tamanho) e **antes** de ler o parcial ou
  reservar o que quer que seja. Não aceite: resposta 403 «por aceitar», e nada
  fica à espera do lado de quem recebe a não ser o pedido na janela.
- Não se segura o pedido HTTP aberto à espera da pessoa: quem envia tem prazos
  de segundos, e uma ligação pendurada em ecrãs de telemóvel morre. Aceite o
  aparelho, quem envia **repete**; na app, com um botão «Tentar de novo» e os
  ficheiros guardados (como no destino por confirmar).
- *O que cada lado observa:* quem envia vê «à espera de que X aceite este
  aparelho», com o seu próprio número, para o outro comparar; quem recebe vê
  «X quer enviar-te «ficheiro» (tamanho). Aceitar este aparelho?», com o número
  de X. Um pedido por aparelho: repetir não empilha cartões.
- *Terminal:* a receção de um desconhecido recusa e mostra o número; aceita-se
  arrancando com `pombo receber --aceitar "<número>"` (pode repetir-se). O
  número só vale para a identidade cujo número é esse, e fica guardado.
- *Pré-mortem:* a ligação cai depois do 403 → nada a limpar, o pedido continua na
  janela; aceitar depois só grava o aparelho. A app fecha antes de aceitar → o
  pedido perde-se e volta com o próximo envio.
- Um vizinho pode encher a janela de pedidos: um cartão por impressão digital, e
  o painel do S10 tratará de silenciar.
- A revogação (lista do S7) entra nesta mesma decisão e ganha à aceitação.
- O campo `novo` da oferta desaparece: toda a oferta que passa é de um aparelho
  aceite.

**Como ficou (2026-12-02, ramo `aceitacao-na-rececao`).**
- A recusa usa o 401, que nenhuma outra recusa usa; o item seguinte («recusas
  por código») troca-o por um código.
- A receção recebe uma função que decide (`receber::Porteiro`), como o envio:
  na app e no terminal é o registo de aceites; os testes de transferência, que
  não são sobre aceitação, passam uma que aceita todos.
- Na janela, quem recebe tem um cartão «Aceitar» / «Agora não» com o número; quem
  envia, um cartão com o próprio número e «Já aceitou — tentar de novo».
- Os guiões arrancam os recetores com `--aceitar` e o número que o emissor
  mostra; o do Android aceita o computador carregando no cartão da app, depois
  de conferir que o número é o dele, e o `android-envia.sh` lê o número da app
  nas Definições.
- De caminho: o teste `dois_envios_em_simultaneo_nao_corrompem` esperava 200 ms
  fixos pela recusa de uma das ligações e falhava com a máquina ocupada; passa a
  esperar pela recusa.
- Provado em loopback: testes de `rede` (desconhecido recusado sem deixar
  parcial, aceite passa, impostor com o mesmo nome recusado, nome mudado), do
  terminal (códigos 4 e aceitação guardada) e da ponte; `scripts/testar.sh`
  completo. Por validar: a janela, os guiões do Android e entre máquinas.

#### Peças

- [x] Destino confirmado (desenho em «Auditoria de 2026-12-01»; validação entre
      máquinas por fazer).
- [x] Aceitação na receção, na app e no terminal (validação entre máquinas
      por fazer).
- [x] Recusas por código; catálogo de textos.
- [x] Lista: formato, assinaturas, junção, validade por duração, revogações
      permanentes; verificação no `core`/`rede`, também na rede local.
- [x] Cancelamento assinado.
- [x] Raiz em papel: gerar, confirmar, apagar, recuperar; ficheiro cifrado com
      palavra-passe (gerar, exportar, importar). Só no terminal; os ecrãs são
      do painel.
- [x] Administradores: nomear, retirar com espera, cancelar, último protegido.
      Só no terminal; a lista ainda não viaja (ramo da inscrição).
- [x] Painel de administração na app (não no relay: um relay comprometido não
      pode inscrever ninguém) e registo de ações.
- [x] Inscrição por número (o QR vai para o S9); troca de listas depois de
      cada envio; renovação por presença de um administrador.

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

### S9 — Navegador: convidados por link ou QR, e iPhone

- [ ] `core` para wasm32.
- [ ] **Enviar a um convidado:** `https://dominio/d/<id>#<chave>`.
- [ ] **Receber de um convidado:** um link teu com a tua chave pública; o browser
      cifra para ti antes de enviar.
- [ ] QR para os dois sentidos.
- [ ] **Convite à família à distância** por link ou código curto (estilo
      TeamViewer): uso único, dura **no máximo 3 h**, e quem convida confirma o
      número do aparelho que entra antes de assinar. Um código curto nunca é
      chave de cifra (forçava-se offline); só serve através de um PAKE (CPace),
      com um palpite por tentativa e limite de tentativas no relay.
- [ ] App web no iPhone: instalação, notificações, envio pela app Ficheiros
      (contorna a conversão HEIC→JPEG).

**Privacidade:** a chave vai depois do `#`, que o browser não envia ao servidor.
Só pelo relay, nunca pela rede local; só membros criam links (o Firefox Send
fechou em 2020 por abuso de envios sem autenticação); uso único, prazo, limite de
descargas, de tamanho e de débito; PIN opcional enviado por outro canal. **Limites:** o relay vê tamanhos,
horas e IPs; o convidado vê o domínio e o IP do servidor; quem controlar o
servidor pode servir código adulterado à página. O canal por onde envias o link
(mensagens) vê a chave, daí o PIN.

### S10 — Dia-a-dia

Histórico · notificações · arrastar e largar · texto e links · pastas e vários
ficheiros · fila e vários destinos · menu «Enviar com Pombo-Correio» ·
pré-visualização.

### S11 — Clipboard

Texto e imagem entre membros, ligado por aparelho e por sentido; conteúdo
sensível (palavras-passe) nunca sai; também pelo relay.

### S12 — Família: simplicidade e atualizações

**Modo fácil e de acessibilidade**, para quem não se entende com tecnologia, à parte do modo normal ·
retentativa automática · pasta por aparelho · diagnóstico · versões e
**atualização da app** em cada plataforma. Critério: quem nunca a usou envia uma foto
sem instruções faladas.

### S13 — Apoio à distância

Encontrar o telemóvel · estado do aparelho (bateria, rede, espaço) · comandos
remotos. Só de administrador, assinados, com instante e proteção contra
repetição, a partir de uma **lista fechada de ações** (nunca uma consola livre).

### S14 — Ecrã partilhado e voz

Ver na rede local · partilhar a partir do Android · voz e acesso fora de casa
(WebRTC, com servidor TURN junto do relay). Consentimento visível de quem é
visto e botão para parar sempre à mão. Controlar o aparelho do outro é decisão
à parte.

### S15 — Extras opcionais

Pedir um ficheiro a outro aparelho · notificações do telemóvel no PC · cópia de
segurança de fotos.

### S16 — Aspeto final: visual e animações

A interface funciona mas não é bonita. Redesenho visual e animações (respeitando
«reduzir movimento») nos dois modos, em todas as plataformas, com revisão de
acessibilidade. Tradução para inglês e escolha da língua (ver «App em inglês»). Fica para o fim, quando existirem os ecrãs todos; as mudanças são
sobretudo estéticas. Escolhe-se o visual em maquetes, na sessão de detalhe.

---

## Verificação

- **Integridade:** hash BLAKE3 comparado nas duas pontas em todas as combinações
  de plataforma. Uma foto HEIC e um vídeo têm de chegar com o mesmo hash — é
  este o teste que valida o requisito central.
- **Degradação:** forçar cada caminho isoladamente (sem mDNS, sem Tailscale, sem
  acesso direto) e confirmar que o envio chega na mesma.
- **Falha de nó:** desligar cada servidor a meio de uma transferência; a app tem
  de recuperar sozinha.
- **Retoma:** cortar a rede a meio de um ficheiro grande; tem de continuar do
  bloco onde ia.
- **Usabilidade real:** uma pessoa não-técnica envia uma foto sem instruções
  faladas. Se falhar, é a interface que está errada, não o utilizador. É o
  critério que mais importa.

## Riscos

| Risco | Mitigação |
|---|---|
| HEIC transcodificado no iOS via Biblioteca de Fotos | Encaminhar para a app Ficheiros. Correção real exige app nativa (99 €/ano). |
| Instalar a PWA no iOS é pouco óbvio | Instruções com imagens; instalar pessoalmente quando possível. |
| Tauri no Android é mais recente que no desktop | S6 isolado, com plugins já validados. Falha cedo e visivelmente. |
| Upload de casa é o gargalo com ambos os lados remotos | Aceite por agora. WebRTC se doer. |
| iOS pode despejar o armazenamento da PWA | Nada de estado crítico só no iOS; identidade recuperável por reemparelhamento. |
| Perder os aparelhos de administração | Raiz em papel nomeia um novo; segundo administrador sugerido (S7). Perder também o papel obriga a recriar a família. |
| Roubo do papel da raiz | Quem o tiver é raiz: guarda-se como um passaporte (S7). |
| Um aparelho revogado ainda é aceite na rede local por quem não recebeu a revogação | A revogação passa em cada contacto entre membros e ganha à aceitação local; a validade limita as concessões (S7); o relay distribui (S8). |
| O IP de casa fica visível aos convidados se o relay correr em casa | Decisão em aberto: casa ou servidor alugado (S8, S9). |
