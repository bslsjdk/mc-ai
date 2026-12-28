#!/usr/bin/env bash
# SPRINT/SNEAK real-client probe over the bridge (WALK vs SPRINT tick comparison, SNEAK slower).
# Usage: run_geopath_mode_probe.sh <launcher-bin> <agent-jar> <geopath-probe-bin> <mapping-props> <work-dir>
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

echo "== run the mode probe"
ARENA="$WORK/arena"
PROBE_LOG="$WORK/probe.out"
mkdir -p "$ARENA"
"$GEO_PROBE_BIN" --mode "$ENDPOINT" 240 "$ARENA" > "$PROBE_LOG" 2>&1 &
PROBE_PID=$!

wait_file() {
  local f="$1"
  for _ in $(seq 1 900); do
    [ -f "$f" ] && return 0
    kill -0 "$PROBE_PID" 2>/dev/null || return 1
    sleep 0.1
  done
  return 1
}

wait_fill_count() {
  local want="$1"
  for _ in $(seq 1 200); do
    local got
    got=$(grep -F -c 'Successfully filled' "$SERVER_DIR/server.log" 2>/dev/null || true)
    [ "${got:-0}" -ge "$want" ] && return 0
    kill -0 "$PROBE_PID" 2>/dev/null || return 1
    sleep 0.1
  done
  return 1
}

fail_probe() {
  echo "$1"
  cat "$PROBE_LOG" 2>/dev/null || true
  echo "--- launcher.out"; tail -20 "$WORK/launcher.out" || true
  echo "--- client log tail"; tail -120 "$CLIENT_LOG" | cut -c1-300 || true
  echo "--- server log tail"; tail -40 "$SERVER_DIR/server.log" || true
  "$LAUNCHER" stop --session "$SESSION" || true
  echo "stop" >&3 || true
  kill "$PROBE_PID" 2>/dev/null || true
  pkill -f 'mc-ai-launcher' || true
  pkill -f 'net.minecraft.client.main.Main' || true
  exit 1
}

# Stage 1: top-slab ceiling (1.5-block gap) - standing blocked, sneaking passes.
if ! wait_file "$ARENA/gap.request"; then
  fail_probe "mode probe never requested the gap arena"
fi
read -r BX BY BZ < "$ARENA/gap.request"
GX1=$((BX + 1)); GX2=$((BX + 4)); GY=$((BY + 1)); GZ1=$((BZ - 1)); GZ2=$((BZ + 1))
BEFORE_FILL=$(grep -F -c 'Successfully filled' "$SERVER_DIR/server.log" 2>/dev/null || true)
echo "== console gap arena fill slabs $GX1 $GY $GZ1 $GX2 $GY $GZ2"
TP=$(awk -v bx="$BX" -v by="$BY" -v bz="$BZ" 'BEGIN{printf "%.1f %d %.1f", bx+0.5, by, bz+0.5}')
echo "tp Tester $TP -90 0" >&3
echo "fill $GX1 $GY $GZ1 $GX2 $GY $GZ2 minecraft:oak_slab[type=top]" >&3
if ! wait_fill_count $((BEFORE_FILL + 1)); then
  fail_probe "gap arena slab fill did not complete"
fi
sleep 0.5
touch "$ARENA/gap.ready"

# Stage 2: 3-block-deep pit at the platform edge - sneaking forward must not fall.
if ! wait_file "$ARENA/edge.request"; then
  fail_probe "mode probe never requested the edge arena"
fi
read -r BX BY BZ < "$ARENA/edge.request"
BEFORE_FILL=$(grep -F -c 'Successfully filled' "$SERVER_DIR/server.log" 2>/dev/null || true)
echo "== console edge arena clear slabs and dig pit"
TP=$(awk -v bx="$BX" -v by="$BY" -v bz="$BZ" 'BEGIN{printf "%.1f %d %.1f", bx+0.5, by, bz+0.5}')
echo "tp Tester $TP -90 0" >&3
echo "fill $((BX + 1)) $((BY + 1)) $((BZ - 1)) $((BX + 4)) $((BY + 1)) $((BZ + 1)) air" >&3
echo "fill $((BX + 3)) $((BY - 1)) $((BZ - 1)) $((BX + 6)) $((BY - 3)) $((BZ + 1)) air" >&3
if ! wait_fill_count $((BEFORE_FILL + 2)); then
  fail_probe "edge arena fill commands did not complete"
fi
sleep 0.5
touch "$ARENA/edge.ready"

set +e
wait "$PROBE_PID"
PROBE_CODE=$?
set -e
cat "$PROBE_LOG"
if [ "$PROBE_CODE" != 0 ] || ! grep -q 'GEO_MODE_PROBE_OK' "$PROBE_LOG" \
    || ! grep -q 'GEO_MODE_PROBE_GAP .* ok=true' "$PROBE_LOG" \
    || ! grep -q 'GEO_MODE_PROBE_EDGE .* ok=true' "$PROBE_LOG"; then
  fail_probe "geopath mode probe failed (exit $PROBE_CODE)"
fi
echo "== stop client and server"
"$LAUNCHER" stop --session "$SESSION" || true
wait "$LAUNCHER_PID" || true
echo "stop" >&3
exec 3>&-
wait "$SERVER_PID" || true
if grep -q '---- Minecraft Crash Report ----' "$CLIENT_LOG" 2>/dev/null; then
  echo "crash report found in client log"; exit 1
fi
echo "== geopath mode probe passed"
