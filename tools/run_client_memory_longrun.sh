#!/usr/bin/env bash
# Stage 8 client-side memory long-run: real vanilla client + bridge agent on a dedicated
# superflat server, repeatedly running geopath probes (nav/task/program) while sampling the
# client JVM's RSS, thread count, heap usage and GC counters; forced GC at start/end for
# retained heap.
# Usage: run_client_memory_longrun.sh <launcher-bin> <agent-jar> <geopath-probe-bin> <mapping-props> <work-dir> [minutes] [rendered|headless]
set -euo pipefail
LAUNCHER="$1"
AGENT_JAR="$2"
GEO_PROBE_BIN="$3"
MAPPING="$4"
WORK="$5"
VERSION="${MCAI_MC_VERSION:-1.21.1}"
JAVA_BIN="${MCAI_JAVA:-java}"
LAUNCHER_ARGS=(${MCAI_LAUNCHER_ARGS:-})
MINUTES="${6:-20}"
MODE="${7:-${MCAI_MEMORY_MODE:-rendered}}"
ROOT="$WORK/root"
GAME="$WORK/game"
rm -rf "$WORK"
mkdir -p "$ROOT" "$GAME"
if [ "$MODE" != "rendered" ] && [ "$MODE" != "headless" ]; then
  echo "unknown memory long-run mode: $MODE (expected rendered|headless)"; exit 1
fi

echo "== install vanilla $VERSION"
"$LAUNCHER" install --root "$ROOT" --version "$VERSION" --server

echo "== start dedicated superflat server"
SERVER_DIR="$WORK/server"
mkdir -p "$SERVER_DIR"
echo "eula=true" > "$SERVER_DIR/eula.txt"
printf 'online-mode=false\nlevel-seed=12345\nlevel-type=minecraft\\:flat\ngenerate-structures=false\nspawn-protection=0\nserver-port=25565\nenforce-secure-profile=false\ndifficulty=peaceful\nspawn-monsters=false\nspawn-animals=true\nspawn-npcs=true\nwhite-list=false\nenforce-whitelist=false\n' > "$SERVER_DIR/server.properties"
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
# Slimes can still spawn in superflat worlds even with spawn-monsters=false on 26.x and kill
# the probe player mid-run (observed DeathScreen "slain by Slime"). Disable all natural
# spawning and clear any slimes that already spawned before probes start.
echo "gamerule doMobSpawning false" >&3
echo "kill @e[type=!player]" >&3
echo "kill @e[type=minecraft:slime]" >&3

printf 'skipMultiplayerWarning:true\nonboardAccessibility:false\ntutorialStep:none\nrenderDistance:4\nsimulationDistance:5\nnarrator:0\nsoundCategory_master:0.0\n' > "$GAME/options.txt"

echo "== launch vanilla client against the dedicated server"
CLIENT_LOG="$WORK/client-stdout.log"
SESSION="$GAME/mcai-session.json"
ENDPOINT="$WORK/endpoint.json"
export LIBGL_ALWAYS_SOFTWARE=1
export MESA_GL_VERSION_OVERRIDE=4.5
if [ "$VERSION" != "1.21.1" ]; then
  export SDL_VIDEODRIVER="${SDL_VIDEODRIVER:-offscreen}"
  export SDL_AUDIODRIVER="${SDL_AUDIODRIVER:-dummy}"
fi
EXTRA_AGENT_ARGS=()
RENDERED_ARGS=()
if [ "$MODE" = "headless" ]; then
  # Agent-side render skip: after world join the client tick hook skips the render calls,
  # measuring the no-frame RSS of the same real client + bridge + GeoPath3D chain.
  EXTRA_AGENT_ARGS+=("--jvm-arg" "-Dmcai.agent.headless=true")
  EXTRA_AGENT_ARGS+=("--jvm-arg" "-Dmcai.agent.visualSkip=${MCAI_AGENT_VISUAL_SKIP:-true}")
  EXTRA_AGENT_ARGS+=("--jvm-arg" "-Dmcai.agent.visualSkip.levelRendererTick=${MCAI_AGENT_VISUAL_SKIP_TICK:-false}")
  EXTRA_AGENT_ARGS+=("--jvm-arg" "-Dmcai.agent.visualSkip.levelRendererAllChanged=${MCAI_AGENT_VISUAL_SKIP_ALLCHANGED:-false}")
elif "$LAUNCHER" --help 2>&1 | grep -q -- '--rendered'; then
  # Newer launcher defaults to headless; rendered baseline must opt in explicitly.
  RENDERED_ARGS+=("--rendered")
fi
xvfb-run -a -s "-screen 0 1280x720x24" \
  "$LAUNCHER" launch --root "$ROOT" --version "$VERSION" --game-dir "$GAME" --name Tester --offline \
  "${RENDERED_ARGS[@]}" "${LAUNCHER_ARGS[@]}" \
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
  echo "agent endpoint file was not written"; tail -40 "$WORK/launcher.out" || true; exit 1
fi
for _ in $(seq 1 180); do
  if grep -q 'Tester joined the game' "$SERVER_DIR/server.log" 2>/dev/null; then break; fi
  sleep 1
done
sleep 5
if [ "$MODE" = "headless" ]; then
  HEADLESS_OK=0
  for _ in $(seq 1 60); do
    if grep -q 'MC_AI_AGENT_RENDER_SKIPPED' "$CLIENT_LOG" 2>/dev/null; then HEADLESS_OK=1; break; fi
    sleep 0.5
  done
  if [ "$HEADLESS_OK" != 1 ]; then
    echo "headless mode requested but render-skip marker is missing"
    tail -40 "$CLIENT_LOG" || true
    tail -20 "$WORK/launcher.out" || true
    exit 1
  fi
  echo "headless render-skip active: $(grep -c 'MC_AI_AGENT_RENDER_SKIPPED' "$CLIENT_LOG") markers"
fi

CLIENT_PID=$(pgrep -f 'net.minecraft.client.main.Main' | head -1 || true)
if [ -z "$CLIENT_PID" ]; then
  echo "client pid not found"; tail -40 "$WORK/launcher.out" || true; exit 1
fi
echo "client pid=$CLIENT_PID"

MEM_CSV="$WORK/memory.csv"
echo "elapsed_s,round,probe,rss_mb,threads,heap_used_mb,ygc,ygct,fgc,fgct" > "$MEM_CSV"

rss_mb() { awk '/VmRSS/{printf "%.1f", $2/1024}' "/proc/$CLIENT_PID/status" 2>/dev/null || echo ""; }
threads() { awk '/^Threads:/{print $2}' "/proc/$CLIENT_PID/status" 2>/dev/null || echo ""; }
heap_info() { jcmd "$CLIENT_PID" GC.heap_info 2>/dev/null | awk '/garbage-first heap|used /{print}' | tr '\n' ' ' || true; }
heap_used_mb() {
  jstat -gc "$CLIENT_PID" 2>/dev/null | awk 'NR==2{printf "%.1f", ($3+$4+$6+$8)/1024}'
}
jstat_cols() { jstat -gc "$CLIENT_PID" 2>/dev/null | awk 'NR==2{print $13","$14","$15","$16}'; }
sample() {
  local round="$1" probe="$2" elapsed="$3"
  local cols
  cols=$(jstat_cols || echo ",,,")
  echo "$elapsed,$round,$probe,$(rss_mb),$(threads),$(heap_used_mb),$cols" >> "$MEM_CSV"
}

START=$(date +%s)
echo "== forced GC baseline (retained heap)"
jcmd "$CLIENT_PID" GC.run >/dev/null 2>&1 || true
sleep 1
echo "MODE $MODE MINUTES $MINUTES" | tee "$WORK/memory-report.txt"
echo "BASELINE $(heap_info)" | tee -a "$WORK/memory-report.txt"
sample 0 baseline 0

ROUND=0
TASK_EVERY=3
PROGRAM_EVERY=4
while true; do
  NOW=$(date +%s); ELAPSED=$((NOW - START))
  if [ "$ELAPSED" -ge $((MINUTES * 60)) ]; then break; fi
  ROUND=$((ROUND + 1))
  PROBE="nav"
  if [ $((ROUND % PROGRAM_EVERY)) -eq 0 ]; then PROBE="program"
  elif [ $((ROUND % TASK_EVERY)) -eq 0 ]; then PROBE="task"; fi
  OUT="$WORK/probe-$ROUND.out"
  set +e
  timeout 120 "$GEO_PROBE_BIN" "--$PROBE" "$ENDPOINT" 90 > "$OUT" 2>&1
  CODE=$?
  set -e
  OK=0
  case "$PROBE" in
    nav) grep -q 'GEO_NAV_PROBE_OK' "$OUT" && OK=1 ;;
    task) grep -q 'GEO_TASK_PROBE_OK' "$OUT" && OK=1 ;;
    program) grep -q 'GEO_PROGRAM_PROBE_OK' "$OUT" && OK=1 ;;
  esac
  NOW=$(date +%s); ELAPSED=$((NOW - START))
  sample "$ROUND" "$PROBE" "$ELAPSED"
  FAIL_CLASS="ok"
  if [ "$OK" != 1 ]; then
    if grep -q 'player never became controllable' "$OUT" 2>/dev/null; then FAIL_CLASS="player_not_controllable"
    elif grep -q 'NO_PATH' "$OUT" 2>/dev/null; then FAIL_CLASS="NO_PATH"
    elif grep -q 'ground support' "$OUT" 2>/dev/null; then FAIL_CLASS="ground_support"
    elif grep -q 'REPLAN_RETRY_EXHAUSTED' "$OUT" 2>/dev/null; then FAIL_CLASS="REPLAN_RETRY_EXHAUSTED"
    elif grep -q 'DeathScreen' "$OUT" 2>/dev/null; then FAIL_CLASS="DeathScreen"
    else FAIL_CLASS="other"; fi
  fi
  echo "round=$ROUND probe=$PROBE ok=$OK fail=$FAIL_CLASS exit=$CODE elapsed=${ELAPSED}s rss=$(rss_mb)MB threads=$(threads) heap=$(heap_used_mb)MB" | tee -a "$WORK/memory-report.txt"
  if [ "$OK" != 1 ]; then
    echo "--- probe $ROUND ($PROBE) failed (exit $CODE), tail:"
    tail -8 "$OUT" || true
    {
      echo "== round $ROUND probe=$PROBE fail=$FAIL_CLASS exit=$CODE elapsed=${ELAPSED}s"
      echo "-- probe tail"
      tail -30 "$OUT" || true
      echo "-- server death/death-screen keys"
      grep -Ei "slain|died|death|killed|damage|Tester" "$SERVER_DIR/server.log" 2>/dev/null | tail -30 || true
      echo "-- client screen/use keys"
      grep -E "MC_AI_AGENT_SCREEN|USE_HOLD|USE_STATE|COMPONENT_" "$CLIENT_LOG" 2>/dev/null | tail -30 || true
    } > "$WORK/failure-round-$ROUND.txt" 2>&1 || true
  fi
  # stop early if the client died
  if ! kill -0 "$CLIENT_PID" 2>/dev/null; then echo "client exited at round $ROUND"; break; fi
  sleep 1
done

NOW=$(date +%s); ELAPSED=$((NOW - START))
echo "== forced GC at end (retained heap)"
jcmd "$CLIENT_PID" GC.run >/dev/null 2>&1 || true
sleep 1
echo "FINAL $(heap_info)" | tee -a "$WORK/memory-report.txt"
sample $((ROUND + 1)) final "$ELAPSED"
echo "== summary"
FAIL_COUNT=$(grep -c 'round=.* ok=0' "$WORK/memory-report.txt" 2>/dev/null || true)
echo "rounds=$ROUND elapsed=${ELAPSED}s failures=${FAIL_COUNT:-0}"
grep -E 'round=.* ok=0' "$WORK/memory-report.txt" 2>/dev/null | sed -E 's/.*probe=([a-z]+) ok=0 fail=([A-Za-z0-9_]+).*/fail_probe=\1 fail_class=\2/' | tee -a "$WORK/memory-report.txt" || true
tail -1 "$MEM_CSV"
echo "--- memory.csv tail"
tail -5 "$MEM_CSV"
cp "$MEM_CSV" "$WORK/memory-report.csv"

echo "== stop client and server"
"$LAUNCHER" stop --session "$SESSION" || true
wait "$LAUNCHER_PID" || true
echo "stop" >&3
exec 3>&-
wait "$SERVER_PID" || true
echo "== client memory long-run finished"
