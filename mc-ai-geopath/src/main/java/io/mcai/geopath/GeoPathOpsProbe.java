package io.mcai.geopath;

import com.google.gson.JsonObject;
import io.mcai.bridge.protocol.BridgeClient;
import io.mcai.bridge.protocol.BridgeEndpoint;
import io.mcai.bridge.protocol.PlayerState;

import java.nio.file.Files;
import java.nio.file.Path;
import java.util.HashMap;
import java.util.Locale;
import java.util.Map;

/**
 * Real-client probe for the first batch of player operations beyond navigation:
 * block place/break, hotbar slot selection, item drop, and malformed-command recovery.
 * The dedicated server supplies the stone through its console after GEO_OPS_PROBE_READY;
 * every success is verified from the real client state (block_delta + blocks snapshot +
 * inventory snapshot), never from an API return value alone.
 */
public final class GeoPathOpsProbe {
    private GeoPathOpsProbe() {
    }

    public static void main(String[] args) {
        try {
            int code = run(args);
            if (code != 0) System.exit(code);
        } catch (Exception e) {
            System.err.println("GEO_OPS_PROBE_ERROR " + e);
            System.exit(2);
        }
    }

    static int run(String[] args) throws Exception {
        if (args.length < 1) throw new IllegalArgumentException("usage: GeoPathOpsProbe <endpoint.json> [timeoutSeconds]");
        Path endpointFile = Path.of(args[0]);
        long budgetMs = (args.length > 1 ? Long.parseLong(args[1]) : 90) * 1000L;
        long endpointDeadline = System.currentTimeMillis() + budgetMs;
        while (!Files.isRegularFile(endpointFile)) {
            if (System.currentTimeMillis() > endpointDeadline) throw new java.io.IOException("endpoint file not found");
            Thread.sleep(200);
        }
        BridgeEndpoint endpoint = BridgeEndpoint.read(endpointFile);
        BridgeWorldStateSource source = new BridgeWorldStateSource();
        try (BridgeClient client = BridgeClient.connect(endpoint)) {
            System.out.println("GEO_OPS_PROBE_HELLO " + client.hello());
            PlayerState start = waitForStart(client, source, System.currentTimeMillis() + budgetMs);
            if (start == null) {
                System.err.println("GEO_OPS_PROBE_FAILED player never became controllable");
                return 1;
            }
            int bx = (int) Math.floor(start.x());
            int by = (int) Math.floor(start.y());
            int bz = (int) Math.floor(start.z());
            System.out.println("GEO_OPS_PROBE_READY x=" + start.x() + " y=" + start.y() + " z=" + start.z()
                    + " block=" + bx + "," + by + "," + bz);

            long deadline = System.currentTimeMillis() + budgetMs;
            // The place probe leaves at most 15 stone; require the script's fresh 16-stone
            // grant (>20 total) to have actually arrived before taking any count baseline.
            Map<String, Integer> inv = awaitItem(client, source, "minecraft:stone", 20, deadline);
            if (inv == null) {
                System.err.println("GEO_OPS_PROBE_FAILED stone was not supplied by the server");
                return 1;
            }
            System.out.println("GEO_OPS_PROBE_INV_START " + inv);

            if (!requestBlocks(client, source, "ops-init", bx - 5, by - 2, bz - 5, bx + 5, by + 2, bz + 5, deadline)) {
                System.err.println("GEO_OPS_PROBE_FAILED no initial blocks_snapshot");
                return 1;
            }
            int tx = bx + 2, ty = by - 1, tz = bz;
            int[] spot = chooseSpot(source, bx, by, bz);
            if (spot != null) {
                tx = spot[0];
                ty = by - 1;
                tz = spot[1];
            }
            int px = tx, py = by, pz = tz;
            System.out.println("GEO_OPS_PROBE_TARGET ground=" + tx + "," + ty + "," + tz
                    + " place=" + px + "," + py + "," + pz);

            // 1) block place: action_use on the ground block's UP face.
            float yaw = (float) Math.toDegrees(Math.atan2(-((tx + 0.5) - start.x()), (tz + 0.5) - start.z()));
            client.send(BridgeClient.setLook(yaw, 35f));
            drainTicks(client, source, 3, deadline);
            Map<String, Integer> beforePlace = requestInventory(client, source, "ops-place-before", deadline);
            JsonObject use = BridgeClient.message("action_use");
            use.addProperty("hand", "main");
            use.addProperty("x", tx);
            use.addProperty("y", ty);
            use.addProperty("z", tz);
            use.addProperty("face", "up");
            use.addProperty("u", 0.5);
            use.addProperty("v", 0.5);
            client.send(use);
            Integer placedState = awaitBlockChange(client, source, px, py, pz, null, 12000L);
            if (placedState == null) {
                System.err.println("GEO_OPS_PROBE_FAILED no block_delta at place target");
                return 1;
            }
            if (!requestBlocks(client, source, "ops-place", px - 2, py - 2, pz - 2, px + 2, py + 2, pz + 2, deadline)) {
                System.err.println("GEO_OPS_PROBE_FAILED no place verify snapshot");
                return 1;
            }
            String placedId = source.blockIdAt(px, py, pz);
            Map<String, Integer> afterPlace = requestInventory(client, source, "ops-place-inv", deadline);
            boolean placeOk = "minecraft:stone".equals(placedId)
                    && count(afterPlace, "minecraft:stone") == count(beforePlace, "minecraft:stone") - 1;
            System.out.println("GEO_OPS_PROBE_PLACE block=" + placedId + " state=" + placedState
                    + " stoneBefore=" + count(beforePlace, "minecraft:stone")
                    + " stoneAfter=" + count(afterPlace, "minecraft:stone") + " ok=" + placeOk);
            if (!placeOk) {
                System.err.println("GEO_OPS_PROBE_FAILED place verification failed");
                return 1;
            }

            // 2) hotbar selection: inventory.selected field writeback.
            send(client, "select_slot", "slot", 1);
            drainTicks(client, source, 4, deadline);
            JsonObject selected1 = requestInventoryMessage(client, source, "ops-slot1", deadline);
            int sel1 = selected1 != null && selected1.has("selectedSlot") ? selected1.get("selectedSlot").getAsInt() : -1;
            send(client, "select_slot", "slot", 0);
            drainTicks(client, source, 4, deadline);
            JsonObject selected0 = requestInventoryMessage(client, source, "ops-slot0", deadline);
            int sel0 = selected0 != null && selected0.has("selectedSlot") ? selected0.get("selectedSlot").getAsInt() : -1;
            boolean selectOk = sel1 == 1 && sel0 == 0;
            System.out.println("GEO_OPS_PROBE_SELECT slot1=" + sel1 + " slot0=" + sel0 + " ok=" + selectOk);
            if (!selectOk) {
                System.err.println("GEO_OPS_PROBE_FAILED hotbar selection did not change selectedSlot");
                return 1;
            }

            // 3) block break: action_break (startDestroyBlock/continueDestroyBlock) then verify air.
            JsonObject brk = BridgeClient.message("action_break");
            brk.addProperty("x", px);
            brk.addProperty("y", py);
            brk.addProperty("z", pz);
            brk.addProperty("face", "up");
            client.send(brk);
            Integer brokenState = awaitBlockChange(client, source, px, py, pz, placedState, 15000L);
            if (brokenState == null) {
                System.err.println("GEO_OPS_PROBE_FAILED no block_delta after action_break");
                return 1;
            }
            if (!requestBlocks(client, source, "ops-break", px - 2, py - 2, pz - 2, px + 2, py + 2, pz + 2, deadline)) {
                System.err.println("GEO_OPS_PROBE_FAILED no break verify snapshot");
                return 1;
            }
            String brokenId = source.blockIdAt(px, py, pz);
            boolean breakOk = brokenId != null && !"minecraft:stone".equals(brokenId);
            System.out.println("GEO_OPS_PROBE_BREAK block=" + brokenId + " state=" + brokenState
                    + " beforeState=" + placedState + " ok=" + breakOk);
            if (!breakOk) {
                System.err.println("GEO_OPS_PROBE_FAILED break verification failed");
                return 1;
            }

            // 4) item drop: LocalPlayer.drop(false), verify inventory count decreases by one.
            send(client, "select_slot", "slot", 0);
            drainTicks(client, source, 3, deadline);
            Map<String, Integer> beforeDrop = requestInventory(client, source, "ops-drop-before", deadline);
            int beforeCount = count(beforeDrop, "minecraft:stone");
            JsonObject drop = BridgeClient.message("action_drop");
            drop.addProperty("fullStack", false);
            client.send(drop);
            drainTicks(client, source, 20, deadline);
            Map<String, Integer> afterDrop = requestInventory(client, source, "ops-drop-after", deadline);
            int afterCount = count(afterDrop, "minecraft:stone");
            boolean dropOk = beforeCount >= 1 && afterCount == beforeCount - 1;
            System.out.println("GEO_OPS_PROBE_DROP stoneBefore=" + beforeCount + " stoneAfter=" + afterCount
                    + " ok=" + dropOk);
            if (!dropOk) {
                System.err.println("GEO_OPS_PROBE_FAILED drop did not decrement the inventory");
                return 1;
            }

            // 5) malformed commands / already-air break must not kill the agent; normal commands still work.
            JsonObject again = BridgeClient.message("action_break");
            again.addProperty("x", px);
            again.addProperty("y", py);
            again.addProperty("z", pz);
            again.addProperty("face", "up");
            client.send(again);
            send(client, "select_slot", "slot", 99);
            drainTicks(client, source, 6, deadline);
            JsonObject selectedAfterBad = requestInventoryMessage(client, source, "ops-bad-recover", deadline);
            int selAfterBad = selectedAfterBad != null && selectedAfterBad.has("selectedSlot")
                    ? selectedAfterBad.get("selectedSlot").getAsInt() : -1;
            Map<String, Integer> invAfterBad = inventoryCounts(selectedAfterBad);
            boolean recoveryOk = selAfterBad == 0 && invAfterBad != null;
            System.out.println("GEO_OPS_PROBE_RECOVERY selectedSlot=" + selAfterBad
                    + " invReadable=" + (invAfterBad != null) + " ok=" + recoveryOk);
            if (!recoveryOk) {
                System.err.println("GEO_OPS_PROBE_FAILED agent did not recover after malformed commands");
                return 1;
            }
            System.out.println("GEO_OPS_PROBE_OK");
            return 0;
        }
    }

    private static int[] chooseSpot(BridgeWorldStateSource source, int bx, int by, int bz) {
        int[][] candidates = {{bx + 2, bz}, {bx - 2, bz}, {bx, bz + 2}, {bx, bz - 2},
                {bx + 3, bz}, {bx - 3, bz}, {bx, bz + 3}, {bx, bz - 3}};
        for (int[] c : candidates) {
            String target = source.blockIdAt(c[0], by, c[1]);
            String floor = source.blockIdAt(c[0], by - 1, c[1]);
            if ((target == null || "minecraft:air".equals(target))
                    && floor != null && !"minecraft:air".equals(floor)) {
                return c;
            }
        }
        return null;
    }

    private static void send(BridgeClient client, String type, String key, int value) throws Exception {
        JsonObject message = BridgeClient.message(type);
        message.addProperty(key, value);
        client.send(message);
    }

    private static int count(Map<String, Integer> counts, String itemId) {
        return counts == null ? 0 : counts.getOrDefault(itemId, 0);
    }

    private static Map<String, Integer> awaitItem(BridgeClient client, BridgeWorldStateSource source,
                                                   String itemId, int minCount, long deadline) throws Exception {
        long limit = Math.min(deadline, System.currentTimeMillis() + 20000L);
        while (System.currentTimeMillis() < limit) {
            Map<String, Integer> counts = requestInventory(client, source, "ops-wait-item", limit);
            if (count(counts, itemId) >= minCount) {
                return counts;
            }
            drainTicks(client, source, 10, limit);
        }
        return null;
    }

    private static Map<String, Integer> requestInventory(BridgeClient client, BridgeWorldStateSource source,
                                                         String id, long deadline) throws Exception {
        JsonObject message = requestInventoryMessage(client, source, id, deadline);
        return inventoryCounts(message);
    }

    private static Map<String, Integer> inventoryCounts(JsonObject message) {
        if (message == null) return null;
        Map<String, Integer> counts = new HashMap<>();
        for (var element : message.getAsJsonArray("slots")) {
            JsonObject slot = element.getAsJsonObject();
            counts.merge(slot.get("itemId").getAsString(), slot.get("count").getAsInt(), Integer::sum);
        }
        return counts;
    }

    private static JsonObject requestInventoryMessage(BridgeClient client, BridgeWorldStateSource source,
                                                      String id, long deadline) throws Exception {
        JsonObject request = BridgeClient.message("request_inventory");
        request.addProperty("requestId", id);
        client.send(request);
        long limit = Math.min(deadline, System.currentTimeMillis() + 10000L);
        while (System.currentTimeMillis() < limit) {
            JsonObject message = client.read();
            if (message == null) throw new java.io.IOException("bridge closed while waiting for inventory");
            source.apply(message);
            if ("inventory_snapshot".equals(message.get("type").getAsString())
                    && id.equals(message.get("requestId").getAsString())) {
                return message;
            }
        }
        return null;
    }

    private static boolean requestBlocks(BridgeClient client, BridgeWorldStateSource source, String id,
                                         int minX, int minY, int minZ, int maxX, int maxY, int maxZ,
                                         long deadline) throws Exception {
        JsonObject request = BridgeClient.message("request_blocks");
        request.addProperty("requestId", id);
        request.addProperty("minX", minX);
        request.addProperty("minY", minY);
        request.addProperty("minZ", minZ);
        request.addProperty("maxX", maxX);
        request.addProperty("maxY", maxY);
        request.addProperty("maxZ", maxZ);
        client.send(request);
        long limit = Math.min(deadline, System.currentTimeMillis() + 15000L);
        while (System.currentTimeMillis() < limit) {
            JsonObject message = client.read();
            if (message == null) throw new java.io.IOException("bridge closed while waiting for blocks");
            source.apply(message);
            if ("blocks_snapshot".equals(message.get("type").getAsString())
                    && id.equals(message.get("requestId").getAsString())) {
                return true;
            }
        }
        return false;
    }

    private static Integer awaitBlockChange(BridgeClient client, BridgeWorldStateSource source,
                                            int x, int y, int z, Integer previous, long timeoutMs) throws Exception {
        long limit = System.currentTimeMillis() + timeoutMs;
        while (System.currentTimeMillis() < limit) {
            JsonObject message = client.read();
            if (message == null) throw new java.io.IOException("bridge closed while waiting for block_delta");
            source.apply(message);
            if ("block_delta".equals(message.get("type").getAsString())) {
                var pos = message.getAsJsonArray("pos");
                int mx = pos.get(0).getAsInt(), my = pos.get(1).getAsInt(), mz = pos.get(2).getAsInt();
                if (mx == x && my == y && mz == z) {
                    int stateId = message.get("stateId").getAsInt();
                    if (previous == null || stateId != previous) {
                        return stateId;
                    }
                }
                continue;
            }
            if ("player_state".equals(message.get("type").getAsString())) {
                PlayerState state = PlayerState.from(message);
                if (!state.onGround() && state.tick() > 0) {
                    // keep waiting; break progress advances on the client tick
                }
            }
        }
        return null;
    }

    private static void drainTicks(BridgeClient client, BridgeWorldStateSource source, int ticks, long deadline)
            throws Exception {
        int seen = 0;
        long limit = Math.min(deadline, System.currentTimeMillis() + 5000L);
        while (seen < ticks && System.currentTimeMillis() < limit) {
            JsonObject message = client.read();
            if (message == null) throw new java.io.IOException("bridge closed while draining ticks");
            source.apply(message);
            if ("player_state".equals(message.get("type").getAsString())) {
                seen++;
            }
        }
    }

    private static PlayerState waitForStart(BridgeClient client, BridgeWorldStateSource source,
                                            long deadline) throws Exception {
        PlayerState start = null;
        int eligible = 0;
        while (System.currentTimeMillis() < deadline) {
            JsonObject message;
            try {
                message = client.read();
            } catch (java.net.SocketTimeoutException timeout) {
                continue;
            }
            if (message == null) throw new java.io.IOException("bridge closed");
            source.apply(message);
            if ("player_state".equals(message.get("type").getAsString())) {
                PlayerState state = PlayerState.from(message);
                if (state.onGround() && state.controllable()) {
                    eligible++;
                    if (eligible >= 10) {
                        start = state;
                        break;
                    }
                } else {
                    eligible = 0;
                }
            }
        }
        return start;
    }
}
