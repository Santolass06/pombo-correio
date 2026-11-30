#!/usr/bin/env bash
# Instala o que falta para compilar a app Android, tudo na tua pasta pessoal e
# sem `sudo`. Corre-o **num terminal**: o `sdkmanager` mostra as licenças da
# Google e és tu que as aceitas.
set -euo pipefail

SDK=${ANDROID_HOME:-$HOME/Android/Sdk}
NDK=28.2.13676358
REPOSITORIO=https://dl.google.com/android/repository

command -v mise >/dev/null || { echo "falta o mise"; exit 1; }
mise install -q java@temurin-17
JAVA_HOME=$(mise where java@temurin-17)
export JAVA_HOME

GESTOR=$SDK/cmdline-tools/latest/bin/sdkmanager
if [ ! -x "$GESTOR" ]; then
  tmp=$(mktemp -d)
  trap 'rm -rf "$tmp"' EXIT
  curl -fsSL "$REPOSITORIO/repository2-3.xml" -o "$tmp/lista.xml"
  # O nome e o SHA-1 da versão mais recente das ferramentas de linha de comandos.
  read -r nome soma < <(python3 -I - "$tmp/lista.xml" <<'PY'
import re, sys, xml.etree.ElementTree as ET
achados = []
for a in ET.parse(sys.argv[1]).iter("complete"):
    url = a.findtext("url") or ""
    m = re.fullmatch(r"commandlinetools-linux-(\d+)_latest\.zip", url)
    if m:
        achados.append((int(m[1]), url, a.findtext("checksum")))
print(*max(achados)[1:])
PY
  )
  echo "A descarregar $nome"
  curl -fL "$REPOSITORIO/$nome" -o "$tmp/ferramentas.zip"
  echo "$soma  $tmp/ferramentas.zip" | sha1sum -c --quiet
  unzip -q "$tmp/ferramentas.zip" -d "$tmp/fora"
  mkdir -p "$SDK/cmdline-tools"
  mv "$tmp/fora/cmdline-tools" "$SDK/cmdline-tools/latest"
fi

"$GESTOR" --licenses
"$GESTOR" "platform-tools" "platforms;android-36" "build-tools;36.0.0" "ndk;$NDK"
rustup target add aarch64-linux-android armv7-linux-androideabi i686-linux-android x86_64-linux-android

echo
echo "Pronto. Para compilar a app: scripts/apk.sh"
echo "O adb ficou em $SDK/platform-tools/adb"
