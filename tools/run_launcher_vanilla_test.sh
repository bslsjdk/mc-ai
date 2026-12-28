#!/usr/bin/env bash
# Real-client launcher test: install vanilla VERSION with mc-ai-launcher (asset policy), generate a
# world with the official server jar, launch the vanilla client under Xvfb + Mesa, verify it enters
# the world, then stop it. Records install/download/size/join metrics.
# Usage: run_launcher_vanilla_test.sh <launcher-bin> <work-dir> [version] [java-major] [assets-policy]
set -euo pipefail
LAUNCHER="$1"
WORK="$2"
VERSION="${3:-1.21.1}"
JAVA_MAJOR="${4:-21}"
ASSET_POLICY="${5:-minimal}"
ROOT="$WORK/root"
GAME="$WORK/game"
rm -rf "$WORK"
mkdir -p "$ROOT" "$GAME/saves"
echo "== launcher real-client test version=$VERSION java=$JAVA_MAJOR assets=$ASSET_POLICY"

INSTALL_START_MS=$(date +%s%3N)
"$LAUNCHER" install --root "$ROOT" --version "$VERSION" --server --assets-policy "$ASSET_POLICY" \
  | tee "$WORK/install.log"
INSTALL_END_MS=$(date +%s%3N)
INSTALL_MS=$((INSTALL_END_MS - INSTALL_START_MS))
ASSETS_MB=$(du -sm "$ROOT/assets/objects" | awk '{print $1}')
ROOT_MB=$(du -sm "$ROOT" | awk '{print $1}')
OBJECT_FILES=$(find "$ROOT/assets/objects" -type f | wc -l | tr -d ' ')
echo "INSTALL_METRICS version=$VERSION assets=$ASSET_POLICY install_ms=$INSTALL_MS assets_objects_mb=$ASSETS_MB root_mb=$ROOT_MB object_files=$OBJECT_FILES"

ASSET_INDEX_ID=$(python3 - "$ROOT/versions/$VERSION/$VERSION.json" <<'PY'
import json,sys
print(json.load(open(sys.argv[1]))['assets'])
PY
)
python3 - "$ROOT/assets/indexes/$ASSET_INDEX_ID.json" "$ASSET_POLICY" <<'PY'
import json,sys
idx=json.load(open(sys.argv[1]))['objects']
policy=sys.argv[2]
sounds=sum(1 for k in idx if k.startswith('minecraft/sounds/'))
non_en=sum(1 for k in idx if k.startswith('minecraft/lang/') and not k.split('/')[-1].startswith('en_'))
print(f"ASSET_INDEX_CHECK policy={policy} objects={len(idx)} sounds={sounds} nonEnLang={non_en}")
if policy != 'full' and sounds != 0:
    raise SystemExit('minimal asset policy still contains sound objects')
if policy == 'minimal' and non_en != 0:
    raise SystemExit('minimal asset policy still contains non-English language objects')
PY

echo "== install a managed Java $JAVA_MAJOR runtime (Temurin JRE)"
JAVA_LINE=$("$LAUNCHER" java-install --root "$ROOT" --major "$JAVA_MAJOR")
echo "$JAVA_LINE"
JAVA_BIN=$(echo "$JAVA_LINE" | awk '{print $NF}')
"$LAUNCHER" java-list --root "$ROOT"
"$JAVA_BIN" -version 2>&1 | head -3

echo "== generate a singleplayer world with the official server jar"
SERVER_DIR="$WORK/server"
mkdir -p "$SERVER_DIR"
echo "eula=true" > "$SERVER_DIR/eula.txt"
printf 'online-mode=false\nlevel-seed=12345\n' > "$SERVER_DIR/server.properties"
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
  echo "server did not start"; tail -120 "$SERVER_DIR/server.log" || true; exit 1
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
LAUNCH_START_MS=$(date +%s%3N)
xvfb-run -a -s "-screen 0 1280x720x24" \
  "$LAUNCHER" launch --root "$ROOT" --version "$VERSION" --game-dir "$GAME" --name Tester --offline \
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
  echo "--- launcher.out"; tail -60 "$WORK/launcher.out" || true
  echo "--- client log tail"; tail -160 "$CLIENT_LOG" || true
  pkill -f 'mc-ai-launcher' || true
  pkill -f 'net.minecraft.client.main.Main' || true
  exit 1
fi
JOIN_MS=$(( $(date +%s%3N) - LAUNCH_START_MS ))
echo "JOIN_METRICS version=$VERSION assets=$ASSET_POLICY join_ms=$JOIN_MS"
grep -E 'joined the game|Time elapsed:|Loaded [0-9]+ advancements' "$CLIENT_LOG" | tail -6 || true
echo "== client entered the world; stopping via launcher"
"$LAUNCHER" stop --session "$SESSION" || true
wait "$LAUNCHER_PID" || true
echo "--- launcher.out"; cat "$WORK/launcher.out"

if grep -q '---- Minecraft Crash Report ----' "$CLIENT_LOG" 2>/dev/null; then
  echo "crash report found in client log"; exit 1
fi
echo "== status after stop"
"$LAUNCHER" status --session "$SESSION" || true
echo "== vanilla client test passed version=$VERSION assets=$ASSET_POLICY"
