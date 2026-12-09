#!/usr/bin/env bash
if [ "${1:-}" = --help ] || [ "${1:-}" = -h ]; then
  cat <<'HELP'
Builds the release APK for ARM64 and confirms which key signed it.
The key comes from ~/.config/pombo-correio/signing.properties (outside
the repository); without it the APK comes out unsigned and Android does not
install it.

  scripts/apk.sh            # the real app (pt.pombo.correio)
  scripts/apk.sh --test     # pt.pombo.correio.test: lives alongside the installed one

Notes:
  - `apksigner` looks for `java` in PATH, not in JAVA_HOME.
  - `npm ci` again when the lock changed (see scripts/test.sh).
HELP
  exit 0
fi
set -euo pipefail
cd "$(dirname "$0")/.."
if [ "${1:-}" = --test ]; then export POMBO_SUFFIX=.test; else unset POMBO_SUFFIX; fi

export ANDROID_HOME=${ANDROID_HOME:-$HOME/Android/Sdk}
export NDK_HOME=${NDK_HOME:-$ANDROID_HOME/ndk/28.2.13676358}
JAVA_HOME=$(mise where java@temurin-17)
export JAVA_HOME
export PATH="$JAVA_HOME/bin:$PATH"
[ -d "$NDK_HOME" ] || { echo "Android SDK missing: run scripts/prepare-android.sh"; exit 1; }

(cd ui && { [ node_modules/.package-lock.json -nt package-lock.json ] || npm ci; } && npx tauri android build --apk --target aarch64)

apk=$(find ui/src-tauri/gen/android/app/build/outputs/apk -name '*release*.apk' -mmin -30 | head -n1)
[ -n "$apk" ] || { echo "could not find the freshly built APK"; exit 1; }
echo "APK: $apk"
"$ANDROID_HOME/build-tools/36.0.0/apksigner" verify --print-certs "$apk" | grep -E 'SHA-256|DN'
