# Pombo-Correio: where things are and where to go

File sharing between the devices at home, byte for byte, without handing
content to third parties. Android, iOS (PWA), macOS, Windows, Linux x64 and
arm64: no platform is left behind. Public repository: no secret and nothing
personal goes into it.

## Where each thing lives

| Folder | What |
|---|---|
| `core/` | pure Rust: protocol, identity, encryption, Merkle chunks |
| `net/` | discovery, sending, receiving; it does not write to the terminal, it talks through `Event` |
| `relay/` | `pombo-relay`: keeps sealed deposits for a device that is away; holds no key ([S8](plan/sprints/s08-relay.md)) |
| `cli/` | the `pombo` binary: a listener that prints the events |
| `web/` | the page a guest opens: `core` as WebAssembly, checked by `scripts/web.sh` ([S9](plan/sprints/s09-browser-and-iphone.md)) |
| `ui/` | the app, Tauri v2 + Svelte 5; `src-tauri/` is the bridge to the network |
| `scripts/` | real runs (`test.sh` runs everything this machine can prove) |
| `proofs/` | Lean proofs of pure logic, each tied to the code by a differential test ([README](proofs/README.md)) |
| `plan/` | the plan: direction, sprints, rules, architecture ([CONTEXT.md](plan/CONTEXT.md)) |

## Commands

They live here, against the rule that the entry only routes, because almost
every session uses them.

```sh
cd ui && npm run app          # the app in dev; built through the Tauri CLI, NEVER through cargo
cd ui && npm run app:build    # release, what is used for real
cargo build --release -p pombo-correio     # the terminal; -p, or it drags Tauri in
cargo test --workspace && cargo clippy --workspace --all-targets   # clippy must give zero
cd ui && npm run check && npm test
scripts/test.sh               # everything this machine proves
```

## Where to go

| If you are going to… | Read | And stop at |
|---|---|---|
| find out what comes next | [plan/CONTEXT.md](plan/CONTEXT.md) | the current sprint |
| design or implement a feature | [plan/rules.md](plan/rules.md) (8 to 10) and the sprint file | the written design, with its failure paths |
| touch Android, timing-sensitive tests or the network | [plan/pitfalls.md](plan/pitfalls.md) | the pitfall that applies |
| understand an architecture decision | [plan/architecture.md](plan/architecture.md) | its section |
| run or try something by hand | [RUNNING.md](RUNNING.md) | the command |
| close a sprint | [plan/rules.md](plan/rules.md) (3, 10, 11 and the CI) | a green CI and the validation between machines |

## Not negotiable

- Design before implementing anything with two ends; a pre-mortem for
  protocol changes; say where something was proven (loopback is not between
  machines).
- Every non-trivial piece of logic leaves a test that fails if it breaks.
- A mistake that already happened is locked with an API, a lint or a test,
  not with prose; the code has no comments ([rule 14](plan/rules.md)).
- Everything in the repository is in English: code, texts a person reads,
  commits and `plan/` ([rules](plan/rules.md)); a guard keeps it so.
- No subagents; push and merge only after asking.
