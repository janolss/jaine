#!/usr/bin/env bash
# Offline-friendly PoC build when Maven plugin resolution is blocked.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
EF="${EF_JAR:-$HOME/.m2/repository/se/conciliate/ExtensionFrameworkMaven/2026.1.1/ExtensionFrameworkMaven-2026.1.1.jar}"
OUT="$ROOT/target"
CLASSES="$OUT/classes"
JAR="$OUT/jaine-0.1.0-SNAPSHOT.jar"

if [[ ! -f "$EF" ]]; then
  echo "EF jar missing: $EF" >&2
  echo "Install with: docs/FAS-0.md / mvn install:install-file" >&2
  exit 1
fi

JAVA_HOME="${JAVA_HOME:-}"
if [[ -z "$JAVA_HOME" || ! -x "$JAVA_HOME/bin/javac" ]]; then
  for c in \
    "/opt/homebrew/opt/openjdk/libexec/openjdk.jdk/Contents/Home" \
    "/Applications/2c8 Apps.app/Contents/PlugIns/bundled.jdk/Contents/Home"; do
    if [[ -x "$c/bin/javac" ]]; then JAVA_HOME="$c"; break; fi
  done
fi
export JAVA_HOME
export PATH="$JAVA_HOME/bin:$PATH"

rm -rf "$CLASSES"
mkdir -p "$CLASSES"
find "$ROOT/src/main/java" -name '*.java' > "$OUT/sources.txt"
javac --release 21 -cp "$EF" -d "$CLASSES" @"$OUT/sources.txt"
cp -R "$ROOT/src/main/resources/." "$CLASSES/"
# jar needs manifest without duplicate Manifest-Version issues; use our file
jar cfm "$JAR" "$ROOT/src/main/resources/META-INF/MANIFEST.MF" -C "$CLASSES" .
echo "Built $JAR"
ls -la "$JAR"
