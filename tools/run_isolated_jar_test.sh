#!/usr/bin/env bash
# Loads the final remapped mc-ai mod jar in an isolated Loom project (no mc-ai sources, no
# project dependencies) and runs the same real Fabric client lifecycle test.
# Usage: run_isolated_jar_test.sh <path-to-remapped-mod-jar>
set -euo pipefail
JAR="$(realpath "$1")"
if [ ! -f "$JAR" ]; then
  echo "mod jar not found: $JAR"
  exit 1
fi
REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
ISO="/tmp/mc-ai-isolated"
rm -rf "$ISO"
mkdir -p "$ISO"
cp -r "$REPO_ROOT/gradle" "$ISO/gradle"
cp "$REPO_ROOT/gradlew" "$ISO/gradlew"
cp "$REPO_ROOT/tools/isolated-client-test/settings.gradle" "$ISO/settings.gradle"
cp "$REPO_ROOT/tools/isolated-client-test/build.gradle" "$ISO/build.gradle"
echo "isolated project: $ISO"
echo "isolated mod jar: $JAR"
export MCAI_ISOLATED_JAR="$JAR"
"$REPO_ROOT/tools/prepare_client_world.sh" "$ISO/run" "$ISO" "runServer" /tmp/mcai-isolated-server.log
"$REPO_ROOT/tools/run_client_test.sh" "$ISO/run" "$ISO" "runClient" "$ISO/build/mcai-client-test.json" /tmp/mcai-isolated-client.log 600
python3 "$REPO_ROOT/tools/check_client_test.py" \
  --log /tmp/mcai-isolated-client.log \
  --log "$ISO/run/logs/latest.log" \
  --json "$ISO/build/mcai-client-test.json" \
  --render-distance 4
echo "ISOLATED JAR TEST PASSED"
