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
"$GEO_PROBE_BIN" --mode "$ENDPOINT" 360 "$ARENA" > "$PROBE_LOG" 2>&1 &
PROBE_PID=$!

# Server-console command executor for the probe's arena scenarios. The probe writes a batch of
# vanilla server commands ending with "say MCAI_ARENA_READY <token>"; we forward the lines to the
# server stdin FIFO and acknowledge once the say marker appears in the server log (commands run
# in order on the server thread, so everything before the say has completed).
(
  while kill -0 "$PROBE_PID" 2>/dev/null; do
    if [ -f "$ARENA/cmd.request" ]; then
      if ! mv "$ARENA/cmd.request" "$ARENA/cmd.batch" 2>/dev/null; then
        continue
      fi
      TOKEN=$(tail -n 1 "$ARENA/cmd.batch" | awk '{print $NF}')
      while IFS= read -r line || [ -n "$line" ]; do
        [ -z "$line" ] && continue
        printf '%s\n' "$line" >&3
      done < "$ARENA/cmd.batch"
      OK=0
      for _ in $(seq 1 400); do
        if grep -qF "MCAI_ARENA_READY $TOKEN" "$SERVER_DIR/server.log" 2>/dev/null; then
          OK=1
          break
        fi
        sleep 0.05
      done
      rm -f "$ARENA/cmd.batch"
      if [ "$OK" != 1 ]; then
        echo "arena command batch $TOKEN timed out" > "$ARENA/cmd.error"
      fi
      touch "$ARENA/cmd.ready"
    else
      sleep 0.05
    fi
  done
) &
EXEC_PID=$!

fail_probe() {
  echo "$1"
  kill "$EXEC_PID" 2>/dev/null || true
  cat "$PROBE_LOG" 2>/dev/null || true
  echo "--- launcher.out"; tail -20 "$WORK/launcher.out" || true
  echo "--- client log tail"; tail -120 "$CLIENT_LOG" | cut -c1-300 || true
  echo "--- server log tail"; tail -60 "$SERVER_DIR/server.log" || true
  "$LAUNCHER" stop --session "$SESSION" || true
  echo "stop" >&3 || true
  kill "$PROBE_PID" 2>/dev/null || true
  pkill -f 'mc-ai-launcher' || true
  pkill -f 'net.minecraft.client.main.Main' || true
  exit 1
}

set +e
wait "$PROBE_PID"
PROBE_CODE=$?
set -e
kill "$EXEC_PID" 2>/dev/null || true
wait "$EXEC_PID" 2>/dev/null || true
cat "$PROBE_LOG"
EDGE_COUNT=$(grep -c '^GEO_MODE_PROBE_EDGE dir=' "$PROBE_LOG" || true)
if [ "$PROBE_CODE" != 0 ] || ! grep -q '^GEO_MODE_PROBE_OK$' "$PROBE_LOG" \
    || ! grep -q '^GEO_MODE_PROBE_GAP150 ' "$PROBE_LOG" \
    || ! grep -q '^GEO_MODE_PROBE_GAP_SUB150 ' "$PROBE_LOG" \
    || ! grep -q '^GEO_MODE_PROBE_EDGE_FALL mode=WALK fell=true' "$PROBE_LOG" \
    || ! grep -q '^GEO_MODE_PROBE_EDGE_FALL mode=SPRINT fell=true' "$PROBE_LOG" \
    || ! grep -q '^GEO_MODE_PROBE_EDGE_REPLAY .*noBackOffFalls=true' "$PROBE_LOG" \
    || ! grep -q '^GEO_MODE_PROBE_REPLAY mode=WALK .*status=VALID' "$PROBE_LOG" \
    || ! grep -q '^GEO_MODE_PROBE_REPLAY mode=SPRINT .*status=VALID' "$PROBE_LOG" \
    || ! grep -q '^GEO_MODE_PROBE_REPLAY mode=SNEAK .*status=VALID' "$PROBE_LOG" \
    || [ "${EDGE_COUNT:-0}" -lt 8 ]; then
  fail_probe "geopath mode probe failed (exit $PROBE_CODE, edgeDirs=$EDGE_COUNT)"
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
