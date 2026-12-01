# Como correr

## O que é preciso

Rust estável ([rustup](https://rustup.rs)). Para a aplicação gráfica, Node 24 e
os [pré-requisitos do Tauri](https://v2.tauri.app/start/prerequisites/); em
Ubuntu:

```sh
sudo apt-get install libwebkit2gtk-4.1-dev libappindicator3-dev librsvg2-dev libdbus-1-dev patchelf
```

## Aplicação gráfica

**Compila-se pela CLI do Tauri, nunca pelo `cargo` directamente.**

```sh
cd ui
npm install          # só da primeira vez
npm run app          # desenvolvimento, com recarga automática
npm run app:build    # versão final
```

O binário fica em `target/release/pombo-correio-app`, e os pacotes `.deb`,
`.rpm` e `.AppImage` em `target/release/bundle/`.

### Para usar a sério, corre a versão final

**`npm run app` compila em modo debug, e a criptografia em debug é dezenas de
vezes mais lenta** — a transferência cai para ~2–5 MB/s em vez de ~90. Basta um
dos lados estar em debug para arrastar os dois: quem cifra devagar deixa o outro
à espera.

Para uso real, em **todas** as máquinas:

```sh
npm run app:build
./target/release/pombo-correio-app
```

O `npm run app` (dev) serve para desenvolver a interface, com recarga
automática; um perfil no `Cargo.toml` otimiza as dependências de criptografia
mesmo em debug para o tornar tolerável, mas nunca iguala a versão final.

### Porque não `cargo build`

Um `cargo build -p pombo-correio-app` compila e corre — mas abre uma janela com
**"Could not connect to localhost: Connection refused"**.

O `cargo` não sabe nada sobre a interface. Não executa o `beforeBuildCommand`
que gera o `dist/`, não embebe esses ficheiros no binário, e deixa lá o
`devUrl` a apontar para o servidor de desenvolvimento do Vite — que não está a
correr. A CLI do Tauri é que trata das três coisas.

O sintoma engana porque **o resto da aplicação funciona à mesma**: fica à
escuta, é descoberta na rede e recebe ficheiros correctamente. Só a janela é que
está vazia. Um teste que só verifique que o processo não rebenta não apanha
isto — tem de se confirmar que a interface desenha.

## Linha de comandos

Esta sim, compila-se com o `cargo`:

```sh
cargo build --release -p pombo-correio

./target/release/pombo receber
./target/release/pombo dispositivos
./target/release/pombo enviar foto.jpg "Portátil"
./target/release/pombo enviar foto.jpg 100.64.0.5:53318   # fora da rede local
./target/release/pombo identidade
```

`enviar` sai com 0 se o ficheiro chegou, 1 se falhou e 2 se foi cancelado.

Os dois lados têm de ter a mesma versão do formato de fio; se não tiverem, a
recusa diz para atualizar a app mais antiga.

Usa `-p pombo-correio`: sem isso o `--release` arrasta a árvore de dependências
do Tauri, que é enorme e demora minutos.

## Firewall

Para receber, o aparelho tem de deixar entrar a porta 53318 (TCP) e a
descoberta (5353 UDP). Sem isso fica «à escuta» e ninguém lhe chega. Abre-as só
para a rede de casa (troca a gama pela tua).

```sh
# Linux com ufw
sudo ufw allow from 192.168.0.0/24 to any port 53318 proto tcp
sudo ufw allow from 192.168.0.0/24 to any port 5353 proto udp
```

```powershell
# Windows, num PowerShell de administrador, com a rede marcada como privada
New-NetFirewallRule -DisplayName "Pombo-Correio" -Direction Inbound -Action Allow -Profile Private -Protocol TCP -LocalPort 53318
New-NetFirewallRule -DisplayName "Pombo-Correio (descoberta)" -Direction Inbound -Action Allow -Profile Private -Protocol UDP -LocalPort 5353
```

## Testes

```sh
scripts/testar.sh            # tudo o que se prova nesta máquina
scripts/testar.sh --rapido   # sem processos reais nem rede simulada
scripts/testar.sh --mutacao  # demora; precisa de cargo-mutants
scripts/testar.sh --fuzz 120 # precisa de cargo-fuzz e do Rust nightly
```

| O quê | Onde |
|---|---|
| unidade e integração em Rust, incluindo falhas a meio | `cargo test --workspace` |
| compatibilidade com o que já foi escrito e enviado | `rede/tests/compatibilidade.rs` |
| propriedades para qualquer entrada | `core/tests/propriedades.rs` |
| lógica da interface | `cd ui && npm test` |
| processos reais, `kill -9`, retoma | `scripts/processos.sh` (ou `--remoto HOST IP`) |
| atraso, perdas e cortes silenciosos (só Linux, simulados) | `scripts/rede-simulada.sh` |
| fuzz do que chega da rede | `rede/fuzz/` |
| Linux x64 e ARM64, Windows, macOS, compilação Android | `.github/workflows/testes.yml` |

Entre aparelhos reais (o que cada um precisa está no topo do guião):

| O quê | Guião |
|---|---|
| deste computador para um Android, por Wi-Fi, com cortes e retoma | `scripts/android.sh` |
| de um Android para um computador, com fotos e vídeos com localização | `scripts/android-envia.sh` |
| entre um Linux e um Windows, nos dois sentidos | `scripts/windows.sh` |

## Android

Compila-se num Linux com o [mise](https://mise.jdx.dev) (para o Java 17) e
Python 3.

```sh
scripts/preparar-android.sh  # uma vez, num terminal: aceitas as licenças da Google
scripts/apk.sh               # APK de release para ARM64, assinado
scripts/apk.sh --teste       # variante de teste, que convive com a instalada
~/Android/Sdk/platform-tools/adb install -r CAMINHO.apk   # o caminho é o que o apk.sh mostra
```

Sem chave de assinatura o APK não se instala. Cria-a uma vez (o `keytool` vem
com o Java: `mise exec java@temurin-17 -- keytool …`):

```sh
mkdir -p ~/.config/pombo-correio
keytool -genkeypair -keystore ~/.config/pombo-correio/assinatura.jks \
  -alias pombo -keyalg RSA -keysize 4096 -validity 10000
```

e descreve-a em `~/.config/pombo-correio/assinatura.properties` (outro sítio:
variável `POMBO_ASSINATURA`):

```properties
ficheiro=/home/UTILIZADOR/.config/pombo-correio/assinatura.jks
senha=A_SENHA
alcunha=pombo
```

Os dois ficheiros ficam **fora do repositório**. **Guarda uma cópia dos dois fora
deste computador:** sem eles, uma versão nova não atualiza a instalada, e é
preciso desinstalar (a identidade e os ficheiros recebidos perdem-se).

## Métricas de diagnóstico

Cada transferência regista o que fez em `<dados>/metricas/eventos.jsonl` — uma
linha JSON por acontecimento. Serve para diagnosticar problemas entre
dispositivos, que quem desenvolve não consegue observar de outra forma.

O acontecimento mais útil é o `rececao_fim` (e as amostras `rececao_amostra` a
cada segundo), com o **tempo por fase**:

```
{"tipo":"rececao_fim","mb_por_s":99.4,"rede_ms":366,"decifra_ms":1146,"verifica_ms":197,"disco_ms":158,...}
```

Como ler: a fase que domina é o gargalo.
- `disco_ms` alto numa placa ARM → o cartão SD é o limite (troca por NVMe).
- `rede_ms` alto → a ligação, ou o outro lado a enviar devagar.
- `decifra_ms` alto → CPU (esperado que seja a maior fatia; só é problema se o
  total for lento e as outras fases forem baixas).

Para inspecionar, do lado que recebe:

```sh
tail -n 5 ~/.local/share/pt.pombo.correio/metricas/eventos.jsonl        # app
tail -n 5 ~/.local/share/pombo/metricas/eventos.jsonl                   # CLI
```

## Onde ficam os dados

| Sistema | Caminho |
|---|---|
| Linux | `~/.local/share/pombo` (CLI) · `~/.local/share/pt.pombo.correio` (app) |
| Windows | `%APPDATA%\pombo` · `%APPDATA%\pt.pombo.correio` |
| macOS | `~/.local/share/pombo` (CLI) · `~/Library/Application Support/pt.pombo.correio` (app) |
| Android | `/data/data/pt.pombo.correio/` (privada; só a variante de teste se inspeciona, com `adb shell run-as`) |

No terminal, `--dados PASTA` escolhe outra.

Lá dentro: `identidade` (chaves privadas, `0600` em Unix), `conhecidos.json` e
`recebidos/`.

Apagar a `identidade` cria um dispositivo novo aos olhos dos outros, e o número
de segurança muda — os outros voltam a avisar que é um dispositivo desconhecido.
