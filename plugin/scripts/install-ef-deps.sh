#!/usr/bin/env bash
# Install 2c8 Extension Framework API jar into a Maven local repo (PoC phase 0.1).
set -euo pipefail

MT_VER="${MT_VER:-2026.1.12}"
EF_VER="${EF_VER:-2026.1.1}"
RESOURCE_ROOT="${RESOURCE_ROOT:-$HOME/.2conciliate/local/Launcher/resources}"
# Prefer user ~/.m2; override with MAVEN_REPO_LOCAL for sandbox/CI
REPO_LOCAL="${MAVEN_REPO_LOCAL:-$HOME/.m2/repository}"

if [[ -z "${JAVA_HOME:-}" ]]; then
  BUNDLED="/Applications/2c8 Apps.app/Contents/PlugIns/bundled.jdk/Contents/Home"
  if [[ -x "$BUNDLED/bin/java" ]]; then
    export JAVA_HOME="$BUNDLED"
    export PATH="$JAVA_HOME/bin:$PATH"
  fi
fi

EF_JAR=$(find "$RESOURCE_ROOT" -path "*/modeling-tool-${MT_VER}/lib/ExtensionFrameworkMaven-${EF_VER}.jar" 2>/dev/null | head -1)
if [[ -z "$EF_JAR" || ! -f "$EF_JAR" ]]; then
  echo "ExtensionFrameworkMaven-${EF_VER}.jar not found under $RESOURCE_ROOT for MT $MT_VER" >&2
  exit 1
fi

DEST="$REPO_LOCAL/se/conciliate/ExtensionFrameworkMaven/${EF_VER}"
mkdir -p "$DEST"
cp "$EF_JAR" "$DEST/ExtensionFrameworkMaven-${EF_VER}.jar"
cat > "$DEST/ExtensionFrameworkMaven-${EF_VER}.pom" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<project xmlns="http://maven.apache.org/POM/4.0.0"
         xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"
         xsi:schemaLocation="http://maven.apache.org/POM/4.0.0 https://maven.apache.org/xsd/maven-4.0.0.xsd">
  <modelVersion>4.0.0</modelVersion>
  <groupId>se.conciliate</groupId>
  <artifactId>ExtensionFrameworkMaven</artifactId>
  <version>${EF_VER}</version>
  <packaging>jar</packaging>
  <name>ExtensionFrameworkMaven</name>
</project>
EOF

echo "Installed $EF_JAR"
echo "  → se.conciliate:ExtensionFrameworkMaven:${EF_VER}"
echo "  → $DEST"

if command -v mvn >/dev/null 2>&1; then
  # Prefer install-file into the same repo when Maven plugins are already cached
  if mvn -q -o -Dmaven.repo.local="$REPO_LOCAL" install:install-file \
      -Dfile="$EF_JAR" \
      -DgroupId=se.conciliate \
      -DartifactId=ExtensionFrameworkMaven \
      -Dversion="$EF_VER" \
      -Dpackaging=jar \
      -DgeneratePom=true 2>/dev/null; then
    echo "Also registered via mvn install:install-file (offline)."
  fi
fi
