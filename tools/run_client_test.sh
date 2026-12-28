#!/usr/bin/env bash
# Runs the real Fabric client in test mode under Xvfb and waits for it to exit by itself.
# Usage: run_client_test.sh <run-dir> <project-dir> <run-client-task> <out-json> <client-log> [max-seconds] [plugins-dir]
set -euo pipefail
RUN_DIR="$1"
PROJECT_DIR="$2"
RUN_TASK="$3"
OUT_JSON="$4"
CLIENT_LOG="$5"
MAX_SECONDS="${6:-600}"
PLUGINS_DIR="${7:-}"
mkdir -p "$RUN_DIR"
printf 'renderDistance:4\nsimulationDistance:5\nnarrator:0\nsoundCategory_master:0.0\n' > "$RUN_DIR/options.txt"
export LIBGL_ALWAYS_SOFTWARE=1
export MESA_GL_VERSION_OVERRIDE=4.5
EXTRA_ARGS=""
if [ -n "$PLUGINS_DIR" ]; then EXTRA_ARGS="-PmcaiPluginsDir=$PLUGINS_DIR"; fi
( cd "$PROJECT_DIR" && xvfb-run -a -s "-screen 0 1280x720x24" \
    ./gradlew "$RUN_TASK" --no-daemon -PmcaiTest=1 -PquickPlayWorld=world $EXTRA_ARGS > "$CLIENT_LOG" 2>&1 ) &
GRADLE_PID=$!
STEPS=$(( MAX_SECONDS / 2 ))
for _ in $(seq 1 "$STEPS"); do
  if ! kill -0 "$GRADLE_PID" 2>/dev/null; then break; fi
  sleep 2
done
if kill -0 "$GRADLE_PID" 2>/dev/null; then
  echo "client did not exit within ${MAX_SECONDS}s"
  CLIENT_PID=$(for p in $(pgrep -f 'fabric.dli.env=client' || true); do
    [ "$(cat "/proc/$p/comm" 2>/dev/null)" = "java" ] && echo "$p" && break
  done)
  if [ -n "$CLIENT_PID" ]; then
    jstack "$CLIENT_PID" > "$CLIENT_LOG.threads.txt" 2>&1 || true
  fi
  pkill -f 'KnotClient' || true
  pkill -f 'fabric.dli.env=client' || true
  kill "$GRADLE_PID" 2>/dev/null || true
  sleep 3
  tail -100 "$CLIENT_LOG" || true
  exit 1
fi
if ! wait "$GRADLE_PID"; then
  echo "runClient failed"
  tail -150 "$CLIENT_LOG" || true
  exit 1
fi
if [ ! -f "$OUT_JSON" ]; then
  echo "missing test output: $OUT_JSON"
  tail -150 "$CLIENT_LOG" || true
  exit 1
fi
echo "client run finished, output: $OUT_JSON"
