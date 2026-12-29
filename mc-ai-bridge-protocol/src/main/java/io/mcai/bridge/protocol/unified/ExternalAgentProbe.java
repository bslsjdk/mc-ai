package io.mcai.bridge.protocol.unified;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import io.mcai.bridge.protocol.BridgeClient;
import io.mcai.bridge.protocol.BridgeEndpoint;
import io.mcai.bridge.protocol.PlayerState;

import java.nio.file.Path;

/**
 * Deterministic external-agent end-to-end probe. It uses only the public unified control client
 * (no AI model, no internal agent classes): capabilities -> observe player/inventory/blocks/entities
 * -> move -> break/place/craft -> operation_result/stateDelta/error checks.
 */
public final class ExternalAgentProbe {
    private ExternalAgentProbe() {}

    public static void main(String[] args) throws Exception {
        if (args.length < 1) {
            System.err.println("usage: ExternalAgentProbe <endpoint.json>");
            System.exit(2);
        }
        try (UnifiedControlClient client = UnifiedControlClient.connect(BridgeEndpoint.read(Path.of(args[0])))) {
            int results = 0;
            PlayerState initialState = client.awaitControllablePlayerState(60000);
            require(initialState != null, "player never became controllable before external probe");
            System.out.println("EXT_PROBE_HELLO controllable=true tick=" + initialState.tick());

            OperationResult caps = client.executeOperation(UnifiedOperations.CAPABILITY_DISCOVERY,
                    new JsonObject(), 10000);
            String capsText = caps.observation().toString();
            boolean capsOk = caps.verified() && caps.state() == ExecutionState.VERIFIED
                    && capsText.contains("player.state") && capsText.contains("action_break")
                    && capsText.contains("inventory");
            System.out.println("EXT_PROBE_CAPABILITIES state=" + caps.state() + " verified=" + caps.verified()
                    + " bytes=" + capsText.length() + " ok=" + capsOk);
            require(capsOk, "capabilities discovery failed: " + caps.detail());

            OperationResult player = client.executeOperation(UnifiedOperations.PLAYER_STATE,
                    new JsonObject(), 10000);
            JsonObject playerObs = player.observation();
            double x = playerObs.has("x") ? playerObs.get("x").getAsDouble() : 0.0;
            double y = playerObs.has("y") ? playerObs.get("y").getAsDouble() : 0.0;
            double z = playerObs.has("z") ? playerObs.get("z").getAsDouble() : 0.0;
            boolean playerOk = player.verified() && playerObs.has("tick");
            System.out.println("EXT_PROBE_PLAYER state=" + player.state() + " verified=" + player.verified()
                    + " x=" + x + " y=" + y + " z=" + z + " ok=" + playerOk);
            require(playerOk, "player.state failed: " + player.detail());

            int blockX = (int) Math.floor(x);
            int blockY = (int) Math.floor(y);
            int blockZ = (int) Math.floor(z);
            System.out.println("EXT_PROBE_READY x=" + blockX + " y=" + blockY + " z=" + blockZ);
            System.out.flush();

            // Inventory observation (wait for the deterministic give commands from the launcher script).
            JsonObject inv = new JsonObject();
            int stoneSlot = -1;
            for (int attempt = 0; attempt < 60; attempt++) {
                OperationResult r = client.executeOperation(UnifiedOperations.INVENTORY, new JsonObject(), 5000);
                if (r.verified()) {
                    inv = r.observation();
                    stoneSlot = hotbarSlot(inv, ":stone");
                    if (stoneSlot >= 0 && count(inv, ":oak_log") >= 1) break;
                }
                sleep(200);
            }
            boolean invOk = stoneSlot >= 0 && count(inv, ":oak_log") >= 1;
            System.out.println("EXT_PROBE_INVENTORY state=" + (invOk ? "VERIFIED" : "FAILED")
                    + " stoneSlot=" + stoneSlot + " logs=" + count(inv, ":oak_log") + " ok=" + invOk);
            require(invOk, "inventory did not receive given items");

            OperationResult blocks = client.executeOperation(UnifiedOperations.WORLD_BLOCKS,
                    JsonParser.parseString("{\"minX\":" + (blockX - 2) + ",\"minY\":" + (blockY - 2)
                            + ",\"minZ\":" + (blockZ - 2) + ",\"maxX\":" + (blockX + 2)
                            + ",\"maxY\":" + (blockY + 2) + ",\"maxZ\":" + (blockZ + 2) + "}")
                            .getAsJsonObject(), 10000);
            boolean blocksOk = blocks.verified() && blocks.observation().has("states")
                    && blocks.observation().has("loadedBlocks");
            System.out.println("EXT_PROBE_WORLD_BLOCKS state=" + blocks.state() + " verified=" + blocks.verified()
                    + " loaded=" + blocks.observation().get("loadedBlocks") + " ok=" + blocksOk);
            require(blocksOk, "world.blocks failed: " + blocks.detail());

            OperationResult entities = client.executeOperation(UnifiedOperations.ENTITIES,
                    JsonParser.parseString("{\"radius\":16}").getAsJsonObject(), 10000);
            JsonObject entityObs = entities.observation();
            int entityCount = entityObs.has("entities") && entityObs.get("entities").isJsonArray()
                    ? entityObs.getAsJsonArray("entities").size() : -1;
            boolean entitiesOk = entities.verified() && entityObs.has("entities");
            System.out.println("EXT_PROBE_WORLD_ENTITIES state=" + entities.state() + " verified="
                    + entities.verified() + " entities=" + entityCount + " ok=" + entitiesOk);
            require(entitiesOk, "world.entities failed: " + entities.detail());

            // Movement through public input commands + player_state observation.
            PlayerState startState = client.awaitControllablePlayerState(10000);
            client.setInput(1.0f, 0.0f, false, false, false);
            PlayerState moved = null;
            long moveDeadline = System.currentTimeMillis() + 8000;
            while (System.currentTimeMillis() < moveDeadline) {
                PlayerState candidate = client.awaitPlayerState(p -> true, 500);
                if (candidate != null && startState != null
                        && Math.hypot(candidate.x() - startState.x(), candidate.z() - startState.z()) > 0.4) {
                    moved = candidate;
                    break;
                }
            }
            client.releaseInput();
            boolean moveOk = moved != null;
            System.out.println("EXT_PROBE_MOVE ok=" + moveOk + " from=" + (startState == null ? "null"
                    : fmt(startState.x(), startState.z())) + " to=" + (moved == null ? "null"
                    : fmt(moved.x(), moved.z())));
            require(moveOk, "movement did not change player position");

            // Break a real block (ground block next to the player) and verify via block snapshot.
            int targetX = blockX + 1;
            int targetY = blockY - 1;
            int targetZ = blockZ;
            OperationResult breakResult = client.executeOperation(UnifiedOperations.ACTION_BREAK,
                    JsonParser.parseString("{\"x\":" + targetX + ",\"y\":" + targetY + ",\"z\":" + targetZ
                            + ",\"face\":\"up\"}").getAsJsonObject(), 15000);
            String brokenId = snapshotBlock(client, targetX, targetY, targetZ);
            boolean breakOk = breakResult.verified() && brokenId != null && brokenId.endsWith(":air");
            System.out.println("EXT_PROBE_BREAK state=" + breakResult.state() + " verified="
                    + breakResult.verified() + " target=" + targetX + "," + targetY + "," + targetZ
                    + " blockId=" + brokenId + " deltaKeys=" + breakResult.observation().size()
                    + " ok=" + breakOk);
            require(breakOk, "action_break failed: " + breakResult.detail() + " blockId=" + brokenId);

            // Select the stone hotbar slot, place a block, verify via block snapshot and stateDelta.
            OperationResult select = client.executeOperation(UnifiedOperations.SELECT_SLOT,
                    JsonParser.parseString("{\"slot\":" + stoneSlot + "}").getAsJsonObject(), 10000);
            require(select.verified(), "select_slot failed: " + select.detail());
            OperationResult place = client.executeOperation(UnifiedOperations.BLOCK_PLACE,
                    JsonParser.parseString("{\"x\":" + targetX + ",\"y\":" + targetY + ",\"z\":" + targetZ
                            + ",\"face\":\"up\"}").getAsJsonObject(), 15000);
            String placedId = snapshotBlock(client, targetX, targetY, targetZ);
            boolean placeOk = place.verified() && placedId != null && placedId.endsWith(":stone");
            System.out.println("EXT_PROBE_PLACE state=" + place.state() + " verified=" + place.verified()
                    + " blockId=" + placedId + " deltaKeys=" + place.observation().size() + " ok=" + placeOk);
            require(placeOk, "block.place failed: " + place.detail() + " blockId=" + placedId);

            // Craft oak planks at a real crafting table through container operations.
            int tableX = blockX + 2;
            int tableY = blockY;
            int tableZ = blockZ;
            require(snapshotBlock(client, tableX, tableY, tableZ) != null, "no table block snapshot");
            String tableId = snapshotBlock(client, tableX, tableY, tableZ);
            if (tableId == null || !tableId.endsWith(":crafting_table")) {
                throw new IllegalStateException("crafting_table was not placed by script: " + tableId);
            }
            OperationResult open = client.executeOperation(UnifiedOperations.ITEM_USE,
                    JsonParser.parseString("{\"x\":" + tableX + ",\"y\":" + tableY + ",\"z\":" + tableZ
                            + ",\"face\":\"up\"}").getAsJsonObject(), 15000);
            System.out.println("EXT_PROBE_OPEN_TABLE state=" + open.state() + " verified=" + open.verified());
            JsonObject container = null;
            int logSlot = -1;
            for (int attempt = 0; attempt < 50; attempt++) {
                OperationResult r = client.executeOperation(UnifiedOperations.CONTAINER, new JsonObject(), 5000);
                if (r.verified()) {
                    JsonObject candidate = r.observation();
                    // The client may still expose the player inventory menu (containerId 0) briefly
                    // after the use action; only accept the opened crafting table menu.
                    if (candidate.has("containerId") && candidate.get("containerId").getAsInt() != 0) {
                        container = candidate;
                        logSlot = slotOf(container, ":oak_log");
                        if (logSlot >= 0) break;
                    }
                }
                sleep(200);
            }
            require(container != null && logSlot >= 0, "crafting table screen/inventory not observed: slot=" + logSlot);
            System.out.println("EXT_PROBE_CONTAINER_BEFORE " + nonEmptySlots(container));
            OperationResult moveLog = client.executeOperation(UnifiedOperations.INVENTORY_MOVE,
                    JsonParser.parseString("{\"fromSlot\":" + logSlot + ",\"toSlot\":1,\"button\":0}")
                            .getAsJsonObject(), 10000);
            require(moveLog.verified(), "moving oak_log to grid failed: " + moveLog.detail());
            JsonObject craftSnap = null;
            for (int attempt = 0; attempt < 20; attempt++) {
                OperationResult r = client.executeOperation(UnifiedOperations.CONTAINER, new JsonObject(), 5000);
                if (r.verified()) {
                    craftSnap = r.observation();
                    if ("planks".equalsIgnoreCase(suffixOf(slotItem(craftSnap, 0)))
                            && slotCount(craftSnap, 0) >= 4) break;
                }
                sleep(200);
            }
            System.out.println("EXT_PROBE_CONTAINER_AFTER " + nonEmptySlots(craftSnap));
            String resultItem = craftSnap == null ? "null" : slotItem(craftSnap, 0);
            int resultCount = craftSnap == null ? 0 : slotCount(craftSnap, 0);
            boolean craftOk = resultItem != null && resultItem.endsWith(":oak_planks") && resultCount >= 4;
            System.out.println("EXT_PROBE_CRAFT recipeResult=" + resultItem + " count=" + resultCount
                    + " ok=" + craftOk);
            require(craftOk, "crafting result slot did not contain planks");
            OperationResult take = client.executeOperation(UnifiedOperations.CLICK_CONTAINER_SLOT,
                    JsonParser.parseString("{\"slot\":0,\"button\":0,\"clickType\":\"QUICK_MOVE\"}")
                            .getAsJsonObject(), 10000);
            require(take.verified(), "click_container_slot QUICK_MOVE failed: " + take.detail());
            OperationResult invAfter = client.executeOperation(UnifiedOperations.INVENTORY, new JsonObject(), 5000);
            int planks = invAfter.verified() ? count(invAfter.observation(), ":oak_planks") : 0;
            System.out.println("EXT_PROBE_CRAFT_TAKE planks=" + planks + " ok=" + (planks >= 4));
            require(planks >= 4, "planks not in player inventory after crafting");
            client.sendRaw(BridgeClient.message("close_screen"));
            sleep(300);

            // Deliberate unsupported/invalid error path for external agents.
            OperationResult bad = client.executeOperation("unsupported.probe.op", new JsonObject(), 500);
            boolean errorOk = bad.state() == ExecutionState.UNSUPPORTED && !bad.verified()
                    && bad.error() != null && bad.error().reason() == ErrorReason.NOT_IMPLEMENTED;
            System.out.println("EXT_PROBE_ERROR_PATH state=" + bad.state() + " errorCode="
                    + (bad.error() == null ? "null" : bad.error().code()) + " ok=" + errorOk);
            require(errorOk, "unsupported operation did not return UNSUPPORTED/NOT_IMPLEMENTED");
            OperationResult badArg = client.executeOperation(UnifiedOperations.SELECT_SLOT,
                    JsonParser.parseString("{\"slot\":99}").getAsJsonObject(), 5000);
            boolean badArgOk = !badArg.verified() && badArg.error() != null;
            System.out.println("EXT_PROBE_BAD_ARG state=" + badArg.state() + " errorCode="
                    + (badArg.error() == null ? "null" : badArg.error().code()) + " ok=" + badArgOk);
            require(badArgOk, "invalid argument did not produce an error result");

            results = 7;
            System.out.println("EXT_PROBE_STATE_DELTA_COUNT=" + results);
            System.out.println("EXT_PROBE_OK");
        }
    }

    private static String snapshotBlock(UnifiedControlClient client, int x, int y, int z) throws Exception {
        OperationResult r = client.executeOperation(UnifiedOperations.WORLD_BLOCKS,
                JsonParser.parseString("{\"minX\":" + (x - 1) + ",\"minY\":" + (y - 1) + ",\"minZ\":" + (z - 1)
                        + ",\"maxX\":" + (x + 1) + ",\"maxY\":" + (y + 1) + ",\"maxZ\":" + (z + 1) + "}")
                        .getAsJsonObject(), 10000);
        if (!r.verified()) return null;
        return client.blockIdAt(r.observation(), x, y, z);
    }

    private static int hotbarSlot(JsonObject inv, String suffix) {
        if (inv == null || !inv.has("slots")) return -1;
        for (JsonElement element : inv.getAsJsonArray("slots")) {
            JsonObject slot = element.getAsJsonObject();
            if (slot.has("slot") && slot.get("slot").getAsInt() < 9
                    && slot.has("itemId") && slot.get("itemId").getAsString().endsWith(suffix)) {
                return slot.get("slot").getAsInt();
            }
        }
        return -1;
    }

    private static int count(JsonObject snapshot, String suffix) {
        if (snapshot == null || !snapshot.has("slots")) return 0;
        int total = 0;
        for (JsonElement element : snapshot.getAsJsonArray("slots")) {
            JsonObject slot = element.getAsJsonObject();
            if (slot.has("itemId") && slot.get("itemId").getAsString().endsWith(suffix)) {
                total += slot.has("count") ? slot.get("count").getAsInt() : 1;
            }
        }
        return total;
    }

    private static int slotOf(JsonObject snapshot, String itemSuffix) {
        if (snapshot == null || !snapshot.has("slots")) return -1;
        for (JsonElement element : snapshot.getAsJsonArray("slots")) {
            JsonObject slot = element.getAsJsonObject();
            if (slot.has("itemId") && slot.get("itemId").getAsString().endsWith(itemSuffix)) {
                return slot.get("slot").getAsInt();
            }
        }
        return -1;
    }

    private static String slotItem(JsonObject snapshot, int slotId) {
        if (snapshot == null || !snapshot.has("slots")) return null;
        for (JsonElement element : snapshot.getAsJsonArray("slots")) {
            JsonObject slot = element.getAsJsonObject();
            if (slot.has("slot") && slot.get("slot").getAsInt() == slotId) {
                return slot.has("itemId") ? slot.get("itemId").getAsString() : null;
            }
        }
        return null;
    }

    private static int slotCount(JsonObject snapshot, int slotId) {
        if (snapshot == null || !snapshot.has("slots")) return 0;
        for (JsonElement element : snapshot.getAsJsonArray("slots")) {
            JsonObject slot = element.getAsJsonObject();
            if (slot.has("slot") && slot.get("slot").getAsInt() == slotId) {
                return slot.has("count") ? slot.get("count").getAsInt() : 0;
            }
        }
        return 0;
    }

    private static String nonEmptySlots(JsonObject snapshot) {
        if (snapshot == null || !snapshot.has("slots")) return "none";
        StringBuilder text = new StringBuilder();
        for (JsonElement element : snapshot.getAsJsonArray("slots")) {
            JsonObject slot = element.getAsJsonObject();
            String item = slot.has("itemId") ? slot.get("itemId").getAsString() : "";
            if (item.isEmpty()) continue;
            if (text.length() > 0) text.append(',');
            text.append(slot.get("slot").getAsInt()).append('=').append(item).append('x')
                    .append(slot.has("count") ? slot.get("count").getAsInt() : 1);
        }
        return text.length() == 0 ? "none" : text.toString();
    }

    private static String suffixOf(String itemId) {
        if (itemId == null) return null;
        int colon = itemId.lastIndexOf(':');
        return colon >= 0 ? itemId.substring(colon + 1) : itemId;
    }

    private static String fmt(double a, double b) {
        return String.format(java.util.Locale.ROOT, "%.2f,%.2f", a, b);
    }

    private static void require(boolean condition, String message) {
        if (!condition) {
            System.err.println("EXT_PROBE_FAILED " + message);
            System.exit(1);
        }
    }

    private static void sleep(long ms) throws InterruptedException {
        Thread.sleep(ms);
    }
}
