#!/usr/bin/env bash
# Stage 2 real-client test: install vanilla 1.21.1 with mc-ai-launcher, generate a world with the
# official server jar, launch the vanilla client under Xvfb + Mesa, verify it enters the world, then stop it.
# Usage: run_launcher_vanilla_test.sh <launcher-bin> <work-dir>
set -euo pipefail
LAUNCHER="$1"
WORK="$2"
ROOT="$WORK/root"
GAME="$WORK/game"
rm -rf "$WORK"
mkdir -p "$ROOT" "$GAME/saves"

echo "== install vanilla 1.21.1 (client + libraries + assets + server jar)"
"$LAUNCHER" install --root "$ROOT" --version 1.21.1 --server

echo "== install a managed Java 21 runtime (Temurin JRE)"
JAVA_LINE=$("$LAUNCHER" java-install --root "$ROOT" --major 21)
echo "$JAVA_LINE"
JAVA_BIN=$(echo "$JAVA_LINE" | awk '{print $NF}')
"$LAUNCHER" java-list --root "$ROOT"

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
  echo "no world generated"; ls -la "$SERVER_DIR"; exit 1
fi
cp -r "$SERVER_DIR/world" "$GAME/saves/world"
printf 'renderDistance:4\nsimulationDistance:5\nnarrator:0\nsoundCategory_master:0.0\n' > "$GAME/options.txt"

echo "== launch vanilla client under Xvfb"
CLIENT_LOG="$WORK/client-stdout.log"
SESSION="$GAME/mcai-session.json"
export LIBGL_ALWAYS_SOFTWARE=1
export MESA_GL_VERSION_OVERRIDE=4.5
xvfb-run -a -s "-screen 0 1280x720x24" \
  "$LAUNCHER" launch --root "$ROOT" --version 1.21.1 --game-dir "$GAME" --name Tester --offline \
  --java "$JAVA_BIN" --memory 512 --quick-play-singleplayer world --log "$CLIENT_LOG" --session "$SESSION" \
  > "$WORK/launcher.out" 2>&1 &
LAUNCHER_PID=$!

JOINED=0
for _ in $(seq 1 300); do
  if [ -f "$CLIENT_LOG" ] && grep -q 'joined the game' "$CLIENT_LOG" \
      && grep -q 'Time elapsed:' "$CLIENT_LOG" && grep -q 'Loaded [0-9]* advancements' "$CLIENT_LOG"; then
    JOINED=1; break
  fi
  if ! kill -0 "$LAUNCHER_PID" 2>/dev/null; then break; fi
  sleep 1
done
if [ "$JOINED" != 1 ]; then
  echo "client did not enter the world"
  echo "--- launcher.out"; tail -40 "$WORK/launcher.out" || true
  echo "--- client log tail"; tail -120 "$CLIENT_LOG" || true
  pkill -f 'mc-ai-launcher' || true
  pkill -f 'net.minecraft.client.main.Main' || true
  exit 1
fi
echo "== client entered the world; stopping via launcher"
"$LAUNCHER" stop --session "$SESSION" || true
wait "$LAUNCHER_PID" || true
echo "--- launcher.out"; cat "$WORK/launcher.out"

if grep -q '---- Minecraft Crash Report ----' "$CLIENT_LOG" 2>/dev/null; then
  echo "crash report found in client log"; exit 1
fi
echo "== status after stop"
"$LAUNCHER" status --session "$SESSION" || true
echo "== vanilla client test passed"
