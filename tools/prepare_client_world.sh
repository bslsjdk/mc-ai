#!/usr/bin/env bash
# Creates a singleplayer world for the Fabric client test by running the Loom server task once.
# Usage: prepare_client_world.sh <run-dir> <project-dir> <run-server-task> <server-log>
set -euo pipefail
RUN_DIR="$1"
PROJECT_DIR="$2"
RUN_TASK="$3"
SERVER_LOG="$4"
mkdir -p "$RUN_DIR"
echo "eula=true" > "$RUN_DIR/eula.txt"
( cd "$PROJECT_DIR" && ./gradlew "$RUN_TASK" --args="nogui" --no-daemon > "$SERVER_LOG" 2>&1 ) &
GRADLE_PID=$!
for _ in $(seq 1 240); do
  if grep -q 'Done (' "$SERVER_LOG" 2>/dev/null; then break; fi
  if ! kill -0 "$GRADLE_PID" 2>/dev/null; then break; fi
  sleep 2
done
if ! grep -q 'Done (' "$SERVER_LOG" 2>/dev/null; then
  echo "server did not finish starting"
  tail -80 "$SERVER_LOG" || true
  kill "$GRADLE_PID" 2>/dev/null || true
  pkill -f 'fabric.dli.env=server' || true
  exit 1
fi
pkill -f 'fabric.dli.env=server' || true
sleep 3
kill "$GRADLE_PID" 2>/dev/null || true
wait "$GRADLE_PID" 2>/dev/null || true
if [ -d "$RUN_DIR/world" ]; then
  mkdir -p "$RUN_DIR/saves"
  rm -rf "$RUN_DIR/saves/world"
  mv "$RUN_DIR/world" "$RUN_DIR/saves/world"
fi
if [ ! -f "$RUN_DIR/saves/world/level.dat" ]; then
  echo "no world generated in $RUN_DIR/saves/world"
  ls -la "$RUN_DIR" || true
  exit 1
fi
echo "world ready: $RUN_DIR/saves/world"
