#!/usr/bin/env bash
# Stage 5 navigation chain probe: real vanilla client + bridge agent + GeoPath3D
# collector -> GoalResolver -> PlanOutput -> NavigationExecutionController -> bridge input.
# Usage: run_geopath_nav_probe.sh <launcher-bin> <agent-jar> <geopath-probe-bin> <mapping-props> <work-dir> [takeover]
set -euo pipefail
LAUNCHER="$1"
AGENT_JAR="$2"
GEO_PROBE_BIN="$3"
MAPPING="$4"
WORK="$5"
MODE="${6:-}"
ROOT="$WORK/root"
GAME="$WORK/game"
rm -rf "$WORK"
mkdir -p "$ROOT" "$GAME/saves"

echo "== install vanilla 1.21.1"
"$LAUNCHER" install --root "$ROOT" --version 1.21.1 --server

echo "== generate a singleplayer world with the official server jar"
SERVER_DIR="$WORK/server"
mkdir -p "$SERVER_DIR"
echo "eula=true" > "$SERVER_DIR/eula.txt"
printf 'online-mode=false\nlevel-seed=12345\nlevel-type=minecraft\\:flat\ngenerate-structures=false\nspawn-protection=0\ndifficulty=peaceful\nspawn-monsters=false\nspawn-animals=false\nspawn-npcs=false\n' > "$SERVER_DIR/server.properties"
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
export MESA_GL_VERSION_OVERRIDE=4.5
xvfb-run -a -s "-screen 0 1280x720x24" \
  "$LAUNCHER" launch --root "$ROOT" --version 1.21.1 --game-dir "$GAME" --name Tester --offline \
  --memory 512 --quick-play-singleplayer world --log "$CLIENT_LOG" --session "$SESSION" \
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

echo "== run GeoPath3D navigation chain probe"
set +e
if [ "$MODE" = "takeover" ]; then
  "$GEO_PROBE_BIN" --nav "$ENDPOINT" 180 "" --takeover > "$WORK/probe.out" 2>&1
else
  "$GEO_PROBE_BIN" --nav "$ENDPOINT" 180 > "$WORK/probe.out" 2>&1
fi
PROBE_CODE=$?
set -e
cat "$WORK/probe.out"
if [ "$MODE" = "takeover" ]; then REQUIRED_OK='GEO_NAV_TAKEOVER_PROBE_OK'; else REQUIRED_OK='GEO_NAV_PROBE_OK'; fi
if [ "$PROBE_CODE" != 0 ] || ! grep -q "$REQUIRED_OK" "$WORK/probe.out"; then
  echo "geopath nav probe failed (exit $PROBE_CODE)"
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
echo "== geopath nav probe passed ($MODE)"
