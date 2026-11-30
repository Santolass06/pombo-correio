#!/usr/bin/env bash
# Compila o APK de release para ARM64 e confirma com que chave ficou assinado.
# A chave vem de ~/.config/pombo-correio/assinatura.properties (fora do
# repositório); sem ela o APK sai por assinar e o Android não o instala.
#
#   scripts/apk.sh            # a app a sério (pt.pombo.correio)
#   scripts/apk.sh --teste    # pt.pombo.correio.teste: convive com a instalada
set -euo pipefail
cd "$(dirname "$0")/.."
if [ "${1:-}" = --teste ]; then export POMBO_SUFIXO=.teste; else unset POMBO_SUFIXO; fi

export ANDROID_HOME=${ANDROID_HOME:-$HOME/Android/Sdk}
export NDK_HOME=${NDK_HOME:-$ANDROID_HOME/ndk/28.2.13676358}
JAVA_HOME=$(mise where java@temurin-17)
export JAVA_HOME
# O `apksigner` procura o `java` no PATH, não em JAVA_HOME.
export PATH="$JAVA_HOME/bin:$PATH"
[ -d "$NDK_HOME" ] || { echo "falta o SDK Android — corre scripts/preparar-android.sh"; exit 1; }

(cd ui && { [ -d node_modules ] || npm ci; } && npx tauri android build --apk --target aarch64)

apk=$(find ui/src-tauri/gen/android/app/build/outputs/apk -name '*release*.apk' -mmin -30 | head -n1)
[ -n "$apk" ] || { echo "não encontrei o APK acabado de compilar"; exit 1; }
echo "APK: $apk"
"$ANDROID_HOME/build-tools/36.0.0/apksigner" verify --print-certs "$apk" | grep -E 'SHA-256|DN'
