#!/usr/bin/env bash
# Builds the release APK for ARM64 and confirms which key signed it.
# The key comes from ~/.config/pombo-correio/assinatura.properties (outside
# the repository); without it the APK comes out unsigned and Android does not
# install it.
#
#   scripts/apk.sh            # the real app (pt.pombo.correio)
#   scripts/apk.sh --test     # pt.pombo.correio.teste: lives alongside the installed one
set -euo pipefail
cd "$(dirname "$0")/.."
if [ "${1:-}" = --test ]; then export POMBO_SUFFIX=.teste; else unset POMBO_SUFFIX; fi

export ANDROID_HOME=${ANDROID_HOME:-$HOME/Android/Sdk}
export NDK_HOME=${NDK_HOME:-$ANDROID_HOME/ndk/28.2.13676358}
JAVA_HOME=$(mise where java@temurin-17)
export JAVA_HOME
# `apksigner` looks for `java` in PATH, not in JAVA_HOME.
export PATH="$JAVA_HOME/bin:$PATH"
[ -d "$NDK_HOME" ] || { echo "Android SDK missing: run scripts/prepare-android.sh"; exit 1; }

(cd ui && { [ -d node_modules ] || npm ci; } && npx tauri android build --apk --target aarch64)

apk=$(find ui/src-tauri/gen/android/app/build/outputs/apk -name '*release*.apk' -mmin -30 | head -n1)
[ -n "$apk" ] || { echo "could not find the freshly built APK"; exit 1; }
echo "APK: $apk"
"$ANDROID_HOME/build-tools/36.0.0/apksigner" verify --print-certs "$apk" | grep -E 'SHA-256|DN'
