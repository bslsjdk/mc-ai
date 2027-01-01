#!/usr/bin/env bash
# Stage 7 real-client action-task E2E/15min-soak runner: dedicated superflat server + vanilla
# client + bridge agent + resident mc-ai-task service + external HTTP/MCP probe.
# Fixture commands (server stdin give/setblock/summon) are driven by probe request files; game
# operations and verification go only through the task service. client.command is used solely
# for closing a residual dimension-change screen (never as operation acceptance).
# Usage: run_geopath_task_action_probe.sh <launcher-bin> <agent-jar> <geopath-probe-bin> \
#          <mapping-props> <task-service-bin> <work-dir> [e2e|soak] [soak-seconds]
set -euo pipefail
LAUNCHER="$1"
AGENT_JAR="$2"
GEO_PROBE_BIN="$3"
MAPPING="$4"
TASK_SERVICE_BIN="$5"
WORK="$6"
MODE="${7:-${MCAI_ACTION_MODE:-e2e}}"
SOAK_SECONDS="${8:-${MCAI_SOAK_SECONDS:-930}}"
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
FIX_REQ="$WORK/fixture.request"
FIX_ACK="$WORK/fixture.ack"
FIX_LOG="$WORK/fixture.log"
JVM_HEAP_LOG="$WORK/jvm-heap.txt"
rm -rf "$WORK"
mkdir -p "$ROOT" "$GAME" "$SERVER_DIR"
: > "$FIX_ACK"
: > "$FIX_LOG"
: > "$JVM_HEAP_LOG"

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
CLIENT_PID="$(sed -n 's/.*started pid=\([0-9][0-9]*\).*/\1/p' "$WORK/launcher.out" 2>/dev/null | head -1 || true)"
if [ -z "$CLIENT_PID" ]; then CLIENT_PID="$(pgrep -f 'net.minecraft.client.main.Main' | head -1 || true)"; fi
if [ -z "$CLIENT_PID" ]; then CLIENT_PID="$(pgrep -f 'mc-ai-launcher' | head -1 || true)"; fi
echo "client pid=${CLIENT_PID:-unknown}"

echo "== start mc-ai-task service"
TASK_SERVICE_ARGS=(--endpoint "$ENDPOINT" --api-endpoint "$API_ENDPOINT")
# e2e uses client.command only to close a residual cross-dimension loading screen.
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
  echo "task service did not become ready"; tail -120 "$TASK_LOG" || true; exit 1
fi
echo "task service pid=$TASK_PID"; head -5 "$TASK_LOG" || true
{
  echo "service pid=$TASK_PID (initial)"
  ps -o pid,rss,nlwp,pcpu,etime,cmd -p "$TASK_PID" 2>/dev/null || true
} > "$WORK/service-metrics.txt"
{
  echo "client pid=${CLIENT_PID:-unknown} (initial)"
  ps -o pid,rss,nlwp,pcpu,etime,cmd -p "${CLIENT_PID:-0}" 2>/dev/null || true
} > "$WORK/client-metrics.txt"

GEO_HOME="$(cd "$(dirname "$GEO_PROBE_BIN")/.." && pwd)"
PROBE_ARGS=(--api-endpoint "$API_ENDPOINT" --mode "$MODE" --out-dir "$WORK"
            --fixture-request "$FIX_REQ" --fixture-ack "$FIX_ACK" --service-pid "$TASK_PID")
if [ "$MODE" = "soak" ]; then
  PROBE_ARGS+=(--timeout $((SOAK_SECONDS + 240)) --soak-seconds "$SOAK_SECONDS")
  SOAK_OK_MARKER="TASK_ACTION_SOAK_OK"
else
  PROBE_ARGS+=(--timeout 420)
  SOAK_OK_MARKER="TASK_ACTION_E2E_OK"
fi

service_cmd() {
  python3 - "$API_ENDPOINT" "$1" <<'PY'
import json, sys, time, urllib.request
ep = json.load(open(sys.argv[1]))
body = {"protocolVersion": "1.0", "requestId": "script-%d" % int(time.time() * 1000),
        "method": "client.command", "params": {"type": sys.argv[2]}}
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

echo "== run Stage7 action probe mode=$MODE version=$VERSION"
START_TIME=$(date +%s)
set +e
"$JAVA_BIN" -cp "$GEO_HOME/lib/*" io.mcai.geopath.GeoPathActionProbe "${PROBE_ARGS[@]}" \
  > "$WORK/probe.out" 2>&1 &
PROBE_PID=$!
DIM=0; DIM_START=0; DIM_FILL=0; DIM_CLOSE=0; DIM_CLOSE_RETRY=0; DIM_CLOSE_TIME=0; DISC=0
FIX_LAST=""
NEXT_HEAP=0
while kill -0 "$PROBE_PID" 2>/dev/null; do
  # 1) fixture request file -> server stdin
  if [ -f "$FIX_REQ" ]; then
    FIX_SEQ="$(sed -n '1p' "$FIX_REQ" 2>/dev/null || true)"
    if [ -n "$FIX_SEQ" ] && [ "$FIX_SEQ" != "$FIX_LAST" ]; then
      while IFS= read -r line; do
        [ -n "$line" ] || continue
        echo "$line" >&3 || true
        echo "fixture seq=$FIX_SEQ cmd=$line" >> "$FIX_LOG"
      done < <(sed -n '2,$p' "$FIX_REQ")
      sleep 0.2
      printf '%s\n' "$FIX_SEQ" > "$FIX_ACK.tmp" && mv "$FIX_ACK.tmp" "$FIX_ACK"
      FIX_LAST="$FIX_SEQ"
    fi
  fi
  # 2) dimension switch safety: effects -> tp -> 1s fill platform -> 2s close screen (retry)
  if [ "$DIM" = 0 ] && grep -q '^GEO_ACTION_PROBE_DIMENSION_READY' "$WORK/probe.out" 2>/dev/null; then
    echo "== trigger real dimension change (safe nether platform, effects first)"
    echo "effect give Tester minecraft:fire_resistance 300 0" >&3 || true
    echo "effect give Tester minecraft:slow_falling 300 0" >&3 || true
    echo "effect give Tester minecraft:resistance 300 4" >&3 || true
    echo "execute as Tester at @s in minecraft:the_nether run tp @s 0.5 120 0.5" >&3 || true
    DIM=1; DIM_START=$(date +%s)
  fi
  NOW=$(date +%s)
  if [ "$DIM" = 1 ] && [ "$DIM_FILL" = 0 ] && [ $((NOW - DIM_START)) -ge 1 ]; then
    echo "execute in minecraft:the_nether run fill -2 118 -2 2 118 2 minecraft:stone" >&3 || true
    DIM_FILL=1
  fi
  if [ "$DIM" = 1 ] && [ "$DIM_FILL" = 1 ] && [ "$DIM_CLOSE" = 0 ] && [ $((NOW - DIM_START)) -ge 2 ]; then
    echo "== close residual screen after dimension switch (test-only cleanup)"
    service_cmd close_screen || true
    DIM_CLOSE=1; DIM_CLOSE_TIME=$NOW
  fi
  if [ "$DIM" = 1 ] && [ "$DIM_CLOSE" = 1 ] && [ "$DIM_CLOSE_RETRY" = 0 ] && [ $((NOW - DIM_CLOSE_TIME)) -ge 2 ]; then
    service_cmd close_screen || true
    DIM_CLOSE_RETRY=1
  fi
  # 3) client disconnect scenario
  if [ "$DISC" = 0 ] && grep -q '^GEO_ACTION_PROBE_DISCONNECT_READY' "$WORK/probe.out" 2>/dev/null; then
    echo "== disconnect client (service must stay alive and clean up action)"
    "$LAUNCHER" stop --session "$SESSION" >/dev/null 2>&1 || true
    if [ -n "${CLIENT_PID:-}" ]; then kill "$CLIENT_PID" 2>/dev/null || true; fi
    DISC=1
  fi
  # 4) periodic JVM heap snapshot (jcmd GC.heap_info) for soak evidence
  if [ "$NOW" -ge "$NEXT_HEAP" ]; then
    NEXT_HEAP=$((NOW + 60))
    if command -v jcmd >/dev/null 2>&1; then
      { echo "=== unix=$NOW elapsed=$(($(date +%s) - START_TIME))"; jcmd "$TASK_PID" GC.heap_info 2>&1 || true; } >> "$JVM_HEAP_LOG"
    fi
  fi
  sleep 0.15
done
wait "$PROBE_PID"
PROBE_CODE=$?
set -e
cat "$WORK/probe.out"

{
  echo "service pid=${TASK_PID:-unknown} (after probe)"
  ps -o pid,rss,nlwp,pcpu,etime,cmd -p "$TASK_PID" 2>/dev/null || true
  echo "alive_after_probe=$(kill -0 "$TASK_PID" 2>/dev/null && echo yes || echo no)"
} >> "$WORK/service-metrics.txt"
{
  echo "client pid=${CLIENT_PID:-unknown} (after probe)"
  ps -o pid,rss,nlwp,pcpu,etime,cmd -p "${CLIENT_PID:-0}" 2>/dev/null || true
} >> "$WORK/client-metrics.txt"

if [ "$PROBE_CODE" != 0 ] || ! grep -q "^$SOAK_OK_MARKER" "$WORK/probe.out"; then
  echo "Stage7 action probe failed mode=$MODE (exit $PROBE_CODE)"
  echo "--- task-service.log"; tail -80 "$TASK_LOG" || true
  echo "--- launcher.out"; tail -20 "$WORK/launcher.out" || true
  echo "--- client log tail"; tail -80 "$CLIENT_LOG" | cut -c1-280 || true
  echo "--- server log tail"; tail -60 "$SERVER_DIR/server.log" || true
  exit 1
fi
# e2e strictness: the real client must have received action_cancel for in-flight cleanup.
if [ "$MODE" = "e2e" ]; then
  if ! grep -q 'MC_AI_AGENT_CANCEL' "$CLIENT_LOG"; then
    echo "Stage7 e2e strict check failed: client never logged MC_AI_AGENT_CANCEL"; exit 1
  fi
  echo "client log action_cancel evidence: $(grep -c 'MC_AI_AGENT_CANCEL' "$CLIENT_LOG") line(s)"
fi
if [ "$MODE" = "soak" ]; then
  ELAPSED_MS="$(sed -n 's/.*GEO_ACTION_PROBE_SOAK_PERF .*elapsed_ms=\([0-9][0-9]*\).*/\1/p' "$WORK/probe.out" | tail -1)"
  if [ -z "$ELAPSED_MS" ] || [ "$ELAPSED_MS" -lt 900000 ]; then
    echo "Stage7 soak strict check failed: elapsed_ms=${ELAPSED_MS:-missing} (<900000)"; exit 1
  fi
fi
if grep -q '---- Minecraft Crash Report ----' "$CLIENT_LOG" 2>/dev/null; then
  echo "crash report found in client log"; exit 1
fi
echo "== Stage7 action probe passed mode=$MODE"
