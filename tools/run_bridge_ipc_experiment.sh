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
SESSION="$GAME/mcai-session.json"
ENDPOINT="$WORK/endpoint.json"
export LIBGL_ALWAYS_SOFTWARE=1
export MESA_GL_VERSION_OVERRIDE=4.5
EXTRA_AGENT_ARGS=()
if [ "${MCAI_AGENT_HEADLESS:-0}" = "1" ]; then
  EXTRA_AGENT_ARGS+=("--jvm-arg" "-Dmcai.agent.headless=true")
fi
xvfb-run -a -s "-screen 0 1280x720x24" \
  "$LAUNCHER" launch --root "$ROOT" --version 1.21.1 --game-dir "$GAME" --name Tester --offline \
  --memory 512 --server 127.0.0.1:25565 --log "$CLIENT_LOG" --session "$SESSION" \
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

echo "== run bridge probe (loopback IPC)"
set +e
"$PROBE_BIN" "$ENDPOINT" 150 > "$WORK/probe.out" 2>&1
PROBE_CODE=$?
set -e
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
