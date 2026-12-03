#!/usr/bin/env bash
# Todas as verificações desta máquina, com um comando.
#
#   scripts/testar.sh              # testes, clippy, interface, processos reais e
#                                  # rede simulada (esta onde o sistema deixar)
#   scripts/testar.sh --rapido     # sem os processos reais nem a rede
#   scripts/testar.sh --mutacao    # só a mutação (demora; precisa de cargo-mutants)
#   scripts/testar.sh --fuzz [s]   # só o fuzz, s segundos por alvo (precisa de
#                                  # cargo-fuzz e do Rust nightly)
set -euo pipefail
cd "$(dirname "$0")/.."

passo() { printf '\n== %s\n' "$*"; }

if [ "${1:-}" = --mutacao ]; then
  # `/tmp` costuma ser memória, e cada cópia compila a árvore inteira.
  TMPDIR=${TMPDIR:-/var/tmp} exec cargo mutants \
    -p pombo-correio-core -p pombo-correio-rede \
    --test-package pombo-correio-core,pombo-correio-rede,pombo-correio \
    --jobs "${TAREFAS:-4}" --timeout 120 -o target/mutacao
fi
if [ "${1:-}" = --fuzz ]; then
  cd rede
  # Sementes: sem exemplos válidos o fuzz mal passa do primeiro `{`.
  mkdir -p fuzz/corpus/oferta fuzz/corpus/manifesto
  cp tests/vetores/v*/oferta.json fuzz/corpus/oferta/
  printf '{"name":"f","size":0,"chunk_size":1048576,"root":[%s0],"chunks":[]}' \
    "$(printf '0,%.0s' $(seq 31))" >fuzz/corpus/manifesto/vazio.json
  for alvo in $(cargo +nightly fuzz list); do
    passo "fuzz: $alvo"
    cargo +nightly fuzz run "$alvo" -- -max_total_time="${2:-60}" -rss_limit_mb=2048
  done
  exit 0
fi

# A app embebe a interface compilada, por isso esta vem primeiro.
passo "interface: dependências, testes, tipos e construção"
(cd ui && { [ -d node_modules ] || npm ci; } && npm test && npm run check && npm run build)

passo "testes"
cargo test --workspace

passo "clippy, sem um único aviso"
cargo clippy --workspace --all-targets -- -D warnings

if [ "${1:-}" != --rapido ]; then
  passo "processos reais"
  cargo build --release -p pombo-correio
  scripts/processos.sh

  passo "família: criar, papel, ficheiro cifrado"
  scripts/familia.sh
  if command -v python3 >/dev/null; then
    python3 -I scripts/terminal.py
  else
    echo "  SALTADO: sem python3 para o teste no terminal (eco e Ctrl+C)"
  fi

  passo "app: a interface a sério, conduzida por WebDriver"
  if [ -n "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ] && { command -v tauri-driver || [ -x ~/.cargo/bin/tauri-driver ]; } >/dev/null \
     && command -v WebKitWebDriver >/dev/null && command -v python3 >/dev/null; then
    (cd ui && npm run tauri build -- --debug --no-bundle)
    python3 -I scripts/conduzir.py
  else
    echo "  SALTADO: precisa de ecrã, tauri-driver, WebKitWebDriver e python3"
  fi

  passo "rede simulada: atraso, perdas e cortes"
  if unshare -rn true 2>/dev/null; then
    scripts/rede-simulada.sh
  else
    echo "  SALTADO: este sistema não deixa criar espaços de rede sem privilégios"
  fi
fi

passo "tudo certo"
