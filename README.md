# Pombo-Correio

Partilha de ficheiros entre os dispositivos de casa, **byte a byte** e sem
entregar conteúdo a serviços de terceiros. O que chega é igual ao que saiu: sem
recompressão nem conversões.

> **Em desenvolvimento.** Ainda não há versões publicadas: compila-se a partir
> do código. Usa-o apenas numa rede em que confies (ver
> [Segurança](#segurança)).

## O que faz hoje

- Envia e recebe na **rede local**, de aparelho para aparelho, sem servidor pelo
  meio. Os aparelhos encontram-se sozinhos (mDNS).
- Cifra o conteúdo, o nome e o tamanho declarado de cada ficheiro.
- Verifica cada bloco de 1 MiB (BLAKE3) e **retoma** o que ficou a meio:
  basta repetir o envio.
- Cancela de qualquer um dos lados, guardando o que já passou.
- Não duplica um ficheiro que já lá está; um diferente com o mesmo nome fica
  como `nome (1)`.
- Mostra um número de segurança quando recebe de um dispositivo pela primeira
  vez.
- Tem uma **aplicação gráfica** e um **programa de terminal** (`pombo`), com a
  mesma lógica de transferência.

Fora da rede local não há ainda caminho próprio: só funciona se os dois lados já
se alcançarem (por exemplo, numa VPN), escrevendo o endereço no terminal.

## Plataformas

«Validado» quer dizer experimentado entre máquinas reais; compilar ou passar os
testes automáticos não chega. O pormenor de cada ensaio, com datas, está no
[PLANO.md](PLANO.md).

| Sistema | Estado |
|---|---|
| Linux x86-64 | validado |
| Linux ARM64 | só testes automáticos |
| Windows 11 | terminal e janela validados antes das últimas correções, que aí só passaram nos testes automáticos; por ensaiar o envio da janela para Linux |
| Android 8 ou mais recente | validado no 16; no 11 e no 14 só em emulador (no 11, com o WebView de origem, recebe mas a janela fica em branco); as restantes versões por ensaiar |
| macOS | só testes automáticos; **nunca experimentado num aparelho** |
| iPhone e iPad | ainda não há nada (previsto como app web) |

## Segurança

O conteúdo vai cifrado (XChaCha20-Poly1305, com uma chave nova por oferta,
fechada para a chave do destino) e o manifesto vai assinado por quem envia
(Ed25519). O que **ainda não** está protegido:

- **Quem envia não confirma o destino.** Um aparelho na mesma rede que se faça
  passar por outro recebe o ficheiro e consegue abri-lo. É a primeira correção
  prevista.
- **Quem recebe aceita de qualquer um.** Não há lista de membros nem pergunta
  antes de guardar: quem chegar à porta 53318 pode enviar ficheiros.
- O transporte é HTTP simples. Quem observe a rede vê os nomes e as chaves
  públicas dos dispositivos e o volume transferido.
- Os avisos de cancelamento não são autenticados.
- A chave privada de cada dispositivo fica num ficheiro por cifrar (em Linux e
  macOS, legível só pelo dono).

Não exponhas a porta à internet.

## Começar

Precisas do [Rust](https://rustup.rs) estável. Para a aplicação gráfica, também
do Node 24 e dos
[pré-requisitos do Tauri](https://v2.tauri.app/start/prerequisites/). Em Ubuntu:

```sh
sudo apt-get install libwebkit2gtk-4.1-dev libappindicator3-dev librsvg2-dev libdbus-1-dev patchelf
```

### Aplicação gráfica

```sh
cd ui
npm install
npm run app:build
../target/release/pombo-correio-app
```

Abre-a nos dois aparelhos, na mesma rede, escolhe o destino na lista e o
ficheiro a enviar. Só recebe enquanto estiver aberta. O que chega fica na pasta
`recebidos` dos dados da app ([onde fica](COMO_CORRER.md#onde-ficam-os-dados)).

### Terminal

```sh
cargo build --release -p pombo-correio

./target/release/pombo receber                         # num aparelho
./target/release/pombo dispositivos                    # no outro: quem está à espera
./target/release/pombo enviar foto.jpg "Portátil"      # pelo nome
./target/release/pombo enviar foto.jpg 192.168.0.20:53318   # ou pelo endereço
```

Envia um ficheiro de cada vez; pastas não.

### Android

Compilar, assinar e instalar: ver
[COMO_CORRER.md](COMO_CORRER.md#android). A saber antes de usar:

- A app pede acesso às «fotos e vídeos». Sem ele o Android **apaga a
  localização** das fotos e vídeos enviados; a app envia na mesma e avisa.
- Os ficheiros recebidos ficam na pasta privada da app, que ainda não os sabe
  abrir nem exportar. **Desinstalar apaga-os.**
- Partilhar de outra app para o Pombo-Correio também envia, mais do que um
  ficheiro de cada vez se for preciso.
- Recebe em segundo plano, até a app ser fechada. Se um fabricante a restringir
  para poupar bateria, deixa de receber.
- Precisa de um Android System WebView atualizado (Chrome 85 ou mais recente);
  com um mais antigo a janela fica em branco.

### Se não chega nada

A firewall do aparelho que recebe tem de deixar entrar a porta 53318 (TCP) e a
descoberta (5353 UDP): ver [COMO_CORRER.md](COMO_CORRER.md#firewall). No
Windows, o antivírus pode bloquear o programa, que ainda não é assinado.

## O que está previsto

Pela ordem do [PLANO.md](PLANO.md): inscrição e revogação de dispositivos por um
administrador, um servidor próprio de passagem para funcionar fora de casa,
envio por link ou QR para quem não tem a app (incluindo o iPhone), ferramentas
de apoio à distância e, no fim, o acabamento visual. Nada disto existe ainda.

## Código

| Pasta | O que é |
|---|---|
| `core/` | Rust puro: protocolo, identidade, cifra e blocos |
| `rede/` | descoberta, envio e receção |
| `cli/` | o programa `pombo` |
| `ui/` | a aplicação: Tauri 2 e Svelte 5; a ponte para a rede está em `ui/src-tauri/` |
| `scripts/` | testes e ensaios entre aparelhos |
| `design/` | maqueta da interface |

```sh
scripts/testar.sh   # tudo o que se prova numa só máquina
```

Mais em [COMO_CORRER.md](COMO_CORRER.md).
