---
status: fechado
---

# S7b: o código em inglês (desenho, 2026-12-04, ramo `english-code`)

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
- **Validado no Windows (2026-12-09), na LAN de casa:** `windows.sh` em modo
  `remote:` (PC Linux x86-64 ↔ PC Windows x86-64), com o `pombo.exe` do
  artefacto da CI do ramo `talk` (a99091a) e o terminal do mesmo commit deste
  lado: descoberta nos dois sentidos, 200 MiB a 12 MB/s para lá e 24 MB/s para
  cá, nomes que o Windows não aceita, ficheiro vazio, nome repetido, quem
  recebe morto a meio com parcial estragado e retoma, quem envia morto a meio,
  porta fechada.
- **Por validar:** macOS entre máquinas (a CI corre-o em loopback).
