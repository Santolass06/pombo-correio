# Armadilhas já pagas (não repetir)

Cada uma custou uma sessão. Uma armadilha nova vira primeiro uma verificação
(um teste, uma guarda em `scripts/guards.py`, um passo de um ensaio). Só fica
aqui em prosa se pedir juízo que nenhuma verificação dá ([rules.md](rules.md)).

## Travadas por uma verificação

Quem repete uma destas vê falhar o `scripts/test.sh`, a CI ou o ensaio.

| Armadilha | Trava-a |
|---|---|
| verificar a app é provar que a interface carregou, não só que o processo não rebentou | `scripts/drive.py` (espera pelos separadores) |
| os bytes dos ficheiros nunca atravessam o IPC do Tauri (serializa para JSON e colapsa) | `scripts/guards.py`, `bytes_over_ipc` |
| escolher a LAN antes do Tailscale (100.64/10 passa pelo relay a ~2 MB/s) | `lan_beats_tailscale` em `net/src/discovery.rs` |
| o cancelamento vai por canal à parte, não pela ligação que se está a cortar | `cancel_reaches_both_sides_through_the_channel` em `net/tests/cancel.rs` |
| `/tmp` é tmpfs (memória): pastas temporárias em `/var/tmp` | `scripts/guards.py`, `tmp_in_memory` |
| testes tokio em `multi_thread`, senão a tarefa do cancelamento fica esfomeada | `scripts/guards.py`, `tokio_flavor` |
| abrir um ficheiro sem confirmar que é normal (um link lê outro sítio, um FIFO prende) | `clippy.toml` (`disallowed-methods`) e `only_a_regular_file_within_the_limit_is_read` em `core/src/regular.rs` |
| abrir para escrever um lock ou registo que é um FIFO (prendeu o arranque, AUD-P2) | `clippy.toml` (`OpenOptions::open`) e `open_with_refuses_what_is_not_a_regular_file_without_blocking` em `core/src/regular.rs` |
| pôr de lado por cima de uma cópia anterior (AUD-P1) | `set_aside_never_replaces_an_earlier_copy` em `core/src/regular.rs` |
| temporizadores e `$effect` espalhados pela interface (AUD-P9) | `timers_outside_their_zone` em `scripts/guards.py` e `ui/tests/timing.test.ts` |
| uma camada a importar a de cima (AUD-P10) | `crossed_layers` em `scripts/guards.py` |
| `Trusted`/`Destinations` a gravar por cima do que outro processo aceitou (AUD-P7) | `two_handles_on_the_same_file_keep_each_others_acceptances` em `net/src/trusted.rs` |
| libertar uma porta nos testes para a usar «fechada»: outro teste em paralelo apanha-a com a porta 0 e recebe o ficheiro errado | `scripts/guards.py`, `freed_ports_in_tests` |
| esperar um tempo fixo em vez do que acontece (o remendo dos temporizadores) | `clippy.toml` e `scripts/guards.py`, `fixed_sleeps_in_tests` |
| devolver a ficha do limite antes de haver trabalho aceite | `AcceptedWork` em `net/src/limit.rs` (não compila sem a prova) |

## Ainda em prosa (pedem juízo)

- **Velocidade a 2 MB/s = build debug.** A cripto sem otimizações é dezenas de
  vezes mais lenta. Para uso real, release nos dois lados. (O perfil dev já
  otimiza as dependências, mas não iguala.)
- **Android: `screencap` mostra a WebView a preto** (camada de hardware não
  capturável). Para ver o que está renderizado, inspeciona o DOM pelo DevTools
  (`adb forward` ao socket `webview_devtools_remote_<pid>`, depois DevTools
  Protocol por WebSocket — o Node 22 tem `WebSocket` nativo).
- **Android bloqueia ligações de entrada para apps sob restrição de bateria**
  (algumas versões de fabricante): ping passa, porta da app dá timeout. Precisa de foreground
  service. Para testar à mão: `adb shell dumpsys deviceidle whitelist +<pkg>`.
- **Android `app_data_dir()` é a raiz `/data/data/<pkg>/`**, não `files/`. Os
  recebidos ficam em `<raiz>/received/`. Inspeciona com `adb shell run-as <pkg>`.
- **mDNS no Android precisa de `MulticastLock`**; sem ele não há descoberta, só
  IP direto.
- **A lista de dispositivos já traz o endereço — não o redescubras.** A janela
  do mDNS é de 3 s fixos (não sai mais cedo ao encontrar), e pagá-la antes de
  cada envio adiava tudo, no Android até o seletor de ficheiros abrir. Usa
  `resolve_with_hint`. Guardar endereços obriga a confirmar a impressão digital
  de quem lá está: um IP pode ter mudado de dono desde a listagem.
- **Lentidão sentida: mede de que lado está antes de mexer.** No Android o
  logcat dá o corte exato — o toque (`input_interaction`), o disparo do
  `Intent` (`START u0`) e o desenho (`wm_activity_launch_time`). Duas vezes
  neste projeto a causa "óbvia" era a errada.
- **Um intent de partilha fabricado por `adb` não prova nada.** O `shell` não
  consegue conceder um URI do MediaStore a outra app, por isso
  `am start -a SEND --grant-read-uri-permission` chega sem permissão e a
  abertura falha — igualzinho a um bug nosso. Confirma a concessão em
  `dumpsys activity permissions | grep -A3 <pkg>`; se não aparecer lá, o teste é
  que está partido. Para testar a sério, conduz a app **Ficheiros** por
  `uiautomator` (selecionar → Partilhar → Pombo-Correio).
- **`adb shell input tap` só acerta com a app em primeiro plano.** Em segundo
  plano o DevTools continua a responder (a WebView sobrevive), o que dá a
  ilusão de que a app está à frente, mas o toque vai para o ecrã inicial.
  Confirma com `dumpsys activity activities | grep topResumedActivity`. E uma
  caixa de diálogo esquecida por cima (um "Abrir com") come o toque sem a
  `uiautomator` a mostrar. **Só o seletor SAF exige gesto real**; para o resto,
  carrega no botão pelo DOM via DevTools, que é determinista.
