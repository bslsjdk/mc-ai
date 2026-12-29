#!/usr/bin/env bash
# External-agent deterministic E2E probe: public UnifiedControlClient -> real client + bridge agent.
# Usage: run_external_agent_probe.sh <launcher-bin> <agent-jar> <protocol-install-dir> <mapping-props> <work-dir>
set -euo pipefail
VERSION="${MCAI_MC_VERSION:-1.21.1}"
JAVA_BIN="${MCAI_JAVA:-java}"
LAUNCHER_ARGS=(${MCAI_LAUNCHER_ARGS:-})
LAUNCHER="$1"
AGENT_JAR="$2"
PROTOCOL_DIR="$3"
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
printf 'online-mode=false\nlevel-seed=12345\nlevel-type=minecraft\\:flat\ngenerate-structures=false\nspawn-protection=0\nserver-port=25565\nenforce-secure-profile=false\nwhite-list=false\nenforce-whitelist=false\ndifficulty=peaceful\nspawn-monsters=false\nspawn-animals=true\nspawn-npcs=false\n' > "$SERVER_DIR/server.properties"
mkfifo "$SERVER_DIR/stdin.fifo"
( cd "$SERVER_DIR" && "$JAVA_BIN" -Xmx1G -jar "$ROOT/versions/$VERSION/server.jar" nogui \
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
export MESA_GL_VERSION_OVERRIDE="${MESA_GL_VERSION_OVERRIDE:-4.5}"
xvfb-run -a -s "-screen 0 1280x720x24" \
  "$LAUNCHER" launch --root "$ROOT" --version "$VERSION" --game-dir "$GAME" --name Tester --offline \
  --memory 512 --server 127.0.0.1:25565 --log "$CLIENT_LOG" --session "$SESSION" \
  "${LAUNCHER_ARGS[@]}" --jvm-arg "-javaagent:$AGENT_JAR" --jvm-arg "-Dmcai.agent.mapping=$MAPPING" \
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

echo "== run external-agent probe through public UnifiedControlClient"
set +e
"$JAVA_BIN" -cp "$PROTOCOL_DIR/lib/*" io.mcai.bridge.protocol.unified.ExternalAgentProbe "$ENDPOINT" \
  > "$WORK/probe.out" 2>&1 &
PROBE_PID=$!
GIVEN=0
for _ in $(seq 1 600); do
  if [ -f "$WORK/probe.out" ]; then
    if [ "$GIVEN" = 0 ] && grep -q '^EXT_PROBE_READY ' "$WORK/probe.out"; then
      COORD=$(grep -m1 '^EXT_PROBE_READY ' "$WORK/probe.out" | awk '{x="";y="";z=""; for(i=1;i<=NF;i++){if($i ~ /^x=/){x=substr($i,3)} if($i ~ /^y=/){y=substr($i,3)} if($i ~ /^z=/){z=substr($i,3)}} print x, y, z}')
      BX=$(echo "$COORD" | awk '{print $1}'); BY=$(echo "$COORD" | awk '{print $2}'); BZ=$(echo "$COORD" | awk '{print $3}')
      if [ -n "$BX" ] && [ -n "$BY" ] && [ -n "$BZ" ]; then
        echo "give Tester minecraft:stone 16" >&3
        echo "give Tester minecraft:oak_log 2" >&3
        echo "give Tester minecraft:diamond_sword 1" >&3
        echo "give Tester minecraft:lapis_lazuli 3" >&3
        echo "experience add Tester 30 levels" >&3
        echo "damage Tester 2" >&3
        echo "effect give Tester minecraft:speed 600 1" >&3
        echo "setblock $((BX + 2)) $BY $BZ minecraft:crafting_table" >&3
        echo "setblock $((BX + 2)) $BY $((BZ + 2)) minecraft:enchanting_table" >&3
        echo "setblock $((BX + 2)) $BY $((BZ - 2)) minecraft:anvil" >&3
        GIVEN=1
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
if [ "$PROBE_CODE" != 0 ] || ! grep -q '^EXT_PROBE_OK$' "$WORK/probe.out"; then
  echo "external agent probe failed (exit $PROBE_CODE)"
  echo "--- launcher.out"; tail -20 "$WORK/launcher.out" || true
  echo "--- client log tail"; tail -80 "$CLIENT_LOG" | cut -c1-300 || true
  echo "--- server log tail"; tail -40 "$SERVER_DIR/server.log" || true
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
echo "== external agent probe passed"
