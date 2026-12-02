#!/usr/bin/env bash
# Downloads the Extension Framework JAR that the plugin is built against and
# checks its SHA-256. Prints the path of the JAR on stdout; use it as EF_JAR for
# plugin/scripts/build.sh. Usage: fetch-ef.sh <folder to keep the JAR in>
#
# The JAR comes from the open dependency folder of extension.2c8.com. It is a
# SNAPSHOT, so the checksum is pinned: if 2c8 replaces the file, this fails
# instead of building against something unknown. The plugin's classes are the same
# as when built against Extension Framework 2026.1.1 (checked 2026-12), and both
# export the packages store 12.0 and ui 5.0 that the plugin's manifest requires.
set -euo pipefail

URL="https://extension.2c8.com/api/2025.2/dependencies/ExtensionFrameworkMaven-2025.2-SNAPSHOT.jar"
SHA256="c9638f45ce82e849e7fc3904b6840bcef24241779deb789faad73e4083656f7f"

DEST="${1:?usage: fetch-ef.sh <folder>}"
JAR="$DEST/ExtensionFrameworkMaven-2025.2-SNAPSHOT.jar"

sha256() {
  if command -v shasum >/dev/null 2>&1; then shasum -a 256 "$1" | cut -d' ' -f1
  else sha256sum "$1" | cut -d' ' -f1; fi
}

mkdir -p "$DEST"
if [[ -f "$JAR" && "$(sha256 "$JAR")" == "$SHA256" ]]; then
  echo "$JAR"
  exit 0
fi
rm -f "$JAR" "$JAR.part"
curl -fsSL --retry 3 --max-time 120 -o "$JAR.part" "$URL" >&2
if [[ "$(sha256 "$JAR.part")" != "$SHA256" ]]; then
  rm -f "$JAR.part"
  echo "The Extension Framework JAR at $URL does not match the pinned SHA-256." >&2
  exit 1
fi
mv "$JAR.part" "$JAR"
echo "$JAR"
