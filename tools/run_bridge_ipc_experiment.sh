#!/usr/bin/env bash
# Stage 4 experiment: control process connects to the in-client bridge agent over loopback IPC,
# receives player_state stream, sends set_input/release_input and verifies real movement.
# Usage: run_bridge_ipc_experiment.sh <launcher-bin> <agent-jar> <protocol-probe-bin> <mapping-props> <work-dir>
set -euo pipefail
LAUNCHER="$1"
AGENT_JAR="$2"
PROBE_BIN="$3"
MAPPING="$4"
WORK="$5"
ROOT="$WORK/root"
GAME="$WORK/game"
rm -rf "$WORK"
mkdir -p "$ROOT" "$GAME/saves"

echo "== install vanilla 1.21.1"
"$LAUNCHER" install --root "$ROOT" --version 1.21.1 --server

echo "== start dedicated superflat server"
SERVER_DIR="$WORK/server"
mkdir -p "$SERVER_DIR"
echo "eula=true" > "$SERVER_DIR/eula.txt"
printf 'online-mode=false\nlevel-seed=12345\nlevel-type=minecraft\\:flat\ngenerate-structures=false\nspawn-protection=0\nserver-port=25565\nenforce-secure-profile=false\ndifficulty=peaceful\nspawn-monsters=false\nspawn-animals=false\nspawn-npcs=false\n' > "$SERVER_DIR/server.properties"
mkfifo "$SERVER_DIR/stdin.fifo"
( cd "$SERVER_DIR" && java -Xmx1G -jar "$ROOT/versions/1.21.1/server.jar" nogui \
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
printf 'skipMultiplayerWarning:true\nonboardAccessibility:false\ntutorialStep:none\nrenderDistance:4\nsimulationDistance:5\nnarrator:0\nsoundCategory_master:0.0\n' > "$GAME/options.txt"

echo "== launch vanilla client with bridge agent IPC endpoint"
CLIENT_LOG="$WORK/client-stdout.log"
LAUNCH_START_MS=$(date +%s%3N)
rss_mb() { awk '/VmRSS/{printf "%.1f", $2/1024}' "/proc/$1/status" 2>/dev/null || true; }
cpu_ms() { awk '{print int(($14+$15)*10)}' "/proc/$1/stat" 2>/dev/null || true; }
find_client_pid() {
  ps -eo pid=,args= | awk '$0 ~ /net\.minecraft\.client\.main\.Main/ && $0 !~ /awk/ {print $1; exit}'
}
find_launcher_pid() {
  ps -eo pid=,args= | awk '$0 ~ /io\.mcai\.launcher\.Main/ && $0 !~ /awk/ {print $1; exit}'
}
SESSION="$GAME/mcai-session.json"
ENDPOINT="$WORK/endpoint.json"
export LIBGL_ALWAYS_SOFTWARE=1
export MESA_GL_VERSION_OVERRIDE=4.5
EXTRA_AGENT_ARGS=()
RENDERED_ARGS=()
if [ "${MCAI_AGENT_HEADLESS:-0}" = "1" ]; then
  EXTRA_AGENT_ARGS+=("--jvm-arg" "-Dmcai.agent.headless=true")
  EXTRA_AGENT_ARGS+=("--jvm-arg" "-Dmcai.agent.visualSkip=${MCAI_AGENT_VISUAL_SKIP:-true}")
  EXTRA_AGENT_ARGS+=("--jvm-arg" "-Dmcai.agent.visualSkip.levelRendererTick=${MCAI_AGENT_VISUAL_SKIP_TICK:-false}")
  EXTRA_AGENT_ARGS+=("--jvm-arg" "-Dmcai.agent.visualSkip.levelRendererAllChanged=${MCAI_AGENT_VISUAL_SKIP_ALLCHANGED:-false}")
elif "$LAUNCHER" --help 2>&1 | grep -q -- '--rendered'; then
  # Newer launcher defaults to headless; keep this non-headless experiment truly rendered.
  RENDERED_ARGS+=("--rendered")
fi
xvfb-run -a -s "-screen 0 1280x720x24" \
  "$LAUNCHER" launch --root "$ROOT" --version 1.21.1 --game-dir "$GAME" --name Tester --offline \
  --memory 512 --server 127.0.0.1:25565 --log "$CLIENT_LOG" --session "$SESSION" \
  "${RENDERED_ARGS[@]}" \
  --jvm-arg "-javaagent:$AGENT_JAR" --jvm-arg "-Dmcai.agent.mapping=$MAPPING" \
  --jvm-arg "-Dmcai.agent.endpointFile=$ENDPOINT" \
  "${EXTRA_AGENT_ARGS[@]}" \
  > "$WORK/launcher.out" 2>&1 &
LAUNCHER_PID=$!

for _ in $(seq 1 180); do
  if [ -f "$ENDPOINT" ]; then break; fi
  if ! kill -0 "$LAUNCHER_PID" 2>/dev/null; then break; fi
  sleep 1
done
if [ ! -f "$ENDPOINT" ]; then
  echo "agent endpoint file was not written"
  echo "--- launcher.out"; tail -40 "$WORK/launcher.out" || true
  echo "--- client log tail"; tail -80 "$CLIENT_LOG" || true
  exit 1
fi
STARTUP_MS=$(( $(date +%s%3N) - LAUNCH_START_MS ))
CLIENT_PID=$(find_client_pid || true)
LAUNCHER_JVM_PID=$(find_launcher_pid || true)
echo "== client processes: supervisorPid=$LAUNCHER_PID launcherJvmPid=${LAUNCHER_JVM_PID:-none} clientPid=${CLIENT_PID:-none} startupMs=$STARTUP_MS"
CLIENT_RSS_BEFORE=$( [ -n "${CLIENT_PID:-}" ] && rss_mb "$CLIENT_PID" || true )
CLIENT_CPU_BEFORE=$( [ -n "${CLIENT_PID:-}" ] && cpu_ms "$CLIENT_PID" || true )
LAUNCHER_RSS_BEFORE=$( [ -n "${LAUNCHER_JVM_PID:-}" ] && rss_mb "$LAUNCHER_JVM_PID" || true )
LAUNCHER_CPU_BEFORE=$( [ -n "${LAUNCHER_JVM_PID:-}" ] && cpu_ms "$LAUNCHER_JVM_PID" || true )

echo "== run bridge probe (loopback IPC)"
set +e
"$PROBE_BIN" "$ENDPOINT" 150 > "$WORK/probe.out" 2>&1 &
PROBE_PID=$!
MAX_CLIENT_RSS="$CLIENT_RSS_BEFORE"
MAX_LAUNCHER_RSS="$LAUNCHER_RSS_BEFORE"
while kill -0 "$PROBE_PID" 2>/dev/null; do
  if [ -n "${CLIENT_PID:-}" ]; then
    R=$(rss_mb "$CLIENT_PID" || true)
    if [ -n "$R" ] && { [ -z "${MAX_CLIENT_RSS:-}" ] || awk -v a="$R" -v b="$MAX_CLIENT_RSS" 'BEGIN{exit !(a>b)}'; }; then MAX_CLIENT_RSS="$R"; fi
  fi
  if [ -n "${LAUNCHER_JVM_PID:-}" ]; then
    R=$(rss_mb "$LAUNCHER_JVM_PID" || true)
    if [ -n "$R" ] && { [ -z "${MAX_LAUNCHER_RSS:-}" ] || awk -v a="$R" -v b="$MAX_LAUNCHER_RSS" 'BEGIN{exit !(a>b)}'; }; then MAX_LAUNCHER_RSS="$R"; fi
  fi
  sleep 1
done
wait "$PROBE_PID"
PROBE_CODE=$?
set -e
if [ -n "${CLIENT_PID:-}" ]; then
  CLIENT_RSS_AFTER=$(rss_mb "$CLIENT_PID" || true)
  CLIENT_CPU_AFTER=$(cpu_ms "$CLIENT_PID" || true)
else
  CLIENT_RSS_AFTER=""; CLIENT_CPU_AFTER=""
fi
LAUNCHER_RSS_AFTER=$( [ -n "${LAUNCHER_JVM_PID:-}" ] && rss_mb "$LAUNCHER_JVM_PID" || true )
LAUNCHER_CPU_AFTER=$( [ -n "${LAUNCHER_JVM_PID:-}" ] && cpu_ms "$LAUNCHER_JVM_PID" || true )
CLIENT_CPU_DELTA=$(( ${CLIENT_CPU_AFTER:-0} - ${CLIENT_CPU_BEFORE:-0} ))
LAUNCHER_CPU_DELTA=$(( ${LAUNCHER_CPU_AFTER:-0} - ${LAUNCHER_CPU_BEFORE:-0} ))
echo "RESOURCE_METRICS headless=${MCAI_AGENT_HEADLESS:-0} startupMs=$STARTUP_MS clientRssBeforeMiB=${CLIENT_RSS_BEFORE:-?} clientRssPeakMiB=${MAX_CLIENT_RSS:-?} clientRssAfterMiB=${CLIENT_RSS_AFTER:-?} clientCpuDeltaMs=$CLIENT_CPU_DELTA launcherRssBeforeMiB=${LAUNCHER_RSS_BEFORE:-?} launcherRssPeakMiB=${MAX_LAUNCHER_RSS:-?} launcherRssAfterMiB=${LAUNCHER_RSS_AFTER:-?} launcherCpuDeltaMs=$LAUNCHER_CPU_DELTA"
cat "$WORK/probe.out"
if [ "$PROBE_CODE" != 0 ] || ! grep -q 'BRIDGE_PROBE_OK' "$WORK/probe.out"; then
  echo "bridge probe failed (exit $PROBE_CODE)"
  echo "--- launcher.out"; tail -20 "$WORK/launcher.out" || true
  echo "--- client log tail"; tail -200 "$CLIENT_LOG" | cut -c1-300 || true
  "$LAUNCHER" stop --session "$SESSION" || true
  echo "stop" >&3 || true
  pkill -f 'mc-ai-launcher' || true
  pkill -f 'net.minecraft.client.main.Main' || true
  exit 1
fi

if [ "${MCAI_AGENT_HEADLESS:-0}" = "1" ]; then
  if ! grep -q 'MC_AI_AGENT_RENDER_SKIP_INSTALLED' "$CLIENT_LOG" \
      || ! grep -q 'MC_AI_AGENT_RENDER_SKIPPED' "$CLIENT_LOG"; then
    echo "headless requested but render-skip markers are missing"
    exit 1
  fi
  echo "headless render-skip markers present: $(grep -c 'MC_AI_AGENT_RENDER_SKIPPED' "$CLIENT_LOG") lines"
fi
echo "== stop client through launcher"
"$LAUNCHER" stop --session "$SESSION" || true
wait "$LAUNCHER_PID" || true
echo "stop" >&3 || true
exec 3>&- || true
wait "$SERVER_PID" || true
if grep -q '---- Minecraft Crash Report ----' "$CLIENT_LOG" 2>/dev/null; then
  echo "crash report found in client log"; exit 1
fi
echo "== bridge ipc experiment passed"
