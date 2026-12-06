# Armadilhas já pagas (não repetir)

Cada uma custou uma sessão. Antes de acrescentar outra, vê se pode ser antes um teste ou uma verificação ([rules.md](rules.md)).

- **Velocidade a 2 MB/s = build debug.** A cripto sem otimizações é dezenas de
  vezes mais lenta. Para uso real, release nos dois lados. (O perfil dev já
  otimiza as dependências, mas não iguala.)
- **Verificar a app = provar que a interface carregou**, não só que o processo
  não rebentou. O comando `identity` só é chamado pelo frontend — serve de prova.
- **Os bytes dos ficheiros nunca atravessam o IPC do Tauri** (serializa para
  JSON e colapsa). O Rust é dono do ficheiro; à WebView só vão eventos.
- **Escolha de IP: LAN antes do Tailscale.** A gama CGNAT (100.64/10) fica abaixo
  de qualquer LAN, senão o tráfego passa pelo relay do Tailscale a ~2 MB/s.
- **Cancelamento vai por canal à parte** (`POST /cancel/{id}`), não pela ligação
  da transferência, que está a ser cortada.
- **`/tmp` é tmpfs (RAM).** Testes com ficheiros grandes vão para `/var/tmp`.
- **Testes com timing usam `#[tokio::test(flavor = "multi_thread")]`**, senão a
  tarefa que dispara o cancelamento fica esfomeada e o teste fica flaky.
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
