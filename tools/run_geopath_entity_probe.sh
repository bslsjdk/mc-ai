#!/usr/bin/env bash
# Stage 6 entity probe: summon a villager -> request_entities -> planEntityInteract ->
# navigate to stand -> look -> action_attack -> verify dead in a fresh entities_snapshot.
# Usage: run_geopath_entity_probe.sh <launcher-bin> <agent-jar> <geopath-probe-bin> <mapping-props> <work-dir>
set -euo pipefail
VERSION="${MCAI_MC_VERSION:-1.21.1}"
LAUNCHER_ARGS=(${MCAI_LAUNCHER_ARGS:-})
LAUNCHER="$1"
AGENT_JAR="$2"
GEO_PROBE_BIN="$3"
MAPPING="$4"
WORK="$5"
ROOT="$WORK/root"
GAME="$WORK/game"
rm -rf "$WORK"
mkdir -p "$ROOT" "$GAME"

echo "== install vanilla $VERSION"
"$LAUNCHER" install --root "$ROOT" --version "$VERSION" --server

echo "== start dedicated superflat server"
SERVER_DIR="$WORK/server"
mkdir -p "$SERVER_DIR"
echo "eula=true" > "$SERVER_DIR/eula.txt"
printf 'online-mode=false\nlevel-seed=12345\nlevel-type=minecraft\\:flat\ngenerate-structures=false\nspawn-protection=0\nserver-port=25565\nenforce-secure-profile=false\nwhite-list=false\nenforce-whitelist=false\ndifficulty=peaceful\nspawn-monsters=false\nspawn-animals=true\nspawn-npcs=true\n' > "$SERVER_DIR/server.properties"
mkfifo "$SERVER_DIR/stdin.fifo"
( cd "$SERVER_DIR" && java -Xmx1G -jar "$ROOT/versions/$VERSION/server.jar" nogui \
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
# 26.3 renamed/changed the gamerule command and slimes kept spawning on 26.x despite
# spawn-monsters=false (observed slaying the probe player before it became controllable).
# Run peaceful and clear slimes; entity probe only summons its own villager.
echo "kill @e[type=minecraft:slime]" >&3

printf 'skipMultiplayerWarning:true\nonboardAccessibility:false\ntutorialStep:none\nrenderDistance:4\nnarrator:0\nsoundCategory_master:0.0\n' > "$GAME/options.txt"

echo "== launch vanilla client against the dedicated server"
CLIENT_LOG="$WORK/client-stdout.log"
SESSION="$GAME/mcai-session.json"
ENDPOINT="$WORK/endpoint.json"
export LIBGL_ALWAYS_SOFTWARE=1
export MESA_GL_VERSION_OVERRIDE=4.5
xvfb-run -a -s "-screen 0 1280x720x24" \
  "$LAUNCHER" launch --root "$ROOT" --version "$VERSION" --game-dir "$GAME" --name Tester --offline ${LAUNCHER_ARGS[@]} \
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

echo "== run the entity probe (summon the villager once the probe prints its ready line)"
set +e
"$GEO_PROBE_BIN" --entity "$ENDPOINT" 150 > "$WORK/probe.out" 2>&1 &
PROBE_PID=$!
PLACED=0
LOOP=0
for _ in $(seq 1 300); do
  LOOP=$((LOOP + 1))
  if [ $((LOOP % 10)) -eq 0 ]; then
    echo "kill @e[type=minecraft:slime]" >&3
  fi
  if [ "$PLACED" = 0 ] && [ -f "$WORK/probe.out" ]; then
    if [ "$PLACED" = 0 ] && grep -q '^GEO_ENTITY_PROBE_READY' "$WORK/probe.out"; then
      P=$(grep -m1 '^GEO_ENTITY_PROBE_POS ' "$WORK/probe.out" | awk '{print $2" "$3" "$4}' || true)
      if [ -n "$P" ]; then
        X=$(echo "$P" | awk '{print $1+3}')
        Y=$(echo "$P" | awk '{print $2}')
        Z=$(echo "$P" | awk '{print $3}')
        sleep 3
        # A summon shortly after world start/join can be discarded by the server; retry until
        # the server reports the sheep as present.
        for ATTEMPT in 1 2 3 4 5 6 7 8; do
          echo "summon minecraft:sheep $X $Y $Z {Health:1.0f,NoAI:1b,Silent:1b,PersistenceRequired:1b}" >&3
          sleep 1
          BEFORE=$(wc -l < "$SERVER_DIR/server.log")
          echo "execute if entity @e[type=minecraft:sheep]" >&3
          sleep 1
          if tail -n +$((BEFORE + 1)) "$SERVER_DIR/server.log" | grep -q 'Test passed'; then
            echo "entity sheep persisted on attempt $ATTEMPT"
            break
          fi
          echo "entity sheep discarded on attempt $ATTEMPT, retrying"
        done
        PLACED=1
      fi
    fi
  fi
  if ! kill -0 "$PROBE_PID" 2>/dev/null; then break; fi
  sleep 0.5
done
wait "$PROBE_PID"
PROBE_CODE=$?
set -e
cat "$WORK/probe.out"
if [ "$PROBE_CODE" != 0 ] || ! grep -q 'GEO_ENTITY_PROBE_OK' "$WORK/probe.out"; then
  echo "geopath entity probe failed (exit $PROBE_CODE)"
  echo "--- launcher.out"; tail -20 "$WORK/launcher.out" || true
  echo "--- client log tail"; tail -120 "$CLIENT_LOG" | cut -c1-300 || true
  echo "--- server log tail"; tail -40 "$SERVER_DIR/server.log" || true
  "$LAUNCHER" stop --session "$SESSION" || true
  echo "stop" >&3 || true
  pkill -f 'mc-ai-launcher' || true
  pkill -f 'net.minecraft.client.main.Main' || true
  exit 1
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
echo "== geopath entity probe passed"
