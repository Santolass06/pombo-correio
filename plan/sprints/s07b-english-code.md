---
status: closed
---

# S7b: the code in English (design, 2026-12-04, branch `english-code`)

For the project to be maintainable by more people, the code moves to English.
This includes functions, variables, types, comments, file and folder names,
terminal commands, the wire, the names on disk and the encryption labels. The
**texts a person reads** stayed in pt-PT at the time: the interface, the error
messages, the terminal's output and help. The plan, `CLAUDE.md` and the commit
messages also stayed in pt-PT. (On 2026-12-09, in S7c, everything moved to
English; see the [roadmap](../roadmap.md).) The app identifier
(`pt.pombo.correio`) does not change: changing it would make it another app on
Android.

Decided with the owner (2026-12-04): the encryption labels and the names on
disk change, with a migration where possible; the received folder becomes
`received`; the terminal commands move to English (`pombo receive`,
`pombo family enroll`); it is done now, on top of `nucleo`.

*Phases, and how it is proven nothing broke.*
0. **Snapshots** of what goes outside, recorded as tests in the code from
   before: the routes, the rejection codes, the JSON of each wire message and
   of each list action, the names on disk, the JSON of each structure that goes
   to the interface and the names of the Tauri commands.
1. **Only inside:** internal names, comments and files. The snapshots and the
   compatibility vectors must stay **the same, byte for byte**; in the wire
   types, the new fields carry `#[serde(rename = "<old>")]`. One commit per
   crate. File renames go in separate commits, so git follows the history.
2. **Outside, on purpose:** the `rename`s come out and the routes, codes,
   labels, names on disk and commands change. The difference in the snapshots
   is the exact list of what changed outside; the vectors are regenerated;
   `api.ts` follows, and the driver proves the interface still shows
   everything. A comparison of every text string, before and after, confirms no
   interface text changed by accident.

*Migrations (phase 2), and what each device observes.*
- **Identity** (`identidade`, format 2) → `identity`, format 3, with the label
  `pombo-identity-v3`. The keys do not change, so the safety number does not
  either: the others notice nothing. On opening, if only the old one exists, it
  is read (with the old label), the new one is written whole and to disk,
  reread and compared; only then is the old one deleted.
  - *Pre-mortem:* if the power fails halfway, either only the old one remains
    (repeated on the next start-up), or both remain (the new one wins, and the
    old one is deleted if it has the same keys; if it has others, it stays and
    the app says so). An identity is never deleted without the other having
    been read.
- **Family** (`familia.json`, `familia-raiz`, `administracao`): the entries
  are signed over bytes with Portuguese names (each action's kind, the labels).
  Changing that invalidates the signatures, and only whoever has the keys can
  sign again. **No migration:** the three files are set aside (`.pre-s7b`),
  and the device is left without a family and with a notice. There are no real
  families before the single reinstall; test ones are created again. For the
  same reason, a paper root code of a test family stops working.
- **Trusted and destinations** (`aceites.json`, `destinos.json`): the content
  is already in English (the identities). Only the file name changes
  (`trusted.json`, `destinations.json`).
- **Received** (`recebidos/`) → `received/`: the folder is renamed if the new
  one does not exist. If both exist, the new one is used and the old one stays
  where it is (said on start-up).
- **The wire:** there is no compatibility with the earlier format, as already
  happened with the encrypted list. All devices are updated together.

*Glossary (American spelling, the one of the Rust libraries).* One word per
concept, always the same:

| pt | en | pt | en |
|---|---|---|---|
| `família` | family | `membro` | member |
| `aparelho, dispositivo` | device | `identidade` | identity |
| `impressão digital` | fingerprint | `número de segurança` | safety number |
| `raiz` | root | `chave de administração` | admin key |
| `administrador` | admin | `nomear` | appoint |
| `retirar (administrador)` | remove | `pedido de retirada` | removal request |
| `pedidos que já valem (cumpridos)` | matured | `reserva (de administradores)` | standby |
| `revogar` | revoke | `inscrever, inscrição` | enroll, enrollment |
| `convite, convidar` | invitation, invite | `aceitar, recusar` | accept, reject |
| `recusa (código)` | rejection | `lista` | list |
| `ato` | entry | `ação` | action |
| `pertença` | membership | `fora` | outsider |
| `validade, expirada` | validity, expired | `presença` | presence |
| `registo` | log | `painel` | panel |
| `troca (de listas)` | exchange | `juntar, fundir` | merge |
| `pino` | pin | `trava` | lock |
| `enviar, envio` | send | `receber, receção` | receive |
| `transferência` | transfer | `oferta` | offer |
| `aceite (resposta)` | acceptance | `aceites (de quem se recebe)` | trusted |
| `destino` | destination | `descoberta, anúncio` | discovery, announcement |
| `bloco` | chunk | `manifesto` | manifest |
| `selar, cifrar, decifrar` | seal, encrypt, decrypt | `assinar, assinatura` | sign, signature |
| `conferir` | verify | `limite, balde, ficha` | limit, bucket, token |
| `reservar, devolver` | reserve, refund | `cheio` | full |
| `evento, ouvinte` | event, listener | `desfecho` | outcome |
| `prazo` | deadline | `parcial` | partial |
| `dados (pasta)` | data dir | `caminho, ficheiro, pasta` | path, file, dir |
| `reparar` | repair | `sair` | leave |
| `desconhecida` | unknown | `fundação` | founding |
| `código (da raiz), grupo` | code, group | `palavra-passe` | password |
| `mostrável` | displayable | `algarismos` | digits |
| `porteiro` | gatekeeper | `propósito` | purpose |

*Does not change:* the mDNS service (`_pombo._tcp`) and the `fp` key, the
binary's name (`pombo`) and the `pombo-correio-*` crates, except `-rede`,
which becomes `-net` (and the `rede/` folder `net/`).

*What changes outside, name by name (phase 2, 2026-12-04).* In the
serialized types, the name that goes out becomes the Rust field's (already in
English, in `snake_case`); the lists below are the rest.
- **Routes:** `GET /identidade` → `/identity`; `POST /transferencia` →
  `/transfer`; `PUT /transferencia/{id}/blocos?sessao=&de=` →
  `/transfer/{id}/chunks?session=&from=`; `POST /cancelar/{id}?sessao=` →
  `/cancel/{id}?session=`; `POST /familia/convite` → `/family/invitation`;
  `POST /familia/troca` → `/family/exchange`.
- **Wire:** `VERSION` goes from 2 to 3. The rejection codes and the list
  actions' kinds become the variant's name in `snake_case`
  (`different_version`, `not_yet_accepted`, `appoint`, `request_removal`…);
  the `tipo` tag becomes `kind`. The vectors move to `v3/`.
- **Labels:** `pombo-lista-v1` → `pombo-list-v1`; `pombo-familia-v1` →
  `pombo-family-v1`; `pombo-ato-v1` → `pombo-entry-v1`; `pombo-raiz-grupo-v1`
  → `pombo-root-group-v1`; `pombo-raiz-v1` (derivation and file format) →
  `pombo-root-v1`; `pombo-administracao-v1` → `pombo-admin-key-v1`;
  `pombo-convite-admin-v1` → `pombo-invitation-admin-v1`; `pombo-convite-v1`
  → `pombo-invitation-v1`; `pombo-troca-v1` → `pombo-exchange-v1`;
  `pombo-cancelar-v1` → `pombo-cancel-v1`; the identity's checksum,
  `pombo-identidade-v2` → `pombo-identity-v3`. Those already in English
  (`chunk`, `node`, `empty`, `envelope`, `manifest`, `id`, `dh`) stay: `id` is
  the fingerprint's, so the safety numbers do not change.
- **Disk (data folder):** `identidade` → `identity`; `identidade.trinco` →
  `identity.lock`; `aceites.json` → `trusted.json`; `destinos.json` →
  `destinations.json`; `recebidos/` → `received/`; `*.parcial` → `*.partial`;
  `metricas/eventos.jsonl` → `metrics/events.jsonl` (and the event names);
  `familia.json` → `family.json`; `familia-raiz` → `family-root`;
  `administracao` → `admin-key`; `familia.trava` → `family.lock`; the repair
  copy, `familia.json.estragado-*` → `family.json.broken-*`; the leave copy,
  `.saida-*` → `.left-*`; the write temporaries, `.novo` → `.new`. All the
  names live in `net/src/data_dir.rs` (`DataDir`), which the terminal and the
  app go through, and which does the move on start-up. On Android, the files
  the activity writes for Rust: `nome-dispositivo` → `device-name`,
  `sem-localizacao` → `no-media-location`, `partilha-pendente` →
  `pending-share`; the notification channel `pombo_rececao` →
  `pombo_reception` (the old one is deleted).
- **Bridge (IPC):** the fields and tags of the window's events and structures
  (`tipo` → `kind`, `estado` → `state` and the values), and the names of the
  actions in the panel's log, the same as the family format's (`appoint`,
  `enroll`, ...); `api.ts` and the fixtures follow.
- **Terminal:** `receber` → `receive`, `enviar` → `send`, `dispositivos` →
  `devices`, `identidade` → `identity`, `familia` → `family` (`criar` →
  `create`, `estado` → `status`, `raiz` → `root`, `nomear` → `appoint`,
  `retirar` → `remove`, `cancelar` → `cancel`, `revogar` → `revoke`,
  `validade` → `validity`, `registo` → `log`, `reparar` → `repair`,
  `inscrever` → `enroll`, `sair` → `leave`); options `--dados` → `--data`,
  `--porta` → `--port`, `--aceitar` → `--accept`, `--entrar` → `--join`,
  `--confirmar` → `--confirm`, `--ficheiro` → `--file`, `--exportar` →
  `--export`, `--raiz` → `--root`. The help and output text stayed in pt-PT
  (until S7c).
- **Android, outside the app:** the test variant goes from `.teste` to `.test`
  (another package: the old one is uninstalled by hand on the test devices);
  the signing file becomes `signing.properties`, with `file`, `password` and
  `alias`, and Gradle still accepts the old one (`assinatura.properties`), so
  as not to break the build for whoever already has it.

*More migrations, and what is observed.*
- **Earlier partials** (`*.parcial`): not renamed. A reception that was
  halfway starts from zero after updating, and the old partial stays in the
  folder (like the others that are abandoned).
- **Metrics:** the old folder stays where it is, untouched; the new ones go to
  `metrics/`. They are only local diagnostics.
- **Android files:** the activity writes the new names on each start-up and
  deletes the old ones; Rust only reads the new ones.
- *Pre-mortem of the wire:* a device not yet updated and an updated one do not
  talk. Each gets a 404, with an empty body, at the first route, and shows «the
  destination refused for a reason this version does not know — update the
  app». Nothing is left halfway on either side: the refusal comes before any
  partial.

*How it ended (2026-12-06).* Phase 1 (internal names, with snapshots,
vectors and help the same byte for byte) and phase 2 (what changes outside, as
in the list above), in commits per unit on the `english-code` branch.
- **The data folder in a single place:** `DataDir` (`net/src/data_dir.rs`)
  has the names and does the move on start-up, for the terminal and for the
  app. The identity is only deleted after the new one is reread with the same
  keys; with two different ones both stay, with a notice. The earlier family is
  set aside (`.pre-s7b`), because the entries are signed over the old names.
- **Identity in format 3** (checksum context `pombo-identity-v3`); 2 is read
  and rewritten. Vector `identity-v3`; the safety number does not change
  (tried on the binary with the `identity-v2` vector).
- **The panel's log with an enum** (`LogAction`) instead of text: in the
  bridge step, the terminal kept comparing the old names without anything
  failing.
- **Checked on loopback, on one machine:** the workspace tests, clippy,
  `npm run check`, `npm test`, `scripts/test.sh` complete (processes, family,
  terminal, app through WebDriver, simulated network), mutations on the new
  identity and data folder code. The strings compared with the tree from before
  the sprint: no visible text was lost besides the mentions of the commands. A
  test APK built and signed.
- **Validated between real machines (2026-12-06), on the home LAN:**
  - *Migration on Android 16 (tablet, ARM64):* the new version installed over
    the old test variant, with the same key. `identidade` → `identity` (format
    3), `nome-dispositivo` → `device-name`, `recebidos/` → `received/`; the old
    notification channel was deleted. The safety number is the same before and
    after.
  - `android.sh` (x86-64 PC → tablet), without the Wi-Fi cut because `adb`
    went over Wi-Fi; `android-send.sh` (tablet → home server, x86-64), through
    the picker and the Files app's share, which uses `pending-share`;
    `processes.sh --remote` (PC → server, x86-64↔x86-64), with `kill -9` on
    both sides, resumption and discovery by name.
- **Validated on Windows (2026-12-09), on the home LAN:** `windows.sh` in
  `remote:` mode (Linux x86-64 PC ↔ Windows x86-64 PC), with the `pombo.exe`
  from the CI artefact of the `talk` branch (a99091a) and the terminal of the
  same commit on this side: discovery both ways, 200 MiB at 12 MB/s there and
  24 MB/s back, names Windows does not accept, empty file, repeated name, the
  receiver killed halfway with a damaged partial and resumption, the sender
  killed halfway, closed port.
- **To validate:** macOS between machines (the CI runs it on loopback).
