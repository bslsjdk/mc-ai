#!/usr/bin/env bash
# Stage 5 adapter probe: real vanilla client + bridge agent + GeoPath3D WorldStateSource adapter.
# Usage: run_geopath_state_probe.sh <launcher-bin> <agent-jar> <geopath-probe-bin> <mapping-props> <work-dir>
set -euo pipefail
VERSION="${MCAI_MC_VERSION:-1.21.1}"
JAVA_BIN="${MCAI_JAVA:-java}"
LAUNCHER_ARGS=(${MCAI_LAUNCHER_ARGS:-})
LAUNCHER="$1"
AGENT_JAR="$2"
GEO_PROBE_BIN="$3"
MAPPING="$4"
WORK="$5"
ROOT="$WORK/root"
GAME="$WORK/game"
rm -rf "$WORK"
mkdir -p "$ROOT" "$GAME/saves"

echo "== install vanilla $VERSION"
"$LAUNCHER" install --root "$ROOT" --version "$VERSION" --server

echo "== generate a singleplayer world with the official server jar"
SERVER_DIR="$WORK/server"
mkdir -p "$SERVER_DIR"
echo "eula=true" > "$SERVER_DIR/eula.txt"
printf 'online-mode=false\nlevel-seed=12345\nwhite-list=false\nenforce-whitelist=false\n' > "$SERVER_DIR/server.properties"
mkfifo "$SERVER_DIR/stdin.fifo"
( cd "$SERVER_DIR" && "$JAVA_BIN" -Xmx1G -jar "$ROOT/versions/$VERSION/server.jar" nogui \
    < "$SERVER_DIR/stdin.fifo" > "$SERVER_DIR/server.log" 2>&1 ) &
SERVER_PID=$!
exec 3>"$SERVER_DIR/stdin.fifo"
READY=0
for _ in $(seq 1 180); do
  if grep -q 'Done (' "$SERVER_DIR/server.log" 2>/dev/null; then READY=1; break; fi
  if ! kill -0 "$SERVER_PID" 2>/dev/null; then break; fi
  sleep 1
done
if [ "$READY" != 1 ]; then
  echo "server did not start"; tail -80 "$SERVER_DIR/server.log" || true; exit 1
fi
echo "stop" >&3
exec 3>&-
wait "$SERVER_PID" || true
if [ ! -f "$SERVER_DIR/world/level.dat" ]; then
  echo "no world generated"; exit 1
fi
cp -r "$SERVER_DIR/world" "$GAME/saves/world"
printf 'renderDistance:4\nsimulationDistance:5\nnarrator:0\nsoundCategory_master:0.0\n' > "$GAME/options.txt"

echo "== launch vanilla client with bridge agent"
CLIENT_LOG="$WORK/client-stdout.log"
SESSION="$GAME/mcai-session.json"
ENDPOINT="$WORK/endpoint.json"
export LIBGL_ALWAYS_SOFTWARE=1
export MESA_GL_VERSION_OVERRIDE="${MESA_GL_VERSION_OVERRIDE:-4.5}"
START_MS=$(date +%s%3N)
rss_mb() { local p="$1"; local k; k=$(awk '/VmRSS:/{print $2}' "/proc/$p/status" 2>/dev/null || true); [ -n "$k" ] && awk -v k="$k" 'BEGIN{printf "%.1f", k/1024}'; }
cpu_ms() { local p="$1"; local f; f=$(awk '{print $14+$15}' "/proc/$p/stat" 2>/dev/null || true); [ -n "$f" ] && echo $((f*10)); }
CLIENT_PID=""
xvfb-run -a -s "-screen 0 1280x720x24" \
  "$LAUNCHER" launch --root "$ROOT" --version "$VERSION" --game-dir "$GAME" --name Tester --offline \
  --memory 512 --quick-play-singleplayer world --log "$CLIENT_LOG" --session "$SESSION" \
  "${LAUNCHER_ARGS[@]}" --jvm-arg "-javaagent:$AGENT_JAR" --jvm-arg "-Dmcai.agent.mapping=$MAPPING" \
  --jvm-arg "-Dmcai.agent.endpointFile=$ENDPOINT" \
  > "$WORK/launcher.out" 2>&1 &
LAUNCHER_PID=$!

MAX_CLIENT_RSS=""
for _ in $(seq 1 180); do
  if [ -z "$CLIENT_PID" ]; then
    CLIENT_PID=$(ps -eo pid=,args= | awk '$0 ~ /net\.minecraft\.client\.main\.Main/ && $0 !~ /awk/ {print $1; exit}')
  fi
  if [ -n "$CLIENT_PID" ]; then
    R=$(rss_mb "$CLIENT_PID" || true)
    if [ -n "$R" ] && { [ -z "$MAX_CLIENT_RSS" ] || awk -v a="$R" -v b="$MAX_CLIENT_RSS" 'BEGIN{exit !(a>b)}'; }; then MAX_CLIENT_RSS="$R"; fi
  fi
  if [ -f "$ENDPOINT" ]; then break; fi
  if ! kill -0 "$LAUNCHER_PID" 2>/dev/null; then break; fi
  sleep 1
done
STARTUP_MS=$(( $(date +%s%3N) - START_MS ))
if [ ! -f "$ENDPOINT" ]; then
  echo "agent endpoint file was not written"; tail -40 "$WORK/launcher.out" || true; exit 1
fi

echo "== run GeoPath3D WorldStateSource adapter probe"
CLIENT_RSS_BEFORE=""; CLIENT_CPU_BEFORE=""
if [ -n "$CLIENT_PID" ]; then CLIENT_RSS_BEFORE=$(rss_mb "$CLIENT_PID" || true); CLIENT_CPU_BEFORE=$(cpu_ms "$CLIENT_PID" || true); fi
set +e
"$GEO_PROBE_BIN" "$ENDPOINT" 150 > "$WORK/probe.out" 2>&1
PROBE_CODE=$?
set -e
cat "$WORK/probe.out"
CLIENT_RSS_AFTER=""; CLIENT_CPU_AFTER=""
if [ -n "$CLIENT_PID" ]; then CLIENT_RSS_AFTER=$(rss_mb "$CLIENT_PID" || true); CLIENT_CPU_AFTER=$(cpu_ms "$CLIENT_PID" || true); fi
echo "RESOURCE_METRICS version=$VERSION headless=1 startupMs=$STARTUP_MS clientRssBeforeMiB=${CLIENT_RSS_BEFORE:-?} clientRssPeakMiB=${MAX_CLIENT_RSS:-?} clientRssAfterMiB=${CLIENT_RSS_AFTER:-?} clientCpuDeltaMs=$(( ${CLIENT_CPU_AFTER:-0} - ${CLIENT_CPU_BEFORE:-0} ))"
if [ "$PROBE_CODE" != 0 ] || ! grep -q 'GEO_STATE_PROBE_OK' "$WORK/probe.out"; then
  echo "geopath state probe failed (exit $PROBE_CODE)"
  echo "--- launcher.out"; tail -20 "$WORK/launcher.out" || true
  echo "--- client log tail"; tail -120 "$CLIENT_LOG" | cut -c1-300 || true
  "$LAUNCHER" stop --session "$SESSION" || true
  pkill -f 'mc-ai-launcher' || true
  pkill -f 'net.minecraft.client.main.Main' || true
  exit 1
fi
echo "== stop client through launcher"
"$LAUNCHER" stop --session "$SESSION" || true
wait "$LAUNCHER_PID" || true
if grep -q '---- Minecraft Crash Report ----' "$CLIENT_LOG" 2>/dev/null; then
  echo "crash report found in client log"; exit 1
fi
echo "== geopath state probe passed"
