# Ideias por implementar

Propostas ainda sem sprint, ou à espera de um.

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

### Sigilo futuro para as transferências (proposto a 2026-12-07)

Com o envelope do S7c, quem roubar um dia a semente X-Wing de um aparelho abre
as transferências que gravou antes. Uma chave de cifra que roda (por exemplo
diária), assinada pela identidade e publicada no `/identity`, limita isso ao
período dela; apagar as antigas fecha a janela. Decidir antes do relay (S8),
que é onde a gravação de tráfego fica mais fácil.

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
