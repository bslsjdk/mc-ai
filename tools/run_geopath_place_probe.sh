#!/usr/bin/env bash
# Stage 6 interaction probe: InteractionPlanner.planPlace -> navigate to stand -> set_look ->
# action_use -> verify block_delta/request_blocks/blockIdAt/inventory diff.
# Usage: run_geopath_place_probe.sh <launcher-bin> <agent-jar> <geopath-probe-bin> <mapping-props> <work-dir>
set -euo pipefail
VERSION="${MCAI_MC_VERSION:-1.21.1}"
JAVA_BIN="${MCAI_JAVA:-java}"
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
# 26.3 renamed/changed the gamerule command ("doMobSpawning" was rejected), so do not
# depend on it: start on peaceful and clear slimes periodically, switching to normal only
# for the survival damage/hunger test block (where the probe needs real food/health).
echo "kill @e[type=minecraft:slime]" >&3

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

echo "== run the place probe (give stone once the player has arrived at the stand)"
set +e
"$GEO_PROBE_BIN" --place "$ENDPOINT" "${MCAI_PLACE_TIMEOUT:-240}" > "$WORK/probe.out" 2>&1 &
PROBE_PID=$!
GIVEN=0
for _ in $(seq 1 900); do
  if [ "$GIVEN" = 0 ] && [ -f "$WORK/probe.out" ] && grep -q 'GEO_PLACE_PROBE_ARRIVED' "$WORK/probe.out"; then
    echo "give Tester minecraft:stone 16" >&3
    GIVEN=1
  fi
  if ! kill -0 "$PROBE_PID" 2>/dev/null; then break; fi
  sleep 0.5
done
wait "$PROBE_PID"
PROBE_CODE=$?
set -e
cat "$WORK/probe.out"
if [ "$PROBE_CODE" != 0 ] || ! grep -q 'GEO_PLACE_PROBE_OK' "$WORK/probe.out"; then
  echo "geopath place probe failed (exit $PROBE_CODE)"
  echo "--- launcher.out"; tail -20 "$WORK/launcher.out" || true
  echo "--- client log tail"; tail -120 "$CLIENT_LOG" | cut -c1-300 || true
  echo "--- server log tail"; tail -40 "$SERVER_DIR/server.log" || true
  "$LAUNCHER" stop --session "$SESSION" || true
  echo "stop" >&3 || true
  pkill -f 'mc-ai-launcher' || true
  pkill -f 'net.minecraft.client.main.Main' || true
  exit 1
fi
echo "== run the real-client operations probe (break/select/drop/use/pickup/equip/interact)"
set +e
"$GEO_PROBE_BIN" --ops "$ENDPOINT" 180 > "$WORK/ops.out" 2>&1 &
OPS_PID=$!
GIVEN_OPS=0
GIVEN_USE=0
GIVEN_PICKUP=0
GIVEN_EQUIP=0
GIVEN_CRAFT=0
GIVEN_FURNACE=0
GIVEN_FARM=0
GIVEN_BREED=0
GIVEN_REDSTONE=0
GIVEN_VEHICLE=0
GIVEN_BOAT=0
GIVEN_SURVIVAL=0
GIVEN_SURVIVAL_OFF=0
GIVEN_FISH=0
GIVEN_CART_POWER=0
GIVEN_ENCHANT=0
GIVEN_ANVIL=0
GIVEN_BOW=0
GIVEN_APPLE=0
GIVEN_HUNGRY=0
GIVEN_AIR_ON=0
GIVEN_AIR_OFF=0
GIVEN_XP=0
GIVEN_GAMEMODE=0
GIVEN_SHIELD=0
GIVEN_RESPAWN=0
GIVEN_VILLAGER=0
GIVEN_CART_CHECK=0
GIVEN_MOUNT=0
GIVEN_GRINDSTONE=0
GIVEN_STONECUTTER=0
GIVEN_LOOM=0
GIVEN_SMITHING=0
GIVEN_CARTOGRAPHY=0
GIVEN_BEACON=0
GIVEN_BREWING=0
GIVEN_CROSSBOW=0
GIVEN_TRIDENT=0
GIVEN_ELYTRA=0
GIVEN_ELYTRA_LAUNCH=0
GIVEN_BED=0
GIVEN_BED_RESPAWN=0
read_marker_xyz() {
  grep -m1 "^$1 " "$WORK/ops.out" | awk '{x="";y="";z=""; for(i=1;i<=NF;i++){if($i ~ /^x=/){x=substr($i,3)} if($i ~ /^y=/){y=substr($i,3)} if($i ~ /^z=/){z=substr($i,3)}} print x, y, z}'
}
for LOOP in $(seq 1 1400); do
  if [ -f "$WORK/ops.out" ]; then
    if [ $((LOOP % 10)) -eq 0 ]; then
      echo "kill @e[type=minecraft:slime]" >&3
    fi
    if [ "$GIVEN_OPS" = 0 ] && grep -q '^GEO_OPS_PROBE_READY ' "$WORK/ops.out"; then
      echo "give Tester minecraft:stone 16" >&3
      GIVEN_OPS=1
    fi
    if [ "$GIVEN_USE" = 0 ] && grep -q '^GEO_OPS_PROBE_USE_READY ' "$WORK/ops.out"; then
      echo "give Tester minecraft:milk_bucket 2" >&3
      GIVEN_USE=1
    fi
    if [ "$GIVEN_PICKUP" = 0 ] && grep -q '^GEO_OPS_PROBE_PICKUP_READY ' "$WORK/ops.out"; then
      PXY=$(read_marker_xyz GEO_OPS_PROBE_PICKUP_READY)
      PX=$(echo "$PXY" | awk '{print $1}'); PY=$(echo "$PXY" | awk '{print $2}'); PZ=$(echo "$PXY" | awk '{print $3}')
      if [ -n "$PX" ] && [ -n "$PZ" ]; then
        echo "summon minecraft:item $PX $PY $PZ {Item:{id:\"minecraft:dirt\",count:2}}" >&3
        GIVEN_PICKUP=1
      fi
    fi
    if [ "$GIVEN_EQUIP" = 0 ] && grep -q '^GEO_OPS_PROBE_EQUIP_READY ' "$WORK/ops.out"; then
      EXYZ=$(read_marker_xyz GEO_OPS_PROBE_EQUIP_READY)
      EX=$(echo "$EXYZ" | awk '{print $1}'); EY=$(echo "$EXYZ" | awk '{print $2}'); EZ=$(echo "$EXYZ" | awk '{print $3}')
      if [ -n "$EX" ] && [ -n "$EZ" ]; then
        echo "give Tester minecraft:diamond_chestplate 1" >&3
        echo "give Tester minecraft:bucket 1" >&3
        echo "summon minecraft:cow $(awk -v x="$EX" 'BEGIN{printf "%.3f", x+1.5}') $EY $EZ {NoAI:1b,Silent:1b,PersistenceRequired:1b}" >&3
        OPS_MARK="MCAI_OPS_EQUIP_DONE_${LOOP}"
        echo "say $OPS_MARK" >&3
        for _ in $(seq 1 150); do
          grep -q "$OPS_MARK" "$SERVER_DIR/server.log" 2>/dev/null && break
          kill -0 "${SERVER_PID:-0}" 2>/dev/null || break
          sleep 0.1
        done
        grep -q "$OPS_MARK" "$SERVER_DIR/server.log" 2>/dev/null || { echo "ops equip server barrier timeout $OPS_MARK" >&2; exit 1; }
        GIVEN_EQUIP=1
      fi
    fi
    if [ "$GIVEN_CRAFT" = 0 ] && grep -q '^GEO_OPS_PROBE_CRAFT_READY ' "$WORK/ops.out"; then
      CXYZ=$(read_marker_xyz GEO_OPS_PROBE_CRAFT_READY)
      CX=$(echo "$CXYZ" | awk '{print $1}'); CY=$(echo "$CXYZ" | awk '{print $2}'); CZ=$(echo "$CXYZ" | awk '{print $3}')
      if [ -n "$CX" ] && [ -n "$CZ" ]; then
        echo "setblock $CX $CY $CZ minecraft:crafting_table" >&3
        echo "give Tester minecraft:oak_log 1" >&3
        GIVEN_CRAFT=1
      fi
    fi
    if [ "$GIVEN_FURNACE" = 0 ] && grep -q '^GEO_OPS_PROBE_FURNACE_READY ' "$WORK/ops.out"; then
      FXYZ=$(read_marker_xyz GEO_OPS_PROBE_FURNACE_READY)
      FX=$(echo "$FXYZ" | awk '{print $1}'); FY=$(echo "$FXYZ" | awk '{print $2}'); FZ=$(echo "$FXYZ" | awk '{print $3}')
      if [ -n "$FX" ] && [ -n "$FZ" ]; then
        echo "setblock $FX $FY $FZ minecraft:furnace" >&3
        echo "give Tester minecraft:raw_iron 2" >&3
        echo "give Tester minecraft:coal 2" >&3
        GIVEN_FURNACE=1
      fi
    fi
    if [ "$GIVEN_FARM" = 0 ] && grep -q '^GEO_OPS_PROBE_FARM_READY ' "$WORK/ops.out"; then
      AX=$(read_marker_xyz GEO_OPS_PROBE_FARM_READY | awk '{print $1}')
      AY=$(read_marker_xyz GEO_OPS_PROBE_FARM_READY | awk '{print $2}')
      AZ=$(read_marker_xyz GEO_OPS_PROBE_FARM_READY | awk '{print $3}')
      if [ -n "$AX" ] && [ -n "$AZ" ]; then
        echo "setblock $AX $AY $AZ minecraft:dirt" >&3
        # Hydrate the plot: dry farmland with no crop can revert to dirt before seeding.
        echo "setblock $((AX+1)) $AY $AZ minecraft:water" >&3
        echo "clear Tester minecraft:oak_planks" >&3
        echo "give Tester minecraft:diamond_hoe 1" >&3
        echo "give Tester minecraft:wheat_seeds 1" >&3
        echo "give Tester minecraft:bone_meal 4" >&3
        GIVEN_FARM=1
      fi
    fi
    if [ "$GIVEN_BREED" = 0 ] && grep -q '^GEO_OPS_PROBE_BREED_READY ' "$WORK/ops.out"; then
      BXYZ=$(read_marker_xyz GEO_OPS_PROBE_BREED_READY)
      BX=$(echo "$BXYZ" | awk '{print $1}'); BY=$(echo "$BXYZ" | awk '{print $2}'); BZ=$(echo "$BXYZ" | awk '{print $3}')
      if [ -n "$BX" ] && [ -n "$BZ" ]; then
        echo "give Tester minecraft:wheat 2" >&3
        echo "summon minecraft:cow $(awk -v x="$BX" 'BEGIN{printf "%.3f", x+1.5}') $BY $BZ {NoAI:1b,Silent:1b,PersistenceRequired:1b}" >&3
        echo "summon minecraft:cow $(awk -v x="$BX" 'BEGIN{printf "%.3f", x+2.5}') $BY $BZ {NoAI:1b,Silent:1b,PersistenceRequired:1b}" >&3
        GIVEN_BREED=1
      fi
    fi
    if [ "$GIVEN_REDSTONE" = 0 ] && grep -q '^GEO_OPS_PROBE_REDSTONE_READY ' "$WORK/ops.out"; then
      RXYZ=$(read_marker_xyz GEO_OPS_PROBE_REDSTONE_READY)
      RX=$(echo "$RXYZ" | awk '{print $1}'); RY=$(echo "$RXYZ" | awk '{print $2}'); RZ=$(echo "$RXYZ" | awk '{print $3}')
      if [ -n "$RX" ] && [ -n "$RZ" ]; then
        # Lever needs a sturdy block below; the redstone anchor can coincide with the farmed
        # plot (farmland/water) left by the preceding stage, where the lever pops off.
        echo "setblock $RX $((RY-1)) $RZ minecraft:dirt" >&3
        echo "setblock $((RX+1)) $((RY-1)) $RZ minecraft:dirt" >&3
        echo "setblock $RX $RY $RZ minecraft:lever[face=floor,facing=east]" >&3
        echo "setblock $((RX+1)) $RY $RZ minecraft:redstone_lamp" >&3
        GIVEN_REDSTONE=1
      fi
    fi
    if [ "$GIVEN_VEHICLE" = 0 ] && grep -q '^GEO_OPS_PROBE_VEHICLE_READY ' "$WORK/ops.out"; then
      VXYZ=$(read_marker_xyz GEO_OPS_PROBE_VEHICLE_READY)
      VX=$(echo "$VXYZ" | awk '{print $1}'); VY=$(echo "$VXYZ" | awk '{print $2}'); VZ=$(echo "$VXYZ" | awk '{print $3}')
      if [ -n "$VX" ] && [ -n "$VZ" ]; then
        echo "clear Tester minecraft:wheat" >&3
        echo "clear Tester minecraft:bone_meal" >&3
        echo "clear Tester minecraft:wheat_seeds" >&3
        echo "clear Tester minecraft:diamond_hoe" >&3
        echo "setblock $VX $((VY+1)) $VZ minecraft:powered_rail[shape=north_south]" >&3
        echo "setblock $VX $((VY+1)) $((VZ-1)) minecraft:rail[shape=north_south]" >&3
        echo "setblock $VX $((VY+1)) $((VZ-2)) minecraft:rail[shape=north_south]" >&3
        # 26.x new minecart behavior launches a stationary cart only when a redstone
        # conductor sits next to the powered rail along the rail axis; put redstone_block
        # on the south side so the cart launches north along the two rails above.
        echo "setblock $VX $((VY+1)) $((VZ+1)) minecraft:stone" >&3
        echo "setblock $((VX-1)) $((VY+1)) $VZ minecraft:lever[face=floor,facing=east]" >&3
        # Leave the rail unpowered while mounting: with the south conductor present, a redstone
        # block here would launch the cart immediately under 26.x new minecart behavior.
        echo "give Tester minecraft:minecart 1" >&3
        GIVEN_VEHICLE=1
      fi
    fi
    if [ "$GIVEN_SURVIVAL" = 0 ] && grep -q '^GEO_OPS_PROBE_SURVIVAL_READY ' "$WORK/ops.out"; then
      echo "difficulty normal" >&3
      echo "damage Tester 5" >&3
      echo "effect give Tester minecraft:speed 20 1" >&3
      echo "effect give Tester minecraft:hunger 6 255" >&3
      echo "give Tester minecraft:cooked_beef 2" >&3
      GIVEN_SURVIVAL=1
    fi
    if [ "$GIVEN_SURVIVAL_OFF" = 0 ] && grep -q '^GEO_OPS_PROBE_SURVIVAL_OK$' "$WORK/ops.out"; then
      echo "difficulty peaceful" >&3
      echo "kill @e[type=minecraft:slime]" >&3
      GIVEN_SURVIVAL_OFF=1
    fi
    if [ "$GIVEN_HUNGRY" = 0 ] && grep -q '^GEO_OPS_PROBE_SURVIVAL_HUNGRY$' "$WORK/ops.out"; then
      echo "effect clear Tester minecraft:hunger" >&3
      GIVEN_HUNGRY=1
    fi
    if [ "$GIVEN_AIR_ON" = 0 ] && grep -q '^GEO_OPS_PROBE_SURVIVAL_AIR_READY ' "$WORK/ops.out"; then
      AXYZ=$(read_marker_xyz GEO_OPS_PROBE_SURVIVAL_AIR_READY)
      AX=$(echo "$AXYZ" | awk '{print $1}'); AY=$(echo "$AXYZ" | awk '{print $2}'); AZ=$(echo "$AXYZ" | awk '{print $3}')
      if [ -n "$AX" ] && [ -n "$AZ" ]; then
        echo "setblock $AX $AY $AZ minecraft:water" >&3
        echo "setblock $AX $((AY+1)) $AZ minecraft:water" >&3
        echo "setblock $AX $((AY+2)) $AZ minecraft:water" >&3
        # Enclose the column so flowing water does not push the player out of it.
        for DX in -1 1; do
          for DY in 0 1 2; do
            echo "setblock $((AX+DX)) $((AY+DY)) $AZ minecraft:stone" >&3
          done
        done
        for DZ in -1 1; do
          for DY in 0 1 2; do
            echo "setblock $AX $((AY+DY)) $((AZ+DZ)) minecraft:stone" >&3
          done
        done
        echo "tp Tester $(awk -v x="$AX" 'BEGIN{printf "%.2f", x+0.5}') $AY $(awk -v z="$AZ" 'BEGIN{printf "%.2f", z+0.5}')" >&3
        GIVEN_AIR_ON=1
      fi
    fi
    if [ "$GIVEN_AIR_OFF" = 0 ] && grep -q '^GEO_OPS_PROBE_SURVIVAL_AIR_OFF ' "$WORK/ops.out"; then
      AXYZ=$(read_marker_xyz GEO_OPS_PROBE_SURVIVAL_AIR_OFF)
      AX=$(echo "$AXYZ" | awk '{print $1}'); AY=$(echo "$AXYZ" | awk '{print $2}'); AZ=$(echo "$AXYZ" | awk '{print $3}')
      if [ -n "$AX" ] && [ -n "$AZ" ]; then
        echo "setblock $AX $AY $AZ minecraft:air" >&3
        echo "setblock $AX $((AY+1)) $AZ minecraft:air" >&3
        echo "setblock $AX $((AY+2)) $AZ minecraft:air" >&3
        GIVEN_AIR_OFF=1
      fi
    fi
    if [ "$GIVEN_XP" = 0 ] && grep -q '^GEO_OPS_PROBE_XP_READY ' "$WORK/ops.out"; then
      echo "xp add Tester 5 levels" >&3
      GIVEN_XP=1
    fi
    if [ "$GIVEN_GAMEMODE" = 0 ] && grep -q '^GEO_OPS_PROBE_GAMEMODE_READY' "$WORK/ops.out"; then
      echo "op Tester" >&3
      GIVEN_GAMEMODE=1
    fi
    if [ "$GIVEN_SHIELD" = 0 ] && grep -q '^GEO_OPS_PROBE_SHIELD_READY ' "$WORK/ops.out"; then
      echo "clear Tester" >&3
      echo "give Tester minecraft:shield 1" >&3
      GIVEN_SHIELD=1
    fi
    if [ "$GIVEN_RESPAWN" = 0 ] && grep -q '^GEO_OPS_PROBE_RESPAWN_READY' "$WORK/ops.out"; then
      echo "kill Tester" >&3
      GIVEN_RESPAWN=1
    fi
    if [ "$GIVEN_ELYTRA" = 0 ] && grep -q '^GEO_OPS_PROBE_ELYTRA_READY ' "$WORK/ops.out"; then
      ELXYZ=$(read_marker_xyz GEO_OPS_PROBE_ELYTRA_READY)
      ELX=$(echo "$ELXYZ" | awk '{print $1}'); ELY=$(echo "$ELXYZ" | awk '{print $2}'); ELZ=$(echo "$ELXYZ" | awk '{print $3}')
      if [ -n "$ELX" ] && [ -n "$ELZ" ]; then
        echo "give Tester minecraft:elytra 1" >&3
        GIVEN_ELYTRA=1
      fi
    fi
    if [ "$GIVEN_ELYTRA_LAUNCH" = 0 ] && grep -q '^GEO_OPS_PROBE_ELYTRA_LAUNCH ' "$WORK/ops.out"; then
      LXYZ=$(read_marker_xyz GEO_OPS_PROBE_ELYTRA_LAUNCH)
      LX=$(echo "$LXYZ" | awk '{print $1}'); LY=$(echo "$LXYZ" | awk '{print $2}'); LZ=$(echo "$LXYZ" | awk '{print $3}')
      if [ -n "$LX" ] && [ -n "$LZ" ]; then
        # Prepare a clean 1x1 launch pad under the player (no y teleport: server/client
        # position sync for a 10-block teleport proved unreliable across 1.21.1/26.x).
        TX=$(awk -v x="$LX" 'BEGIN{xi=int(x); if(x<xi && x!=xi) xi--; printf "%d", xi}')
        TZ=$(awk -v z="$LZ" 'BEGIN{zi=int(z); if(z<zi && z!=zi) zi--; printf "%d", zi}')
        TY=$(awk -v y="$LY" 'BEGIN{yi=int(y); if(y<yi && y!=yi) yi--; printf "%d", yi}')
        echo "setblock $TX $((TY-1)) $TZ minecraft:stone" >&3
        echo "setblock $TX $TY $TZ minecraft:air" >&3
        echo "setblock $TX $((TY+1)) $TZ minecraft:air" >&3
        echo "setblock $TX $((TY+2)) $TZ minecraft:air" >&3
        echo "tp Tester $(awk -v x="$TX" 'BEGIN{printf "%.2f", x+0.5}') $TY $(awk -v z="$TZ" 'BEGIN{printf "%.2f", z+0.5}')" >&3
        echo "effect give Tester minecraft:jump_boost 5 4" >&3
        echo "execute if items entity Tester armor.chest minecraft:elytra run say DIAG_ELYTRA_CHEST_YES" >&3
        echo "execute unless items entity Tester armor.chest minecraft:elytra run say DIAG_ELYTRA_CHEST_NO" >&3
        ( sleep 1; echo "data get entity Tester Pos"; sleep 1; echo "data get entity Tester Pos" ) >&3 &
        GIVEN_ELYTRA_LAUNCH=1
      fi
    fi
    if [ "$GIVEN_BED" = 0 ] && grep -q '^GEO_OPS_PROBE_BED_READY ' "$WORK/ops.out"; then
      BDXYZ=$(read_marker_xyz GEO_OPS_PROBE_BED_READY)
      BDX=$(echo "$BDXYZ" | awk '{print $1}'); BDY=$(echo "$BDXYZ" | awk '{print $2}'); BDZ=$(echo "$BDXYZ" | awk '{print $3}')
      if [ -n "$BDX" ] && [ -n "$BDZ" ]; then
        echo "difficulty peaceful" >&3
        echo "weather clear" >&3
        echo "time set midnight" >&3
        echo "setblock $BDX $BDY $BDZ minecraft:red_bed[part=foot,facing=east]" >&3
        echo "setblock $((BDX+1)) $BDY $BDZ minecraft:red_bed[part=head,facing=east]" >&3
        echo "clear Tester" >&3
        GIVEN_BED=1
      fi
    fi
    if [ "$GIVEN_BED_RESPAWN" = 0 ] && grep -q '^GEO_OPS_PROBE_BED_RESPAWN_READY$' "$WORK/ops.out"; then
      echo "kill Tester" >&3
      GIVEN_BED_RESPAWN=1
    fi
    if [ "$GIVEN_TRIDENT" = 0 ] && grep -q '^GEO_OPS_PROBE_TRIDENT_READY ' "$WORK/ops.out"; then
      TRXYZ=$(read_marker_xyz GEO_OPS_PROBE_TRIDENT_READY)
      TRX=$(echo "$TRXYZ" | awk '{print $1}'); TRY=$(echo "$TRXYZ" | awk '{print $2}'); TRZ=$(echo "$TRXYZ" | awk '{print $3}')
      if [ -n "$TRX" ] && [ -n "$TRZ" ]; then
        echo "kill @e[type=minecraft:cow]" >&3
        echo "kill @e[type=minecraft:pig]" >&3
        echo "kill @e[type=minecraft:chicken]" >&3
        echo "kill @e[type=minecraft:horse]" >&3
        echo "kill @e[type=minecraft:item]" >&3
        echo "clear Tester" >&3
        echo "give Tester minecraft:trident 1" >&3
        GIVEN_TRIDENT=1
      fi
    fi
    if [ "$GIVEN_CROSSBOW" = 0 ] && grep -q '^GEO_OPS_PROBE_CROSSBOW_READY ' "$WORK/ops.out"; then
      CROSSXYZ=$(read_marker_xyz GEO_OPS_PROBE_CROSSBOW_READY)
      CROSSX=$(echo "$CROSSXYZ" | awk '{print $1}'); CROSSY=$(echo "$CROSSXYZ" | awk '{print $2}'); CROSSZ=$(echo "$CROSSXYZ" | awk '{print $3}')
      if [ -n "$CROSSX" ] && [ -n "$CROSSZ" ]; then
        echo "kill @e[type=minecraft:cow]" >&3
        echo "kill @e[type=minecraft:pig]" >&3
        echo "kill @e[type=minecraft:chicken]" >&3
        echo "kill @e[type=minecraft:horse]" >&3
        echo "kill @e[type=minecraft:item]" >&3
        echo "clear Tester" >&3
        echo "give Tester minecraft:crossbow 1" >&3
        echo "give Tester minecraft:arrow 5" >&3
        GIVEN_CROSSBOW=1
      fi
    fi
    if [ "$GIVEN_BREWING" = 0 ] && grep -q '^GEO_OPS_PROBE_BREWING_READY ' "$WORK/ops.out"; then
      BWXYZ=$(read_marker_xyz GEO_OPS_PROBE_BREWING_READY)
      BWX=$(echo "$BWXYZ" | awk '{print $1}'); BWY=$(echo "$BWXYZ" | awk '{print $2}'); BWZ=$(echo "$BWXYZ" | awk '{print $3}')
      if [ -n "$BWX" ] && [ -n "$BWZ" ]; then
        echo "setblock $BWX $BWY $BWZ minecraft:brewing_stand" >&3
        echo "give Tester minecraft:potion[potion_contents={potion:\"minecraft:water\"}] 3" >&3
        echo "give Tester minecraft:nether_wart 1" >&3
        echo "give Tester minecraft:sugar 1" >&3
        echo "give Tester minecraft:blaze_powder 1" >&3
        GIVEN_BREWING=1
      fi
    fi
    if [ "$GIVEN_BEACON" = 0 ] && grep -q '^GEO_OPS_PROBE_BEACON_READY ' "$WORK/ops.out"; then
      BXYZ=$(read_marker_xyz GEO_OPS_PROBE_BEACON_READY)
      BX=$(echo "$BXYZ" | awk '{print $1}'); BY=$(echo "$BXYZ" | awk '{print $2}'); BZ=$(echo "$BXYZ" | awk '{print $3}')
      if [ -n "$BX" ] && [ -n "$BZ" ]; then
        for DX in -1 0 1; do
          for DZ in -1 0 1; do
            echo "setblock $((BX+DX)) $((BY-1)) $((BZ+DZ)) minecraft:iron_block" >&3
          done
        done
        echo "setblock $BX $BY $BZ minecraft:beacon" >&3
        echo "give Tester minecraft:iron_ingot 1" >&3
        GIVEN_BEACON=1
      fi
    fi
    if [ "$GIVEN_CARTOGRAPHY" = 0 ] && grep -q '^GEO_OPS_PROBE_CARTOGRAPHY_READY ' "$WORK/ops.out"; then
      CXYZ=$(read_marker_xyz GEO_OPS_PROBE_CARTOGRAPHY_READY)
      CX=$(echo "$CXYZ" | awk '{print $1}'); CY=$(echo "$CXYZ" | awk '{print $2}'); CZ=$(echo "$CXYZ" | awk '{print $3}')
      if [ -n "$CX" ] && [ -n "$CZ" ]; then
        echo "setblock $CX $CY $CZ minecraft:cartography_table" >&3
        echo "give Tester minecraft:map 1" >&3
        echo "give Tester minecraft:paper 1" >&3
        GIVEN_CARTOGRAPHY=1
      fi
    fi
    if [ "$GIVEN_SMITHING" = 0 ] && grep -q '^GEO_OPS_PROBE_SMITHING_READY ' "$WORK/ops.out"; then
      MXYZ=$(read_marker_xyz GEO_OPS_PROBE_SMITHING_READY)
      MX=$(echo "$MXYZ" | awk '{print $1}'); MY=$(echo "$MXYZ" | awk '{print $2}'); MZ=$(echo "$MXYZ" | awk '{print $3}')
      if [ -n "$MX" ] && [ -n "$MZ" ]; then
        echo "setblock $MX $MY $MZ minecraft:smithing_table" >&3
        echo "give Tester minecraft:netherite_upgrade_smithing_template 1" >&3
        echo "give Tester minecraft:diamond_sword 1" >&3
        echo "give Tester minecraft:netherite_ingot 1" >&3
        GIVEN_SMITHING=1
      fi
    fi
    if [ "$GIVEN_LOOM" = 0 ] && grep -q '^GEO_OPS_PROBE_LOOM_READY ' "$WORK/ops.out"; then
      LXYZ=$(read_marker_xyz GEO_OPS_PROBE_LOOM_READY)
      LX=$(echo "$LXYZ" | awk '{print $1}'); LY=$(echo "$LXYZ" | awk '{print $2}'); LZ=$(echo "$LXYZ" | awk '{print $3}')
      if [ -n "$LX" ] && [ -n "$LZ" ]; then
        echo "setblock $LX $LY $LZ minecraft:loom" >&3
        echo "give Tester minecraft:white_banner 1" >&3
        echo "give Tester minecraft:white_dye 1" >&3
        echo "give Tester minecraft:flower_banner_pattern 1" >&3
        GIVEN_LOOM=1
      fi
    fi
    if [ "$GIVEN_STONECUTTER" = 0 ] && grep -q '^GEO_OPS_PROBE_STONECUTTER_READY ' "$WORK/ops.out"; then
      SXYZ=$(read_marker_xyz GEO_OPS_PROBE_STONECUTTER_READY)
      SX=$(echo "$SXYZ" | awk '{print $1}'); SY=$(echo "$SXYZ" | awk '{print $2}'); SZ=$(echo "$SXYZ" | awk '{print $3}')
      if [ -n "$SX" ] && [ -n "$SZ" ]; then
        echo "setblock $SX $SY $SZ minecraft:stonecutter" >&3
        echo "give Tester minecraft:stone 4" >&3
        GIVEN_STONECUTTER=1
      fi
    fi
    if [ "$GIVEN_GRINDSTONE" = 0 ] && grep -q '^GEO_OPS_PROBE_GRINDSTONE_READY ' "$WORK/ops.out"; then
      GXYZ=$(read_marker_xyz GEO_OPS_PROBE_GRINDSTONE_READY)
      GX=$(echo "$GXYZ" | awk '{print $1}'); GY=$(echo "$GXYZ" | awk '{print $2}'); GZ=$(echo "$GXYZ" | awk '{print $3}')
      if [ -n "$GX" ] && [ -n "$GZ" ]; then
        echo "setblock $GX $GY $GZ minecraft:grindstone" >&3
        echo "give Tester minecraft:iron_sword 2" >&3
        GIVEN_GRINDSTONE=1
      fi
    fi
    if [ "$GIVEN_MOUNT" = 0 ] && grep -q '^GEO_OPS_PROBE_MOUNT_READY ' "$WORK/ops.out"; then
      MXYZ=$(read_marker_xyz GEO_OPS_PROBE_MOUNT_READY)
      MX=$(echo "$MXYZ" | awk '{print $1}'); MY=$(echo "$MXYZ" | awk '{print $2}'); MZ=$(echo "$MXYZ" | awk '{print $3}')
      if [ -n "$MX" ] && [ -n "$MZ" ]; then
        echo "summon minecraft:horse $(awk -v x="$MX" 'BEGIN{printf "%.2f", x+1.5}') $MY $(awk -v z="$MZ" 'BEGIN{printf "%.2f", z+0.5}') {Tame:1b,Temper:100,SaddleItem:{id:\"minecraft:saddle\",count:1},PersistenceRequired:1b}" >&3
        GIVEN_MOUNT=1
      fi
    fi
    if [ "$GIVEN_VILLAGER" = 0 ] && grep -q '^GEO_OPS_PROBE_VILLAGER_READY ' "$WORK/ops.out"; then
      VXYZ=$(read_marker_xyz GEO_OPS_PROBE_VILLAGER_READY)
      VX=$(echo "$VXYZ" | awk '{print $1}'); VY=$(echo "$VXYZ" | awk '{print $2}'); VZ=$(echo "$VXYZ" | awk '{print $3}')
      if [ -n "$VX" ] && [ -n "$VZ" ]; then
        # Summon at the client-reported VILLAGER_READY coordinates: after respawn settles these
        # match the client player, while server-side player position can lag behind the respawn
        # teleport (execute at Tester then puts the villager outside the client's view).
        echo "summon minecraft:villager $(awk -v x="$VX" 'BEGIN{printf "%.2f", x+1.5}') $VY $(awk -v z="$VZ" 'BEGIN{printf "%.2f", z+0.5}') {VillagerData:{profession:\"minecraft:farmer\",level:2},PersistenceRequired:1b}" >&3
        # Control mob at the same area + server-side position/type diagnostics.
        echo "summon minecraft:sheep $(awk -v x="$VX" 'BEGIN{printf "%.2f", x+2.5}') $VY $(awk -v z="$VZ" 'BEGIN{printf "%.2f", z+0.5}') {NoAI:1b,Silent:1b,PersistenceRequired:1b}" >&3
        # Plain villager (no NBT) control: tells NBT/tracking vs villager-type-specific.
        echo "summon minecraft:villager $(awk -v x="$VX" 'BEGIN{printf "%.2f", x+0.5}') $VY $(awk -v z="$VZ" 'BEGIN{printf "%.2f", z+0.5}')" >&3
        echo "execute if entity @e[type=minecraft:villager] run say DIAG_VILLAGER_EXISTS" >&3
        echo "execute if entity @e[type=minecraft:sheep] run say DIAG_SHEEP_EXISTS" >&3
        echo "data get entity @e[type=minecraft:villager,limit=1] Pos" >&3
        echo "data get entity @e[type=minecraft:sheep,limit=1] Pos" >&3
        echo "data get entity Tester Pos" >&3
        ( sleep 2; echo "data get entity Tester Pos"; echo "execute if entity @e[type=minecraft:villager] run say DIAG_V_ALIVE_2S"; echo "data get entity @e[type=minecraft:villager,limit=1] Pos" ) >&3 &
        echo "give Tester minecraft:emerald 64" >&3
        echo "give Tester minecraft:wheat 64" >&3
        ( sleep 5; echo "execute if entity @e[type=minecraft:villager] run say DIAG_V_ALIVE_5S" ) >&3 &
        GIVEN_VILLAGER=1
      fi
    fi
    if [ "$GIVEN_BOW" = 0 ] && grep -q '^GEO_OPS_PROBE_BOW_READY ' "$WORK/ops.out"; then
      # Clear all non-player entities before shooting so a real arrow cannot hit a stray
      # cow/chicken and despawn before entities_snapshot sees it (1.21.1 flake). Breeding
      # already finished earlier; later villager/mount phases summon their own entities.
      echo "kill @e[type=minecraft:cow]" >&3
      echo "kill @e[type=minecraft:pig]" >&3
      echo "kill @e[type=minecraft:chicken]" >&3
      echo "kill @e[type=minecraft:horse]" >&3
      echo "kill @e[type=minecraft:sheep]" >&3
      echo "kill @e[type=minecraft:item]" >&3
      echo "clear Tester" >&3
      echo "give Tester minecraft:bow 1" >&3
      echo "give Tester minecraft:arrow 5" >&3
      GIVEN_BOW=1
    fi
    if [ "$GIVEN_APPLE" = 0 ] && grep -q '^GEO_OPS_PROBE_APPLE_READY ' "$WORK/ops.out"; then
      echo "kill @e[type=minecraft:slime]" >&3
      echo "clear Tester" >&3
      echo "give Tester minecraft:golden_apple 1" >&3
      GIVEN_APPLE=1
    fi
    if [ "$GIVEN_ENCHANT" = 0 ] && grep -q '^GEO_OPS_PROBE_ENCHANT_READY ' "$WORK/ops.out"; then
      EXYZ=$(read_marker_xyz GEO_OPS_PROBE_ENCHANT_READY)
      EX=$(echo "$EXYZ" | awk '{print $1}'); EY=$(echo "$EXYZ" | awk '{print $2}'); EZ=$(echo "$EXYZ" | awk '{print $3}')
      if [ -n "$EX" ] && [ -n "$EZ" ]; then
        echo "clear Tester" >&3
        echo "setblock $EX $EY $EZ minecraft:enchanting_table" >&3
        echo "give Tester minecraft:diamond_sword 1" >&3
        echo "give Tester minecraft:lapis_lazuli 8" >&3
        echo "xp add Tester 30 levels" >&3
        GIVEN_ENCHANT=1
      fi
    fi
    if [ "$GIVEN_ANVIL" = 0 ] && grep -q '^GEO_OPS_PROBE_ANVIL_READY ' "$WORK/ops.out"; then
      AXYZ=$(read_marker_xyz GEO_OPS_PROBE_ANVIL_READY)
      AX=$(echo "$AXYZ" | awk '{print $1}'); AY=$(echo "$AXYZ" | awk '{print $2}'); AZ=$(echo "$AXYZ" | awk '{print $3}')
      if [ -n "$AX" ] && [ -n "$AZ" ]; then
        echo "clear Tester" >&3
        echo "setblock $AX $AY $AZ minecraft:anvil" >&3
        echo "give Tester minecraft:diamond_sword 1" >&3
        GIVEN_ANVIL=1
      fi
    fi
    if [ "$GIVEN_CART_POWER" = 0 ] && grep -q '^GEO_OPS_PROBE_MINECART_POWER_READY ' "$WORK/ops.out"; then
      PXYZ=$(read_marker_xyz GEO_OPS_PROBE_MINECART_POWER_READY)
      PX=$(echo "$PXYZ" | awk '{print $1}'); PY=$(echo "$PXYZ" | awk '{print $2}'); PZ=$(echo "$PXYZ" | awk '{print $3}')
      if [ -n "$PX" ] && [ -n "$PZ" ]; then
        echo "tp Tester $((PX+2)) $((PY+1)) $PZ" >&3
        # Keep exactly one cart on the powered rail for the power test: the mounted cart may
        # have moved/overlap another summoned cart and block launch.
        echo "kill @e[type=minecraft:minecart]" >&3
        echo "setblock $((PX+1)) $((PY+1)) $PZ minecraft:redstone_block" >&3
        echo "summon minecraft:minecart $(awk -v x="$PX" 'BEGIN{printf "%.2f", x+0.5}') $((PY+1)) $(awk -v z="$PZ" 'BEGIN{printf "%.2f", z+0.5}')" >&3
        GIVEN_CART_POWER=1
      fi
    fi
    if [ "$GIVEN_CART_CHECK" = 0 ] && grep -q '^GEO_OPS_PROBE_MINECART_POWER_CHECK ' "$WORK/ops.out"; then
      CXYZ=$(read_marker_xyz GEO_OPS_PROBE_MINECART_POWER_CHECK)
      CX=$(echo "$CXYZ" | awk '{print $1}'); CY=$(echo "$CXYZ" | awk '{print $2}'); CZ=$(echo "$CXYZ" | awk '{print $3}')
      if [ -n "$CX" ] && [ -n "$CZ" ]; then
        echo "execute if block $CX $CY $CZ minecraft:powered_rail[powered=true] run say MC_RAIL_POWERED_TRUE" >&3
        echo "execute if block $CX $CY $CZ minecraft:powered_rail[powered=false] run say MC_RAIL_POWERED_FALSE" >&3
        echo "execute if block $CX $CY $CZ minecraft:powered_rail[shape=north_south,powered=true] run say MC_RAIL_SHAPE_NS" >&3
        echo "execute if block $CX $CY $CZ minecraft:powered_rail[shape=east_west,powered=true] run say MC_RAIL_SHAPE_EW" >&3
        echo "execute if block $CX $((CY)) $((CZ+1)) minecraft:stone run say MC_RAIL_SOUTH_STONE" >&3
        GIVEN_CART_CHECK=1
      fi
    fi
    if [ "$GIVEN_FISH" = 0 ] && grep -q '^GEO_OPS_PROBE_FISH_READY ' "$WORK/ops.out"; then
      FISHXYZ=$(read_marker_xyz GEO_OPS_PROBE_FISH_READY)
      FX=$(echo "$FISHXYZ" | awk '{print $1}'); FY=$(echo "$FISHXYZ" | awk '{print $2}'); FZ=$(echo "$FISHXYZ" | awk '{print $3}')
      if [ -n "$FX" ] && [ -n "$FZ" ]; then
        for DX in -2 -1 0 1 2; do
          for DZ in -2 -1 0 1 2; do
            echo "setblock $((FX+DX)) $FY $((FZ+DZ)) minecraft:water" >&3
            echo "setblock $((FX+DX)) $((FY-1)) $((FZ+DZ)) minecraft:water" >&3
            echo "setblock $((FX+DX)) $((FY+1)) $((FZ+DZ)) minecraft:water" >&3
          done
        done
        echo "give Tester minecraft:fishing_rod 1" >&3
        GIVEN_FISH=1
      fi
    fi
    if [ "$GIVEN_BOAT" = 0 ] && grep -q '^GEO_OPS_PROBE_BOAT_READY ' "$WORK/ops.out"; then
      WXYZ=$(read_marker_xyz GEO_OPS_PROBE_BOAT_READY)
      WX=$(echo "$WXYZ" | awk '{print $1}'); WY=$(echo "$WXYZ" | awk '{print $2}'); WZ=$(echo "$WXYZ" | awk '{print $3}')
      if [ -n "$WX" ] && [ -n "$WZ" ]; then
        echo "setblock $WX $WY $WZ minecraft:water" >&3
        echo "give Tester minecraft:oak_boat 1" >&3
        GIVEN_BOAT=1
      fi
    fi
  fi
  if ! kill -0 "$OPS_PID" 2>/dev/null; then break; fi
  sleep 0.5
done
wait "$OPS_PID"
OPS_CODE=$?
set -e
cat "$WORK/ops.out" | tee -a "$WORK/probe.out"
if [ "$OPS_CODE" != 0 ] || ! grep -q 'GEO_OPS_PROBE_OK' "$WORK/ops.out"; then
  echo "geopath ops probe failed (exit $OPS_CODE)"
  echo "--- ops.out"; cat "$WORK/ops.out" || true
  echo "--- client log tail"; tail -150 "$CLIENT_LOG" | cut -c1-300 || true
  echo "--- server log tail"; tail -60 "$SERVER_DIR/server.log" || true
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
echo "== geopath place probe passed"
