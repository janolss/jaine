#!/bin/sh
# Builds JAIne.app (and a .dmg): the agent distribution is built first and
# bundled into the app as Resources/jaine, then the tray app around it.
set -eu
here=$(cd "$(dirname "$0")/.." && pwd)
# python.org builds of Python do not use the macOS certificate store.
if [ -z "${SSL_CERT_FILE:-}" ] && [ -f /etc/ssl/cert.pem ]; then
  export SSL_CERT_FILE=/etc/ssl/cert.pem
fi
rm -rf "$here/dist"
mkdir "$here/dist"
# The plugin is built against the pinned Extension Framework JAR (fetched and checked
# by plugin/scripts/fetch-ef.sh; needs Java 21 and Maven) and goes into the package.
# PLUGIN_JAR=<jar> uses a JAR that is already built; SKIP_PLUGIN=1 builds the app
# without it, and "Aktivera plugin" is then grey.
plugin_jar="${PLUGIN_JAR:-}"
if [ -z "$plugin_jar" ] && [ "${SKIP_PLUGIN:-}" != "1" ]; then
  ef_jar=$("$here/../plugin/scripts/fetch-ef.sh" "${XDG_CACHE_HOME:-$HOME/.cache}/jaine/extension-framework")
  EF_JAR="$ef_jar" "$here/../plugin/scripts/build.sh"
  for candidate in "$here"/../plugin/target/jaine-*.jar; do
    plugin_jar=$candidate
  done
fi
if [ -n "$plugin_jar" ]; then
  python3 "$here/../agent-rs/scripts/build_distribution.py" "$here/dist/jaine" --plugin-jar "$plugin_jar"
else
  echo "Building without the plugin." >&2
  python3 "$here/../agent-rs/scripts/build_distribution.py" "$here/dist/jaine"
fi
cd "$here"
npm ci
npm run tauri -- build --bundles app,dmg
echo "Built: $here/src-tauri/target/release/bundle/"
