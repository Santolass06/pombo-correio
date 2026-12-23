#!/usr/bin/env bash
if [ "${1:-}" = --help ] || [ "${1:-}" = -h ]; then
  cat <<'HELP'
Checks the TLA+ models in plan/tla with TLC: each *.cfg holds, except
those named in EXPECTED_TO_FAIL, which must find their counterexample.

  scripts/tla.sh        # needs java (JAVA=path) and tla2tools.jar (TLA2TOOLS=path)
HELP
  exit 0
fi
set -u
ROOT=$(cd "$(dirname "$0")/.." && pwd)
JAR=${TLA2TOOLS:-$HOME/.local/share/tla2tools/tla2tools.jar}
EXPECTED_TO_FAIL="CancelAgree TakeOverAgree"
JAVA=${JAVA:-$(ls -d "$HOME"/.local/share/mise/installs/java/*/bin/java 2>/dev/null | tail -1)}
JAVA=${JAVA:-java}
[ -f "$JAR" ] && "$JAVA" -version >/dev/null 2>&1 || { echo "  SKIPPED: needs java and $JAR"; exit 0; }
cd "$ROOT/plan/tla" || exit 2
failures=0
for cfg in *.cfg; do
  name=${cfg%.cfg} module=${name%Agree}
  out=$("$JAVA" -XX:+UseParallelGC -cp "$JAR" tlc2.TLC -workers auto -deadlock -noGenerateSpecTE -metadir /var/tmp/pombo-tlc \
        -config "$cfg" "$module.tla" 2>&1)
  if grep -q "Model checking completed. No error has been found" <<<"$out"; then
    held=1
  else
    held=0
  fi
  if [[ " $EXPECTED_TO_FAIL " == *" $name "* ]]; then
    if [ $held = 0 ] && grep -q "is violated" <<<"$out"; then
      echo "  ok: $name finds its counterexample, as expected"
    else
      echo "  FAILED: $name should have found a counterexample"; failures=$((failures + 1))
    fi
  elif [ $held = 1 ]; then
    echo "  ok: $name holds ($(grep -o '[0-9,]* distinct states found' <<<"$out" | head -1))"
  else
    echo "  FAILED: $name"; grep -E "violated|Error|State [0-9]+:" <<<"$out" | head -20
    failures=$((failures + 1))
  fi
done
rm -rf /var/tmp/pombo-tlc
exit $((failures > 0))
