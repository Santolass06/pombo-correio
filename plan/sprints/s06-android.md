---
status: fechado
---

# S6 — Android ✅ fechado a 2026-12-01 (ver «Fecho do S3, S5 e S6»)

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
