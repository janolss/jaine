#!/usr/bin/env bash
# Maven runs tests and packages the relocated JSON dependency into the plugin.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"

JAVA_HOME="${JAVA_HOME:-}"
if [[ -z "$JAVA_HOME" || ! -x "$JAVA_HOME/bin/javac" ]]; then
  for c in \
    "/opt/homebrew/opt/openjdk/libexec/openjdk.jdk/Contents/Home" \
    "/Applications/2c8 Apps.app/Contents/PlugIns/bundled.jdk/Contents/Home"; do
    if [[ -x "$c/bin/javac" ]]; then JAVA_HOME="$c"; break; fi
  done
fi
export JAVA_HOME
if [[ -n "$JAVA_HOME" ]]; then
  export PATH="$JAVA_HOME/bin:$PATH"
fi

if [[ ${EF_JAR+x} ]]; then
  if [[ -z "$EF_JAR" || ! -f "$EF_JAR" || ! -r "$EF_JAR" ]]; then
    echo "EF_JAR must identify a readable Extension Framework JAR: ${EF_JAR:-<empty>}" >&2
    exit 1
  fi
  EF_PATH="$(cd "$(dirname "$EF_JAR")" && pwd -P)/$(basename "$EF_JAR")"
  if ! jar tf "$EF_PATH" >/dev/null 2>&1; then
    echo "EF_JAR is not a valid readable JAR: $EF_JAR" >&2
    exit 1
  fi
  exec mvn -f "$ROOT/pom.xml" clean package "$@" "-Djaine.ef.jar=$EF_PATH"
fi

exec mvn -f "$ROOT/pom.xml" clean package "$@"
