#!/usr/bin/env bash
# Stage 5 block_delta probe: dedicated vanilla 1.21.1 server (superflat) + real client + bridge
# agent. The server console toggles one block with setblock; the probe verifies block_delta,
# a fresh blocks_snapshot and chunk versions.
# Usage: run_geopath_delta_probe.sh <launcher-bin> <agent-jar> <geopath-probe-bin> <mapping-props> <work-dir>
set -euo pipefail
LAUNCHER="$1"
AGENT_JAR="$2"
GEO_PROBE_BIN="$3"
MAPPING="$4"
WORK="$5"
ROOT="$WORK/root"
GAME="$WORK/game"
rm -rf "$WORK"
mkdir -p "$ROOT" "$GAME"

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

printf 'skipMultiplayerWarning:true\nonboardAccessibility:false\ntutorialStep:none\nrenderDistance:4\nnarrator:0\nsoundCategory_master:0.0\n' > "$GAME/options.txt"

echo "== launch vanilla client against the dedicated server"
CLIENT_LOG="$WORK/client-stdout.log"
SESSION="$GAME/mcai-session.json"
ENDPOINT="$WORK/endpoint.json"
export LIBGL_ALWAYS_SOFTWARE=1
export MESA_GL_VERSION_OVERRIDE=4.5
xvfb-run -a -s "-screen 0 1280x720x24" \
  "$LAUNCHER" launch --root "$ROOT" --version 1.21.1 --game-dir "$GAME" --name Tester --offline \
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

echo "== run block_delta probe"
"$GEO_PROBE_BIN" --delta "$ENDPOINT" 120 > "$WORK/probe.out" 2>&1 &
PROBE_PID=$!
TARGET=""
for _ in $(seq 1 120); do
  if [ -f "$WORK/probe.out" ]; then
    TARGET=$(grep -m1 '^GEO_DELTA_TARGET ' "$WORK/probe.out" | awk '{print $2" "$3" "$4}' || true)
  fi
  if [ -n "$TARGET" ]; then break; fi
  if ! kill -0 "$PROBE_PID" 2>/dev/null; then break; fi
  sleep 1
done
if [ -z "$TARGET" ]; then
  echo "probe never printed GEO_DELTA_TARGET"; cat "$WORK/probe.out" || true
  echo "--- launcher.out"; tail -20 "$WORK/launcher.out" || true
  echo "--- client log tail"; tail -80 "$CLIENT_LOG" | cut -c1-300 || true
  echo "--- server log tail"; tail -30 "$SERVER_DIR/server.log" || true
  "$LAUNCHER" stop --session "$SESSION" || true
  echo "stop" >&3 || true
  exit 1
fi
echo "== console setblock $TARGET stone"
echo "setblock $TARGET minecraft:stone" >&3
for _ in $(seq 1 20); do
  if grep -q 'GEO_NAV_PROBE_DELTA_OK' "$WORK/probe.out" 2>/dev/null; then break; fi
  if ! kill -0 "$PROBE_PID" 2>/dev/null; then break; fi
  sleep 0.5
done
echo "setblock $TARGET minecraft:air" >&3
FILL=""
for _ in $(seq 1 60); do
  if [ -f "$WORK/probe.out" ]; then
    FILL=$(grep -m1 '^GEO_DELTA_FILL_TARGET ' "$WORK/probe.out" | awk '{print $2" "$3" "$4" "$5" "$6" "$7}' || true)
  fi
  if [ -n "$FILL" ]; then break; fi
  if ! kill -0 "$PROBE_PID" 2>/dev/null; then break; fi
  sleep 1
done
if [ -z "$FILL" ]; then
  echo "probe never printed GEO_DELTA_FILL_TARGET"; cat "$WORK/probe.out" || true; exit 1
fi
read -r FX1 FY1 FZ1 FX2 FY2 FZ2 <<< "$FILL"
echo "== console fill $FX1 $FY1 $FZ1 $FX2 $FY2 $FZ2 stone"
echo "fill $FX1 $FY1 $FZ1 $FX2 $FY2 $FZ2 minecraft:stone" >&3
echo "give Tester minecraft:stone 1" >&3
set +e
wait "$PROBE_PID"
PROBE_CODE=$?
set -e
cat "$WORK/probe.out"
DELTAS=$(grep -c '^GEO_NAV_PROBE_DELTA ' "$WORK/probe.out" || true)
if [ "$PROBE_CODE" != 0 ] || ! grep -q 'GEO_NAV_PROBE_OK' "$WORK/probe.out" || [ "$DELTAS" -lt 1 ] \
    || ! grep -q 'GEO_NAV_PROBE_FILL_OK' "$WORK/probe.out" \
    || ! grep -q 'GEO_NAV_PROBE_USE_OK' "$WORK/probe.out"; then
  echo "geopath delta probe failed (exit $PROBE_CODE, deltas=$DELTAS)"
  echo "--- launcher.out"; tail -20 "$WORK/launcher.out" || true
  echo "--- client log tail"; tail -120 "$CLIENT_LOG" | cut -c1-300 || true
  echo "--- server log tail"; tail -40 "$SERVER_DIR/server.log" || true
  "$LAUNCHER" stop --session "$SESSION" || true
  echo "stop" >&3 || true
  pkill -f 'mc-ai-launcher' || true
  pkill -f 'net.minecraft.client.main.Main' || true
  exit 1
fi
echo "fill $FX1 $FY1 $FZ1 $FX2 $FY2 $FZ2 minecraft:air" >&3 || true
echo "== stop client and server"
"$LAUNCHER" stop --session "$SESSION" || true
wait "$LAUNCHER_PID" || true
echo "stop" >&3
exec 3>&-
wait "$SERVER_PID" || true
if grep -q '---- Minecraft Crash Report ----' "$CLIENT_LOG" 2>/dev/null; then
  echo "crash report found in client log"; exit 1
fi
echo "== geopath delta probe passed"
