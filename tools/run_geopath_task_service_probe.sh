#!/usr/bin/env bash
# Stage 6 task-service E2E/soak probe: real vanilla client + bridge agent + resident
# mc-ai-task service + external HTTP/MCP probe. All task operations go through the task
# service endpoint; the script only coordinates real environmental triggers (takeover screen,
# dimension switch, client disconnect) and collects artifacts.
# Usage: run_geopath_task_service_probe.sh <launcher-bin> <agent-jar> <geopath-probe-bin> \
#          <mapping-props> <task-service-bin> <work-dir> [e2e|longrun] [longrun-tasks]
set -euo pipefail
LAUNCHER="$1"
AGENT_JAR="$2"
GEO_PROBE_BIN="$3"
MAPPING="$4"
TASK_SERVICE_BIN="$5"
WORK="$6"
MODE="${7:-${MCAI_TASK_MODE:-e2e}}"
LONGRUN_TASKS="${8:-${MCAI_LONGRUN_TASKS:-10}}"
VERSION="${MCAI_MC_VERSION:-1.21.1}"
JAVA_BIN="${MCAI_JAVA:-java}"
LAUNCHER_ARGS=(${MCAI_LAUNCHER_ARGS:-})
ROOT="$WORK/root"
GAME="$WORK/game"
SERVER_DIR="$WORK/server"
CLIENT_LOG="$WORK/client-stdout.log"
SESSION="$GAME/mcai-session.json"
ENDPOINT="$WORK/endpoint.json"
API_ENDPOINT="$WORK/api-endpoint.json"
TASK_LOG="$WORK/task-service.log"
rm -rf "$WORK"
mkdir -p "$ROOT" "$GAME" "$SERVER_DIR"

cleanup() {
  [ -n "${PROBE_PID:-}" ] && kill "$PROBE_PID" 2>/dev/null || true
  [ -n "${TASK_PID:-}" ] && kill "$TASK_PID" 2>/dev/null || true
  if [ -n "${LAUNCHER_PID:-}" ]; then
    "$LAUNCHER" stop --session "$SESSION" >/dev/null 2>&1 || true
    kill "$LAUNCHER_PID" 2>/dev/null || true
  fi
  if [ -n "${CLIENT_PID:-}" ]; then kill "$CLIENT_PID" 2>/dev/null || true; fi
  if [ -n "${SERVER_FIFO_OPEN:-}" ]; then
    echo "stop" >&3 2>/dev/null || true
    exec 3>&- || true
  fi
  [ -n "${SERVER_PID:-}" ] && kill "$SERVER_PID" 2>/dev/null || true
  wait 2>/dev/null || true
}
trap cleanup EXIT

echo "== install vanilla $VERSION"
"$LAUNCHER" install --root "$ROOT" --version "$VERSION" --server

echo "== start dedicated superflat server"
echo "eula=true" > "$SERVER_DIR/eula.txt"
printf 'online-mode=false\nlevel-seed=12345\nlevel-type=minecraft\\:flat\ngenerate-structures=false\nspawn-protection=0\nserver-port=25565\nenforce-secure-profile=false\nwhite-list=false\nenforce-whitelist=false\ndifficulty=peaceful\nspawn-monsters=false\nspawn-animals=true\nspawn-npcs=true\n' > "$SERVER_DIR/server.properties"
mkfifo "$SERVER_DIR/stdin.fifo"
( cd "$SERVER_DIR" && "$JAVA_BIN" -Xmx1G -jar "$ROOT/versions/$VERSION/server.jar" nogui \
    < "$SERVER_DIR/stdin.fifo" > "$SERVER_DIR/server.log" 2>&1 ) &
SERVER_PID=$!
exec 3>"$SERVER_DIR/stdin.fifo"
SERVER_FIFO_OPEN=1
READY=0
for _ in $(seq 1 180); do
  if grep -q 'Done (' "$SERVER_DIR/server.log" 2>/dev/null; then READY=1; break; fi
  if ! kill -0 "$SERVER_PID" 2>/dev/null; then break; fi
  sleep 1
done
if [ "$READY" != 1 ]; then
  echo "server did not start"; tail -80 "$SERVER_DIR/server.log" || true; exit 1
fi
echo "kill @e[type=minecraft:slime]" >&3 || true

printf 'skipMultiplayerWarning:true\nonboardAccessibility:false\ntutorialStep:none\nrenderDistance:4\nnarrator:0\nsoundCategory_master:0.0\n' > "$GAME/options.txt"

export LIBGL_ALWAYS_SOFTWARE=1
export MESA_GL_VERSION_OVERRIDE="${MESA_GL_VERSION_OVERRIDE:-4.5}"
if [ "$VERSION" != "1.21.1" ]; then
  export SDL_VIDEODRIVER="${SDL_VIDEODRIVER:-offscreen}"
  export SDL_AUDIODRIVER="${SDL_AUDIODRIVER:-dummy}"
fi

echo "== launch vanilla client against the dedicated server"
xvfb-run -a -s "-screen 0 1280x720x24" \
  "$LAUNCHER" launch --root "$ROOT" --version "$VERSION" --game-dir "$GAME" --name Tester --offline \
  "${LAUNCHER_ARGS[@]}" \
  --memory 512 --server 127.0.0.1:25565 --log "$CLIENT_LOG" --session "$SESSION" \
  --jvm-arg "-javaagent:$AGENT_JAR" --jvm-arg "-Dmcai.agent.mapping=$MAPPING" \
  --jvm-arg "-Dmcai.agent.endpointFile=$ENDPOINT" \
  > "$WORK/launcher.out" 2>&1 &
LAUNCHER_PID=$!
for _ in $(seq 1 180); do
  if [ -f "$ENDPOINT" ]; then break; fi
  if ! kill -0 "$LAUNCHER_PID" 2>/dev/null; then break; fi
  sleep 1
done
if [ ! -f "$ENDPOINT" ]; then
  echo "agent endpoint file was not written"; tail -40 "$WORK/launcher.out" || true; exit 1
fi
# Find the actual Minecraft client JVM PID for /proc metrics. The launcher prints the started
# client pid; prefer it, then fall back to pgrep patterns.
CLIENT_PID="$(sed -n 's/.*started pid=\([0-9][0-9]*\).*/\1/p' "$WORK/launcher.out" 2>/dev/null | head -1 || true)"
if [ -z "$CLIENT_PID" ]; then
  CLIENT_PID="$(pgrep -f 'net.minecraft.client.main.Main' | head -1 || true)"
fi
if [ -z "$CLIENT_PID" ]; then
  CLIENT_PID="$(pgrep -f 'mc-ai-launcher' | head -1 || true)"
fi
echo "client pid=${CLIENT_PID:-unknown}"
# Capture client metrics while the client is still alive (disconnect scenario kills it later).
{
  echo "client pid=${CLIENT_PID:-unknown} (initial)"
  ps -o pid,rss,nlwp,pcpu,etime,cmd -p "${CLIENT_PID:-0}" 2>/dev/null || true
} > "$WORK/client-metrics.txt"

echo "== start mc-ai-task service"
TASK_SERVICE_ARGS=(--endpoint "$ENDPOINT" --api-endpoint "$API_ENDPOINT")
# E2E needs a controlled test channel for the player-takeover scenario. It is an HTTP RPC
# method on the task service (same single bridge connection), never a second bridge client.
if [ "$MODE" = "e2e" ]; then TASK_SERVICE_ARGS+=(--allow-test-commands); fi
"$TASK_SERVICE_BIN" "${TASK_SERVICE_ARGS[@]}" \
  > "$TASK_LOG" 2>&1 &
TASK_PID=$!
SVC_READY=0
for _ in $(seq 1 90); do
  if [ -f "$API_ENDPOINT" ] && grep -q 'MC_AI_TASK_SERVICE_READY' "$TASK_LOG" 2>/dev/null; then SVC_READY=1; break; fi
  if ! kill -0 "$TASK_PID" 2>/dev/null; then break; fi
  sleep 1
done
if [ "$SVC_READY" != 1 ]; then
  echo "task service did not become ready"; tail -80 "$TASK_LOG" || true; exit 1
fi
echo "task service pid=$TASK_PID"; head -5 "$TASK_LOG" || true
{
  echo "service pid=$TASK_PID (initial)"
  ps -o pid,rss,nlwp,pcpu,etime,cmd -p "$TASK_PID" 2>/dev/null || true
} > "$WORK/service-metrics.txt"

GEO_HOME="$(cd "$(dirname "$GEO_PROBE_BIN")/.." && pwd)"
PROBE_ARGS=(--api-endpoint "$API_ENDPOINT" --mode "$MODE" --service-pid "${TASK_PID}" --client-pid "${CLIENT_PID:-}")
if [ "$MODE" = "longrun" ]; then
  PROBE_ARGS+=(--timeout 180 --longrun-tasks "$LONGRUN_TASKS")
else
  PROBE_ARGS+=(--timeout 260)
  if [ "${MCAI_ALLOW_UNVERIFIED_DIMENSION:-0}" = "1" ]; then
    PROBE_ARGS+=(--allow-unverified-dimension)
  fi
fi

service_cmd() {
  python3 - "$API_ENDPOINT" "$1" <<'PY'
import json, sys, time, urllib.request
ep = json.load(open(sys.argv[1]))
cmd = sys.argv[2]
body = {"protocolVersion": "1.0", "requestId": "script-%d" % int(time.time() * 1000),
        "method": "client.command", "params": {"type": cmd}}
req = urllib.request.Request(ep["rpcUrl"], data=json.dumps(body).encode(),
                             headers={"Authorization": "Bearer " + ep["token"],
                                      "Content-Type": "application/json"})
try:
    with urllib.request.urlopen(req, timeout=8) as r:
        print(r.read().decode())
except Exception as e:
    print("service_cmd_error", e)
PY
}

echo "== run external task-service probe mode=$MODE"
set +e
"$JAVA_BIN" -cp "$GEO_HOME/lib/*" io.mcai.geopath.GeoPathTaskServiceProbe "${PROBE_ARGS[@]}" \
  > "$WORK/probe.out" 2>&1 &
PROBE_PID=$!
TAKEN=0
DIM=0
DIM_START=0
DIM_FILL=0
DIM_CLOSE=0
DIM_CLOSE_RETRY=0
DIM_CLOSE_TIME=0
DISC=0
while kill -0 "$PROBE_PID" 2>/dev/null; do
  if [ "$TAKEN" = 0 ] && grep -q '^GEO_TASK_SERVICE_PROBE_TAKEOVER_READY' "$WORK/probe.out" 2>/dev/null; then
    echo "== trigger player takeover via task-service client.command open_inventory"
    service_cmd open_inventory || true
    sleep 2
    service_cmd close_screen || true
    TAKEN=1
  fi
  if [ "$DIM" = 0 ] && grep -q '^GEO_TASK_SERVICE_PROBE_DIMENSION_READY' "$WORK/probe.out" 2>/dev/null; then
    echo "== trigger dimension switch via dedicated server stdin (effects first, then tp)"
    # Grant survival effects before crossing; the nether target chunk is not loaded yet before
    # the teleport, so the platform fill is issued after the teleport (see loop below). The
    # client may show a residual loading/connecting screen after the dimension change; we close
    # it via client.command after ~2s (retry once) so the new session becomes controllable.
    echo "effect give Tester minecraft:fire_resistance 300 0" >&3 || true
    echo "effect give Tester minecraft:slow_falling 300 0" >&3 || true
    echo "effect give Tester minecraft:resistance 300 4" >&3 || true
    echo "execute as Tester at @s in minecraft:the_nether run tp @s 0.5 120 0.5" >&3 || true
    DIM=1
    DIM_START=$(date +%s)
  fi
  NOW=$(date +%s)
  if [ "$DIM" = 1 ] && [ "$DIM_FILL" = 0 ] && [ $((NOW - DIM_START)) -ge 1 ]; then
    echo "execute in minecraft:the_nether run fill -2 118 -2 2 118 2 minecraft:stone" >&3 || true
    DIM_FILL=1
  fi
  if [ "$DIM" = 1 ] && [ "$DIM_FILL" = 1 ] && [ "$DIM_CLOSE" = 0 ] && [ $((NOW - DIM_START)) -ge 2 ]; then
    echo "== close residual screen after dimension switch"
    service_cmd close_screen || true
    DIM_CLOSE=1
    DIM_CLOSE_TIME=$NOW
  fi
  if [ "$DIM" = 1 ] && [ "$DIM_CLOSE" = 1 ] && [ "$DIM_CLOSE_RETRY" = 0 ] && [ $((NOW - DIM_CLOSE_TIME)) -ge 2 ]; then
    echo "== retry close residual screen after dimension switch"
    service_cmd close_screen || true
    DIM_CLOSE_RETRY=1
  fi
  if [ "$DISC" = 0 ] && grep -q '^GEO_TASK_SERVICE_PROBE_DISCONNECT_READY' "$WORK/probe.out" 2>/dev/null; then
    echo "== disconnect client (task service must stay alive)"
    "$LAUNCHER" stop --session "$SESSION" >/dev/null 2>&1 || true
    if [ -n "${CLIENT_PID:-}" ]; then kill "$CLIENT_PID" 2>/dev/null || true; fi
    DISC=1
  fi
  sleep 0.25
done
wait "$PROBE_PID"
PROBE_CODE=$?
set -e
cat "$WORK/probe.out"

# Snapshot observable service/client process stats for artifacts.
{
  echo "service pid=${TASK_PID:-unknown} (after probe)"
  ps -o pid,rss,nlwp,pcpu,etime,cmd -p "$TASK_PID" 2>/dev/null || true
  echo "alive_after_probe=$(kill -0 "$TASK_PID" 2>/dev/null && echo yes || echo no)"
} >> "$WORK/service-metrics.txt"
{
  echo "client pid=${CLIENT_PID:-unknown} (after probe)"
  ps -o pid,rss,nlwp,pcpu,etime,cmd -p "${CLIENT_PID:-0}" 2>/dev/null || true
} >> "$WORK/client-metrics.txt"

OK_MARKER="TASK_E2E_OK"
if [ "$MODE" = "longrun" ]; then OK_MARKER="TASK_SERVICE_SOAK_OK"; fi
if [ "$PROBE_CODE" != 0 ] || ! grep -q "^$OK_MARKER" "$WORK/probe.out"; then
  echo "task-service probe failed mode=$MODE (exit $PROBE_CODE)"
  echo "--- task-service.log"; tail -80 "$TASK_LOG" || true
  echo "--- launcher.out"; tail -20 "$WORK/launcher.out" || true
  echo "--- client log tail"; tail -80 "$CLIENT_LOG" | cut -c1-280 || true
  echo "--- server log tail"; tail -60 "$SERVER_DIR/server.log" || true
  exit 1
fi
echo "== task-service probe passed mode=$MODE"
