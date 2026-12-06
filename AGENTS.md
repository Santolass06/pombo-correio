# Pombo-Correio — onde estou e para onde ir

Partilha de ficheiros entre os dispositivos de casa, byte a byte, sem entregar
conteúdo a terceiros. Android, iOS (PWA), macOS, Windows, Linux x64 e arm64:
nenhuma plataforma fica para trás. Repositório público: nenhum segredo nem nada
pessoal entra nele.

## Onde vive cada coisa

| Pasta | O quê |
|---|---|
| `core/` | Rust puro: protocolo, identidade, cifra, blocos Merkle |
| `net/` | descoberta, envio, receção; não escreve no terminal, comunica por `Event` |
| `cli/` | o binário `pombo`: um ouvinte que imprime os eventos |
| `ui/` | a app, Tauri v2 + Svelte 5; `src-tauri/` é a ponte para a rede |
| `scripts/` | ensaios reais (`test.sh` corre tudo o que esta máquina prova) |
| `plan/` | o plano: rumo, sprints, regras, arquitetura ([CONTEXT.md](plan/CONTEXT.md)) |

## Comandos

Ficam aqui, contra a regra de a entrada só encaminhar, porque se usam em
quase todas as sessões.

```sh
cd ui && npm run app          # a app em dev; compila-se pela CLI do Tauri, NUNCA por cargo
cd ui && npm run app:build    # release, o que se usa a sério
cargo build --release -p pombo-correio     # o terminal; -p, senão arrasta o Tauri
cargo test --workspace && cargo clippy --workspace --all-targets   # o clippy tem de dar zero
cd ui && npm run check && npm test
scripts/test.sh               # tudo o que se prova nesta máquina
```

## Para onde ir

| Se vais… | Lê | E para em |
|---|---|---|
| saber o que vem a seguir | [plan/CONTEXT.md](plan/CONTEXT.md) | o sprint em curso |
| desenhar ou implementar uma funcionalidade | [plan/rules.md](plan/rules.md) (8 a 10) e o ficheiro do sprint | o desenho escrito, com os caminhos de falha |
| mexer no Android, em testes com timing ou na rede | [plan/pitfalls.md](plan/pitfalls.md) | a armadilha que se aplica |
| perceber uma decisão de arquitetura | [plan/architecture.md](plan/architecture.md) | a secção dela |
| correr ou ensaiar à mão | [COMO_CORRER.md](COMO_CORRER.md) | o comando |
| fechar um sprint | [plan/rules.md](plan/rules.md) (3, 10, 11 e a CI) | a CI verde e a validação entre máquinas |

## O que não se negocia

- Desenhar antes de implementar o que tem duas pontas; pré-mortem para mudanças
  de protocolo; dizer onde algo foi provado (loopback não é entre máquinas).
- Cada lógica não-trivial deixa um teste que falha se ela partir.
- Um erro que já aconteceu trava-se com uma API, uma lint ou um teste, não com
  prosa; o código não tem comentários ([regra 14](plan/rules.md)).
- Código em inglês; o que uma pessoa lê, commits e `plan/` em pt-PT
  ([regras](plan/rules.md)).
- Sem subagentes; push e merge só depois de perguntar.
