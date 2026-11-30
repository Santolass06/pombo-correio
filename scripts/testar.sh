#!/usr/bin/env bash
# Todas as verificações desta máquina, com um comando.
#
#   scripts/testar.sh              # testes, clippy, interface e processos reais
#   scripts/testar.sh --rapido     # sem os processos reais
#   scripts/testar.sh --mutacao    # só a mutação (demora; precisa de cargo-mutants)
#   scripts/testar.sh --fuzz [s]   # só o fuzz, s segundos por alvo (precisa de
#                                  # cargo-fuzz e do Rust nightly)
set -euo pipefail
cd "$(dirname "$0")/.."

passo() { printf '\n== %s\n' "$*"; }

if [ "${1:-}" = --mutacao ]; then
  exec cargo mutants -p pombo-correio-core -p pombo-correio-rede \
    --test-package pombo-correio-core,pombo-correio-rede,pombo-correio
fi
if [ "${1:-}" = --fuzz ]; then
  cd core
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
fi

passo "tudo certo"
