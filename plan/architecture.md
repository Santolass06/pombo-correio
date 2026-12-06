# Arquitetura, requisitos e riscos

O que o Pombo-Correio é, as decisões fechadas, a arquitetura, a verificação de produto e os riscos.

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
