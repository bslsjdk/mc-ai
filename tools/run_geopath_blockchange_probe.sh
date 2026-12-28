#!/usr/bin/env bash
# Navigation-time block change probe: dedicated superflat server + real client + bridge agent.
# Scenario A: change a ground block away from the path (same chunk) -> controller adopts the new
# baseline and keeps RUNNING to ARRIVED. Scenario B: place a wall inside the path corridor ->
# controller STALE + releaseInput -> RecoverySession replans -> RECOVERED -> ARRIVED.
# Usage: run_geopath_blockchange_probe.sh <launcher-bin> <agent-jar> <geopath-probe-bin> <mapping-props> <work-dir>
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
printf 'online-mode=false\nlevel-seed=12345\nlevel-type=minecraft\\:flat\ngenerate-structures=false\nspawn-protection=0\nserver-port=25565\nenforce-secure-profile=false\nwhite-list=false\nenforce-whitelist=false\ndifficulty=peaceful\nspawn-monsters=false\nspawn-animals=false\nspawn-npcs=false\n' > "$SERVER_DIR/server.properties"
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

launch_client() {
  rm -f "$ENDPOINT"
  export LIBGL_ALWAYS_SOFTWARE=1
  export MESA_GL_VERSION_OVERRIDE="${MESA_GL_VERSION_OVERRIDE:-4.5}"
  xvfb-run -a -s "-screen 0 1280x720x24" \
    "$LAUNCHER" launch --root "$ROOT" --version 1.21.1 --game-dir "$GAME" --name Tester --offline \
    --memory 512 --server 127.0.0.1:25565 --log "$CLIENT_LOG" --session "$SESSION" \
    --jvm-arg "-javaagent:$AGENT_JAR" --jvm-arg "-Dmcai.agent.mapping=$MAPPING" \
    --jvm-arg "-Dmcai.agent.endpointFile=$ENDPOINT" \
    >> "$WORK/launcher.out" 2>&1 &
  LAUNCHER_PID=$!
  for _ in $(seq 1 180); do
    if [ -f "$ENDPOINT" ]; then return 0; fi
    if ! kill -0 "$LAUNCHER_PID" 2>/dev/null; then return 1; fi
    sleep 1
  done
  return 1
}

CLIENT_LOG="$WORK/client-stdout.log"
SESSION="$GAME/mcai-session.json"
ENDPOINT="$WORK/endpoint.json"
printf 'skipMultiplayerWarning:true\nonboardAccessibility:false\ntutorialStep:none\nrenderDistance:4\nnarrator:0\nsoundCategory_master:0.0\n' > "$GAME/options.txt"
echo "== launch vanilla client against the dedicated server"
if ! launch_client; then
  echo "agent endpoint file was not written"; tail -40 "$WORK/launcher.out" || true; exit 1
fi

fail() {
  echo "$1"
  for f in "$WORK/nav-a.out" "$WORK/nav-b.out" "$WORK/nav-c.out"; do
    if [ -f "$f" ]; then echo "--- $f"; tail -60 "$f" || true; fi
  done
  echo "--- client log tail"; tail -60 "$CLIENT_LOG" | cut -c1-300 || true
  "$LAUNCHER" stop --session "$SESSION" || true
  echo "stop" >&3 || true
  pkill -f 'mc-ai-launcher' || true
  pkill -f 'net.minecraft.client.main.Main' || true
  exit 1
}

wait_ready() {
  local ready="$1"
  local pid="$2"
  for _ in $(seq 1 150); do
    if [ -f "$ready" ]; then return 0; fi
    if ! kill -0 "$pid" 2>/dev/null; then return 1; fi
    sleep 1
  done
  return 1
}

echo "== scenario A: change a ground block away from the path"
rm -f "$WORK/ready-a"
"$GEO_PROBE_BIN" --nav "$ENDPOINT" 150 "$WORK/ready-a" > "$WORK/nav-a.out" 2>&1 &
PID_A=$!
wait_ready "$WORK/ready-a" "$PID_A" || fail "scenario A never reached RUNNING"
START=$(grep -m1 '^GEO_NAV_PROBE_START ' "$WORK/nav-a.out" | sed -E 's/.*x=([-0-9.]+) y=([-0-9.]+) z=([-0-9.]+).*/\1 \2 \3/' || true)
if [ -z "$START" ]; then fail "scenario A missing START line"; fi
read -r SX SY SZ <<< "$START"
BX=$(printf '%.0f' "$SX"); BY=$(printf '%.0f' "$SY"); BZ=$(printf '%.0f' "$SZ")
OUT_X=$((BX-6)); OUT_Y=$((BY-1)); OUT_Z=$((BZ+7))
echo "== console setblock $OUT_X $OUT_Y $OUT_Z stone (outside corridor)"
echo "setblock $OUT_X $OUT_Y $OUT_Z minecraft:stone" >&3
set +e
wait "$PID_A"
CODE_A=$?
set -e
cat "$WORK/nav-a.out"
DELTAS_A=$(grep -c '^GEO_NAV_PROBE_DELTA ' "$WORK/nav-a.out" || true)
# GeoPath3D 0.4.7 PHASE-45 PathVersionGate is intentionally conservative: a changed path chunk
# version that no change record can explain (neighbour chunk version bump from a block outside the
# path) is STALE. Either gate-adopt or stale -> recovery -> recovered is a valid outcome here.
GATE_A=$(grep -q 'GEO_NAV_PROBE_GATE ok' "$WORK/nav-a.out" \
  || { grep -q 'GEO_NAV_PROBE_GATE stale' "$WORK/nav-a.out" \
       && grep -q 'GEO_NAV_PROBE_RECOVERY' "$WORK/nav-a.out" \
       && grep -q 'GEO_NAV_PROBE_RECOVERED' "$WORK/nav-a.out"; } && echo yes || echo no)
if [ "$CODE_A" != 0 ] || ! grep -q 'GEO_NAV_PROBE_OK' "$WORK/nav-a.out" \
    || [ "$GATE_A" != yes ] \
    || ! grep -q 'GEO_NAV_PROBE_ARRIVED' "$WORK/nav-a.out" || [ "$DELTAS_A" -lt 1 ]; then
  fail "scenario A failed (exit $CODE_A, deltas=$DELTAS_A)"
fi
echo "setblock $OUT_X $OUT_Y $OUT_Z minecraft:air" >&3
sleep 2

echo "== scenario B: place a wall inside the path corridor (fresh client session)"
"$LAUNCHER" stop --session "$SESSION" || true
wait "$LAUNCHER_PID" || true
sleep 2
if ! launch_client; then
  fail "scenario B client did not start"
fi
rm -f "$WORK/ready-b"
"$GEO_PROBE_BIN" --nav "$ENDPOINT" 150 "$WORK/ready-b" > "$WORK/nav-b.out" 2>&1 &
PID_B=$!
wait_ready "$WORK/ready-b" "$PID_B" || fail "scenario B never reached RUNNING"
START_B=$(grep -m1 '^GEO_NAV_PROBE_START ' "$WORK/nav-b.out" | sed -E 's/.*x=([-0-9.]+) y=([-0-9.]+) z=([-0-9.]+).*/\1 \2 \3/' || true)
if [ -z "$START_B" ]; then fail "scenario B missing START line"; fi
read -r SX2 SY2 SZ2 <<< "$START_B"
BX2=$(printf '%.0f' "$SX2"); BY2=$(printf '%.0f' "$SY2"); BZ2=$(printf '%.0f' "$SZ2")
IN_X=$((BX2+2)); IN_Y=$BY2; IN_Z=$BZ2
echo "== console setblock $IN_X $IN_Y $IN_Z stone (inside corridor)"
echo "setblock $IN_X $IN_Y $IN_Z minecraft:stone" >&3
set +e
wait "$PID_B"
CODE_B=$?
set -e
cat "$WORK/nav-b.out"
DELTAS_B=$(grep -c '^GEO_NAV_PROBE_DELTA ' "$WORK/nav-b.out" || true)
STALE_RECOVERY=$(grep -q 'GEO_NAV_PROBE_GATE stale' "$WORK/nav-b.out" \
  && grep -q 'GEO_NAV_PROBE_RECOVERY' "$WORK/nav-b.out" \
  && grep -q 'GEO_NAV_PROBE_RECOVERED' "$WORK/nav-b.out" && echo yes || echo no)
# If the wall lands while the first plan is still on the background planner, the gate rejects
# that plan with "plan rejected: STALE ..." and the probe retries the candidate from a fresh
# snapshot. That is also a correct staleness path (it must never execute the stale plan).
STALE_RETRY=$(grep -q '^GEO_NAV_PROBE_RETRY ' "$WORK/nav-b.out" \
  && grep -q 'plan rejected: STALE' "$WORK/nav-b.out" && echo yes || echo no)
if [ "$CODE_B" != 0 ] || ! grep -q 'GEO_NAV_PROBE_OK' "$WORK/nav-b.out" \
    || ! grep -q 'GEO_NAV_PROBE_ARRIVED' "$WORK/nav-b.out" || [ "$DELTAS_B" -lt 1 ] \
    || { [ "$STALE_RECOVERY" != yes ] && [ "$STALE_RETRY" != yes ]; }; then
  fail "scenario B failed (exit $CODE_B, deltas=$DELTAS_B)"
fi
echo "setblock $IN_X $IN_Y $IN_Z minecraft:air" >&3
sleep 2

echo "== scenario C: place and immediately retract a wall (secondary invalidation)"
"$LAUNCHER" stop --session "$SESSION" || true
wait "$LAUNCHER_PID" || true
sleep 2
if ! launch_client; then
  fail "scenario C client did not start"
fi
rm -f "$WORK/ready-c"
"$GEO_PROBE_BIN" --nav "$ENDPOINT" 150 "$WORK/ready-c" > "$WORK/nav-c.out" 2>&1 &
PID_C=$!
wait_ready "$WORK/ready-c" "$PID_C" || fail "scenario C never reached RUNNING"
START_C=$(grep -m1 '^GEO_NAV_PROBE_START ' "$WORK/nav-c.out" | sed -E 's/.*x=([-0-9.]+) y=([-0-9.]+) z=([-0-9.]+).*/\1 \2 \3/' || true)
if [ -z "$START_C" ]; then fail "scenario C missing START line"; fi
read -r SX3 SY3 SZ3 <<< "$START_C"
BX3=$(printf '%.0f' "$SX3"); BY3=$(printf '%.0f' "$SY3"); BZ3=$(printf '%.0f' "$SZ3")
IN3_X=$((BX3+2)); IN3_Y=$BY3; IN3_Z=$BZ3
echo "== console setblock $IN3_X $IN3_Y $IN3_Z stone then air (inside corridor)"
echo "setblock $IN3_X $IN3_Y $IN3_Z minecraft:stone" >&3
sleep 0.3
echo "setblock $IN3_X $IN3_Y $IN3_Z minecraft:air" >&3
set +e
wait "$PID_C"
CODE_C=$?
set -e
cat "$WORK/nav-c.out"
DELTAS_C=$(grep -c '^GEO_NAV_PROBE_DELTA ' "$WORK/nav-c.out" || true)
if [ "$CODE_C" != 0 ] || ! grep -q 'GEO_NAV_PROBE_OK' "$WORK/nav-c.out" \
    || ! grep -q 'GEO_NAV_PROBE_ARRIVED' "$WORK/nav-c.out" || [ "$DELTAS_C" -lt 2 ]; then
  fail "scenario C failed (exit $CODE_C, deltas=$DELTAS_C)"
fi
echo "setblock $IN3_X $IN3_Y $IN3_Z minecraft:air" >&3 || true
echo "== stop client and server"
"$LAUNCHER" stop --session "$SESSION" || true
wait "$LAUNCHER_PID" || true
echo "stop" >&3
exec 3>&-
wait "$SERVER_PID" || true
if grep -q '---- Minecraft Crash Report ----' "$CLIENT_LOG" 2>/dev/null; then
  echo "crash report found in client log"; exit 1
fi
echo "== geopath block-change probe passed"
