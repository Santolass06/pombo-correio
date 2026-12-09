#!/usr/bin/env bash
if [ "${1:-}" = --help ] || [ "${1:-}" = -h ]; then
  cat <<'HELP'
Installs what is missing to build the Android app, all in your home folder
and without `sudo`. Run it **in a terminal**: `sdkmanager` shows Google's
licences and you are the one who accepts them.

Notes:
  - The name and SHA-1 of the latest command-line tools.
HELP
  exit 0
fi
set -euo pipefail

SDK=${ANDROID_HOME:-$HOME/Android/Sdk}
NDK=28.2.13676358
REPOSITORY=https://dl.google.com/android/repository

command -v mise >/dev/null || { echo "mise missing"; exit 1; }
mise install -q java@temurin-17
JAVA_HOME=$(mise where java@temurin-17)
export JAVA_HOME

MANAGER=$SDK/cmdline-tools/latest/bin/sdkmanager
if [ ! -x "$MANAGER" ]; then
  tmp=$(mktemp -d /var/tmp/pombo-sdk.XXXXXX)
  trap 'rm -rf "$tmp"' EXIT
  curl -fsSL "$REPOSITORY/repository2-3.xml" -o "$tmp/list.xml"
  read -r name sum < <(python3 -I - "$tmp/list.xml" <<'PY'
import re, sys, xml.etree.ElementTree as ET
found = []
for a in ET.parse(sys.argv[1]).iter("complete"):
    url = a.findtext("url") or ""
    m = re.fullmatch(r"commandlinetools-linux-(\d+)_latest\.zip", url)
    if m:
        found.append((int(m[1]), url, a.findtext("checksum")))
print(*max(found)[1:])
PY
  )
  echo "Downloading $name"
  curl -fL "$REPOSITORY/$name" -o "$tmp/tools.zip"
  echo "$sum  $tmp/tools.zip" | sha1sum -c --quiet
  unzip -q "$tmp/tools.zip" -d "$tmp/out"
  mkdir -p "$SDK/cmdline-tools"
  mv "$tmp/out/cmdline-tools" "$SDK/cmdline-tools/latest"
fi

"$MANAGER" --licenses
"$MANAGER" "platform-tools" "platforms;android-36" "build-tools;36.0.0" "ndk;$NDK"
rustup target add aarch64-linux-android armv7-linux-androideabi i686-linux-android x86_64-linux-android

echo
echo "Done. To build the app: scripts/apk.sh"
echo "adb is at $SDK/platform-tools/adb"
