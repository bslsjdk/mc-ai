#!/usr/bin/env bash
# Stage 3/4 experiment: attach mc-ai-bridge-agent to the real vanilla 1.21.1 client via -javaagent,
# verify the tick hook reads the player state and that injected forward input moves the player.
# Usage: run_bridge_agent_experiment.sh <launcher-bin> <agent-jar> <mapping-properties> <work-dir>
set -euo pipefail
LAUNCHER="$1"
AGENT_JAR="$2"
MAPPING="$3"
WORK="$4"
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
printf 'online-mode=false\nlevel-seed=12345\n' > "$SERVER_DIR/server.properties"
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

echo "== launch vanilla client with -javaagent"
CLIENT_LOG="$WORK/client-stdout.log"
SESSION="$GAME/mcai-session.json"
export LIBGL_ALWAYS_SOFTWARE=1
export MESA_GL_VERSION_OVERRIDE=4.5
EXTRA_AGENT_ARGS=()
if [ "${MCAI_AGENT_HEADLESS:-0}" = "1" ]; then
  EXTRA_AGENT_ARGS+=("--jvm-arg" "-Dmcai.agent.headless=true")
fi
xvfb-run -a -s "-screen 0 1280x720x24" \
  "$LAUNCHER" launch --root "$ROOT" --version 1.21.1 --game-dir "$GAME" --name Tester --offline \
  --memory 512 --quick-play-singleplayer world --log "$CLIENT_LOG" --session "$SESSION" \
  --jvm-arg "-javaagent:$AGENT_JAR" --jvm-arg "-Dmcai.agent.mapping=$MAPPING" \
  --jvm-arg "-Dmcai.agent.forwardTicks=40" --jvm-arg "-Dmcai.agent.logEvery=20" \
  "${EXTRA_AGENT_ARGS[@]}" \
  > "$WORK/launcher.out" 2>&1 &
LAUNCHER_PID=$!

DONE=0
for _ in $(seq 1 300); do
  if [ -f "$CLIENT_LOG" ] && grep -q 'MC_AI_AGENT_INPUT_OFF' "$CLIENT_LOG"; then
    DONE=1; break
  fi
  if ! kill -0 "$LAUNCHER_PID" 2>/dev/null; then break; fi
  sleep 1
done
if [ "$DONE" != 1 ]; then
  echo "agent experiment did not complete"
  echo "--- launcher.out"; tail -40 "$WORK/launcher.out" || true
  echo "--- client log tail"; tail -80 "$CLIENT_LOG" || true
  pkill -f 'mc-ai-launcher' || true
  pkill -f 'net.minecraft.client.main.Main' || true
  exit 1
fi

python3 - "$CLIENT_LOG" <<'PY'
import re, sys
text = open(sys.argv[1], encoding='utf-8', errors='replace').read()
lines = text.splitlines()
premain = [l for l in lines if 'MC_AI_AGENT_PREMAIN ' in l]
transformed = [l for l in lines if 'MC_AI_AGENT_TRANSFORMED' in l]
resolved = [l for l in lines if 'MC_AI_AGENT_RESOLVED' in l]
on = [l for l in lines if 'MC_AI_AGENT_INPUT_ON' in l]
off = [l for l in lines if 'MC_AI_AGENT_INPUT_OFF' in l]
ticks = [l for l in lines if 'MC_AI_AGENT_TICK' in l and 'player=null' not in l]
errors = [l for l in lines if 'MC_AI_AGENT_' in l and ('ERROR' in l or 'HOOK_ERROR' in l)]
print('premain:', premain[:1])
print('transformed:', transformed[:1])
print('resolved:', resolved[:1])
print('input_on:', on[:1])
print('input_off:', off[:1])
print('tick samples with player:', len(ticks), ticks[:2])
print('agent errors:', errors[:3])
if not premain or not transformed or not resolved:
    raise SystemExit('missing premain/transform/resolve markers')
if not on or not off:
    raise SystemExit('missing input on/off markers')
m = re.search(r'moved=([-0-9.]+),([-0-9.]+),([-0-9.]+)', off[0])
if not m:
    raise SystemExit('no moved= in INPUT_OFF line')
dx, dy, dz = map(float, m.groups())
horizontal = (dx * dx + dz * dz) ** 0.5
print(f'moved dx={dx:.4f} dy={dy:.4f} dz={dz:.4f} horizontal={horizontal:.4f}')
if horizontal < 1.0:
    raise SystemExit(f'player did not move enough: horizontal={horizontal:.4f}')
if len(ticks) < 2:
    raise SystemExit('not enough tick samples with player')
if errors:
    raise SystemExit('agent reported errors: ' + errors[0])
headless = __import__('os').environ.get('MCAI_AGENT_HEADLESS', '0') == '1'
if headless:
    installed = [l for l in lines if 'MC_AI_AGENT_RENDER_SKIP_INSTALLED' in l]
    skipped = [l for l in lines if 'MC_AI_AGENT_RENDER_SKIPPED' in l]
    print('render_skip_installed:', installed[:1])
    print('render_skipped:', skipped[:2])
    if not installed:
        raise SystemExit('headless requested but render skip was not installed')
    if not skipped:
        raise SystemExit('headless requested but no render skip marker was logged')
print('agent experiment checks passed')
PY

echo "== stop client through launcher"
"$LAUNCHER" stop --session "$SESSION" || true
wait "$LAUNCHER_PID" || true
echo "--- launcher.out"; cat "$WORK/launcher.out"
if grep -q '---- Minecraft Crash Report ----' "$CLIENT_LOG" 2>/dev/null; then
  echo "crash report found in client log"; exit 1
fi
echo "== bridge agent experiment passed"
