#!/usr/bin/env bash
if [ "${1:-}" = --help ] || [ "${1:-}" = -h ]; then
  cat <<'HELP'
Gives back the space that builds and tests leave behind. Part of closing a
sprint (plan/rules.md, 3).

  scripts/clean.sh          # deletes
  scripts/clean.sh --list   # only shows what it would delete

Deletes only what the commands make again, and nothing a running program uses:
  - in target/: every build but the release programs and the relay's files
  - net/fuzz/target: the fuzzer's own build
  - in /var/tmp: what this project's tests (pombo-<name>-<process>), scripts
    and cargo-mutants (copies of the tree) left when they were stopped; the
    last two only after two hours, since a running script does not always
    hold its folder open
The next build takes some minutes more.
HELP
  exit 0
fi
set -euo pipefail
cd "$(dirname "$0")/.."
ROOT=$PWD TEMP=${TEMP_ROOT:-/var/tmp}

busy=$({ for p in /proc/[0-9]*; do readlink "$p/cwd" "$p/exe" "$p"/fd/* 2>/dev/null || true; done; } \
  | awk -v a="$TEMP/" -v b="$ROOT/target/" '{ for (k = 1; k <= 2; k++) { base = k == 1 ? a : b
      if (index($0, base) == 1) { split(substr($0, length(base) + 1), part, "/"); print base part[1] } } }' | sort -u)

found=()
for d in "$ROOT"/target/*/; do
  d=${d%/}
  case ${d##*/} in release | relay) ;; *) found+=("$d") ;; esac
done
[ ! -d "$ROOT/net/fuzz/target" ] || found+=("$ROOT/net/fuzz/target")
while IFS= read -r d; do
  if [[ $d =~ -([0-9]+)(-[0-9]+)?$ ]] && [ ! -e "/proc/${BASH_REMATCH[1]}" ]; then found+=("$d"); fi
done < <(find "$TEMP" -maxdepth 1 -user "$(id -un)" -name 'pombo-*-[0-9]*')
while IFS= read -r d; do found+=("$d"); done < <(find "$TEMP" -maxdepth 1 -type d -user "$(id -un)" -mmin +120 \
  \( -name 'cargo-mutants-pombo-*.tmp' -o -regextype posix-extended -regex '.*/pombo-((tests|family|processes|power-cut|relay-build|android-relay|android-send|android|windows|network|relay-remote)\.[A-Za-z0-9]{6}|(app|admin|terminal|metrics)\.[A-Za-z0-9_]{8})' \))

mapfile -t going < <(printf '%s\n' "${found[@]}" | grep -vxFf <(echo "${busy:-none}") || true)
printf '%s\n' "${found[@]}" | grep -xFf <(echo "${busy:-none}") | sed 's/^/in use, kept: /' || true
[ ${#going[@]} -gt 0 ] || { echo "nothing to clean"; exit 0; }
printf '%s\n' "${going[@]}" | sed -E 's/-[0-9]+(-[0-9]+)?$/-…/; s/\.[A-Za-z0-9]{6}$/.…/' | sort | uniq -c | sort -rn | awk 'NR <= 25'
[ "${1:-}" = --list ] && exit 0
before=$(df --output=avail -k "$ROOT" | tail -n1)
printf '%s\0' "${going[@]}" | xargs -0 rm -rf --
echo "${#going[@]} folders deleted, $((($(df --output=avail -k "$ROOT" | tail -n1) - before) / 1048576)) GB given back"
