package io.mcai.geopath;

import com.google.gson.JsonArray;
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
            // 6) item use: hold use on a milk bucket (drinkable without hunger/components) for 80 client ticks.
            System.out.println("GEO_OPS_PROBE_USE_READY x=" + start.x() + " y=" + start.y() + " z=" + start.z());
            Map<String, Integer> beforeUseInv = awaitItem(client, source, "minecraft:milk_bucket", 2, deadline);
            if (beforeUseInv == null) {
                System.err.println("GEO_OPS_PROBE_FAILED milk bucket was not supplied by the server");
                return 1;
            }
            JsonObject invUse = requestInventoryMessage(client, source, "ops-use-inv", deadline);
            int breadHotbarSlot = findHotbarSlot(invUse, "minecraft:milk_bucket");
            if (breadHotbarSlot < 0) {
                System.err.println("GEO_OPS_PROBE_FAILED milk bucket is not in the hotbar");
                return 1;
            }
            send(client, "select_slot", "slot", breadHotbarSlot);
            drainTicks(client, source, 4, deadline);
            int breadBefore = count(beforeUseInv, "minecraft:milk_bucket");
            JsonObject hold = BridgeClient.message("action_use_hold");
            hold.addProperty("ticks", 80);
            hold.addProperty("hand", "main");
            client.send(hold);
            drainTicks(client, source, 95, deadline);
            Map<String, Integer> afterUse = requestInventory(client, source, "ops-use-after", deadline);
            int breadAfter = count(afterUse, "minecraft:milk_bucket");
            boolean useOk = breadAfter < breadBefore;
            System.out.println("GEO_OPS_PROBE_USE milkBefore=" + breadBefore + " milkAfter=" + breadAfter
                    + " hotbarSlot=" + breadHotbarSlot + " ok=" + useOk);
            if (!useOk) {
                System.err.println("GEO_OPS_PROBE_FAILED held item use did not consume milk bucket");
                return 1;
            }

            // 7) item pickup: server summons a dropped dirt item at the player's feet.
            System.out.println("GEO_OPS_PROBE_PICKUP_READY x=" + start.x() + " y=" + start.y() + " z=" + start.z());
            Map<String, Integer> picked = awaitItem(client, source, "minecraft:dirt", 2, deadline);
            boolean pickupOk = picked != null;
            System.out.println("GEO_OPS_PROBE_PICKUP dirt=" + count(picked, "minecraft:dirt")
                    + " ok=" + pickupOk);
            if (!pickupOk) {
                System.err.println("GEO_OPS_PROBE_FAILED dropped item was not picked up");
                return 1;
            }

            // 8) equipment move + entity non-attack interaction (cow + bucket -> milk).
            System.out.println("GEO_OPS_PROBE_EQUIP_READY x=" + start.x() + " y=" + start.y() + " z=" + start.z());
            long equipDeadline = System.currentTimeMillis() + 15000L;
            JsonObject invEquip = null;
            while (System.currentTimeMillis() < equipDeadline) {
                invEquip = requestInventoryMessage(client, source, "ops-equip-wait", equipDeadline);
                if (invEquip != null && count(inventoryCounts(invEquip), "minecraft:diamond_chestplate") >= 1
                        && count(inventoryCounts(invEquip), "minecraft:bucket") >= 1) {
                    break;
                }
                drainTicks(client, source, 10, equipDeadline);
            }
            if (invEquip == null || count(inventoryCounts(invEquip), "minecraft:diamond_chestplate") < 1
                    || count(inventoryCounts(invEquip), "minecraft:bucket") < 1) {
                System.err.println("GEO_OPS_PROBE_FAILED chestplate/bucket were not supplied");
                return 1;
            }
            // The container snapshot is only populated while a screen is open (closed => open=false,
            // size=0, slots=[]). Open the inventory screen first, wait for open=true + the chestplate slot,
            // then do the real container move_item click; close the screen afterwards.
            client.send(BridgeClient.message("open_inventory"));
            drainTicks(client, source, 8, deadline);
            JsonObject containerBefore = null;
            int chestSlot = -1;
            long equipOpenDeadline = Math.min(deadline, System.currentTimeMillis() + 6000L);
            while (System.currentTimeMillis() < equipOpenDeadline) {
                containerBefore = requestContainer(client, source, "ops-eq-before", equipOpenDeadline);
                if (containerBefore != null && containerBefore.has("open")
                        && containerBefore.get("open").getAsBoolean()) {
                    chestSlot = findContainerSlot(containerBefore, "minecraft:diamond_chestplate");
                    if (chestSlot >= 0 && chestSlot != 6) break;
                }
                drainTicks(client, source, 4, equipOpenDeadline);
            }
            if (containerBefore == null || !containerBefore.has("open")
                    || !containerBefore.get("open").getAsBoolean()
                    || chestSlot < 0 || chestSlot == 6) {
                System.err.println("GEO_OPS_PROBE_FAILED chestplate slot not found: " + chestSlot
                        + " containerOpen=" + (containerBefore != null && containerBefore.has("open")
                        ? containerBefore.get("open").getAsBoolean() : null)
                        + " size=" + (containerBefore != null && containerBefore.has("size")
                        ? containerBefore.get("size").getAsInt() : -1));
                return 1;
            }
            JsonObject move = BridgeClient.message("move_item");
            move.addProperty("fromSlot", chestSlot);
            move.addProperty("toSlot", 6);
            move.addProperty("button", 0);
            client.send(move);
            drainTicks(client, source, 12, deadline);
            JsonObject containerAfter = requestContainer(client, source, "ops-eq-after", deadline);
            String armorItem = containerSlotItem(containerAfter, 6);
            String sourceAfter = containerSlotItem(containerAfter, chestSlot);
            boolean equipOk = "minecraft:diamond_chestplate".equals(armorItem) && sourceAfter == null;
            System.out.println("GEO_OPS_PROBE_EQUIP fromSlot=" + chestSlot + " toSlot=6 armorItem=" + armorItem
                    + " sourceAfter=" + sourceAfter + " ok=" + equipOk);
            client.send(BridgeClient.message("close_screen"));
            drainTicks(client, source, 8, deadline);
            if (!equipOk) {
                System.err.println("GEO_OPS_PROBE_FAILED equipment move verification failed");
                return 1;
            }

            long cowDeadline = System.currentTimeMillis() + 15000L;
            long cowId = -1;
            while (System.currentTimeMillis() < cowDeadline && cowId < 0) {
                JsonObject entities = requestEntities(client, source, "ops-cow", 8, cowDeadline);
                if (entities != null) {
                    StringBuilder types = new StringBuilder();
                    for (var element : entities.getAsJsonArray("entities")) {
                        JsonObject entity = element.getAsJsonObject();
                        types.append(entity.get("type").getAsString()).append('@')
                                .append(String.format(Locale.ROOT, "%.2f,%.2f", entity.get("x").getAsDouble(),
                                        entity.get("z").getAsDouble())).append(' ');
                    }
                    System.out.println("GEO_OPS_PROBE_ENTITIES " + types);
                    cowId = findEntity(entities, "minecraft:cow");
                }
                if (cowId < 0) drainTicks(client, source, 10, cowDeadline);
            }
            if (cowId < 0) {
                System.err.println("GEO_OPS_PROBE_FAILED cow was not observed");
                return 1;
            }
            JsonObject invBeforeInteract = requestInventoryMessage(client, source, "ops-int-before", deadline);
            int bucketSlot = findHotbarSlot(invBeforeInteract, "minecraft:bucket");
            if (bucketSlot < 0) {
                System.err.println("GEO_OPS_PROBE_FAILED bucket is not in the hotbar");
                return 1;
            }
            send(client, "select_slot", "slot", bucketSlot);
            drainTicks(client, source, 4, deadline);
            JsonObject interact = BridgeClient.message("action_interact");
            interact.addProperty("entityId", cowId);
            interact.addProperty("hand", "main");
            client.send(interact);
            drainTicks(client, source, 40, deadline);
            Map<String, Integer> invAfterInteract = requestInventory(client, source, "ops-int-after", deadline);
            int milk = count(invAfterInteract, "minecraft:milk_bucket");
            int milkBefore = count(inventoryCounts(invBeforeInteract), "minecraft:milk_bucket");
            int bucketBefore = count(inventoryCounts(invBeforeInteract), "minecraft:bucket");
            int bucketAfter = count(invAfterInteract, "minecraft:bucket");
            boolean interactOk = milk == milkBefore + 1 && bucketAfter == bucketBefore - 1;
            System.out.println("GEO_OPS_PROBE_INTERACT cowId=" + cowId + " milk=" + milk
                    + " bucketBefore=" + bucketBefore + " bucketAfter=" + bucketAfter + " ok=" + interactOk);
            if (!interactOk) {
                System.err.println("GEO_OPS_PROBE_FAILED entity interaction did not produce milk_bucket");
                return 1;
            }

            // 9) crafting table: 3x3 grid via real container clicks (move, shift-click,
            // number-key swap, drop and right-click) with real slot verification.
            int craftBlockX = bx + 2;
            int craftBlockY = by;
            int craftBlockZ = bz;
            System.out.println("GEO_OPS_PROBE_CRAFT_READY x=" + craftBlockX + " y=" + craftBlockY
                    + " z=" + craftBlockZ);
            drainTicks(client, source, 20, deadline);
            if (!requestBlocks(client, source, "ops-craft-block", craftBlockX - 1, craftBlockY - 1,
                    craftBlockZ - 1, craftBlockX + 1, craftBlockY + 1, craftBlockZ + 1, deadline)) {
                System.err.println("GEO_OPS_PROBE_FAILED no craft block snapshot");
                return 1;
            }
            if (!"minecraft:crafting_table".equals(source.blockIdAt(craftBlockX, craftBlockY, craftBlockZ))) {
                System.err.println("GEO_OPS_PROBE_FAILED crafting_table was not placed: "
                        + source.blockIdAt(craftBlockX, craftBlockY, craftBlockZ));
                return 1;
            }
            JsonObject craftMenu = openBlockScreen(client, source, craftBlockX, craftBlockY, craftBlockZ, 46, deadline);
            if (craftMenu == null) {
                System.err.println("GEO_OPS_PROBE_FAILED crafting table screen did not open");
                return 1;
            }
            JsonObject craftMenuWithLog = awaitContainerItem(client, source, "ops-craft-log", "minecraft:oak_log", deadline);
            if (craftMenuWithLog == null) {
                System.err.println("GEO_OPS_PROBE_FAILED oak_log was not supplied for crafting");
                return 1;
            }
            int logSlot = findContainerSlot(craftMenuWithLog, "minecraft:oak_log");
            moveSlot(client, logSlot, 1);
            drainTicks(client, source, 10, deadline);
            JsonObject craftPlaced = requestContainer(client, source, "ops-craft-placed", deadline);
            int planksInResult = containerSlotCount(craftPlaced, 0);
            boolean craftRecipeOk = "minecraft:oak_planks".equals(containerSlotItem(craftPlaced, 0))
                    && planksInResult >= 4;
            System.out.println("GEO_OPS_PROBE_CRAFT_RECIPE logSlot=" + logSlot
                    + " result=" + containerSlotItem(craftPlaced, 0) + " count=" + planksInResult
                    + " ok=" + craftRecipeOk);
            if (!craftRecipeOk) {
                System.err.println("GEO_OPS_PROBE_FAILED crafting table result slot did not contain planks");
                return 1;
            }
            // Shift-click (QUICK_MOVE) result into the player inventory.
            int planksBeforeQuickMove = count(requestInventory(client, source, "ops-craft-inv-before", deadline),
                    "minecraft:oak_planks");
            clickSlot(client, 0, 0, "QUICK_MOVE");
            drainTicks(client, source, 10, deadline);
            JsonObject craftAfterMove = requestContainer(client, source, "ops-craft-quickmove", deadline);
            Map<String, Integer> invAfterMove = requestInventory(client, source, "ops-craft-inv-after", deadline);
            int planksAfterQuickMove = count(invAfterMove, "minecraft:oak_planks");
            boolean quickMoveOk = containerSlotCount(craftAfterMove, 0) == 0
                    && planksAfterQuickMove == planksBeforeQuickMove + planksInResult;
            System.out.println("GEO_OPS_PROBE_QUICK_MOVE planksBefore=" + planksBeforeQuickMove
                    + " planksAfter=" + planksAfterQuickMove + " resultEmpty="
                    + (containerSlotCount(craftAfterMove, 0) == 0) + " ok=" + quickMoveOk);
            if (!quickMoveOk) {
                System.err.println("GEO_OPS_PROBE_FAILED QUICK_MOVE did not move crafting output");
                return 1;
            }
            // Number-key SWAP: swap a non-hotbar stack with a hotbar stone stack, then back.
            int hotbarStoneSlot = findContainerSlotInRange(craftAfterMove, "minecraft:stone", 37, 45);
            int sourceSwapSlot = -1;
            for (var element : craftAfterMove.getAsJsonArray("slots")) {
                JsonObject slot = element.getAsJsonObject();
                int sid = slot.get("slot").getAsInt();
                if (sid >= 10 && sid <= 45 && sid != hotbarStoneSlot
                        && !"minecraft:stone".equals(slot.get("itemId").getAsString())) {
                    sourceSwapSlot = sid;
                    break;
                }
            }
            if (hotbarStoneSlot >= 0 && sourceSwapSlot >= 0) {
                String sourceBefore = containerSlotItem(craftAfterMove, sourceSwapSlot);
                clickSlot(client, sourceSwapSlot, hotbarStoneSlot - 37, "SWAP");
                drainTicks(client, source, 8, deadline);
                JsonObject swapped = requestContainer(client, source, "ops-craft-swap", deadline);
                boolean swapOk = "minecraft:stone".equals(containerSlotItem(swapped, sourceSwapSlot))
                        && !"minecraft:stone".equals(containerSlotItem(swapped, hotbarStoneSlot));
                clickSlot(client, sourceSwapSlot, hotbarStoneSlot - 37, "SWAP");
                drainTicks(client, source, 8, deadline);
                JsonObject swappedBack = requestContainer(client, source, "ops-craft-swapback", deadline);
                swapOk &= sourceBefore == null ? containerSlotItem(swappedBack, sourceSwapSlot) == null
                        : sourceBefore.equals(containerSlotItem(swappedBack, sourceSwapSlot));
                System.out.println("GEO_OPS_PROBE_SWAP sourceSlot=" + sourceSwapSlot + " hotbarStoneSlot="
                        + hotbarStoneSlot + " button=" + (hotbarStoneSlot - 37) + " ok=" + swapOk);
                if (!swapOk) {
                    System.err.println("GEO_OPS_PROBE_FAILED SWAP click did not exchange slots");
                    return 1;
                }
            } else {
                System.out.println("GEO_OPS_PROBE_SWAP skipped hotbarStoneSlot=" + hotbarStoneSlot
                        + " sourceSlot=" + sourceSwapSlot);
            }
            // THROW (drop one) on a stone stack.
            JsonObject beforeThrow = requestContainer(client, source, "ops-craft-throw-before", deadline);
            int throwSlot = findContainerSlotWithMinCount(beforeThrow, "minecraft:stone", 2);
            if (throwSlot < 0) throwSlot = findContainerSlot(beforeThrow, "minecraft:stone");
            if (throwSlot >= 0) {
                int countBefore = containerSlotCount(beforeThrow, throwSlot);
                clickSlot(client, throwSlot, 0, "THROW");
                drainTicks(client, source, 8, deadline);
                JsonObject afterThrow = requestContainer(client, source, "ops-craft-throw-after", deadline);
                int countAfter = containerSlotCount(afterThrow, throwSlot);
                boolean throwOk = countAfter == countBefore - 1;
                System.out.println("GEO_OPS_PROBE_THROW slot=" + throwSlot + " countBefore=" + countBefore
                        + " countAfter=" + countAfter + " ok=" + throwOk);
                if (!throwOk) {
                    System.err.println("GEO_OPS_PROBE_FAILED THROW did not decrement the slot");
                    return 1;
                }
            } else {
                System.out.println("GEO_OPS_PROBE_THROW skipped");
            }
            // Right-click PICKUP picks up half of a stack (button 1).
            JsonObject beforeRight = requestContainer(client, source, "ops-craft-right-before", deadline);
            int planksSlot = findContainerSlotWithMinCount(beforeRight, "minecraft:oak_planks", 2);
            if (planksSlot >= 0) {
                int countBefore = containerSlotCount(beforeRight, planksSlot);
                clickSlot(client, planksSlot, 1, "PICKUP");
                drainTicks(client, source, 8, deadline);
                JsonObject afterRight = requestContainer(client, source, "ops-craft-right-after", deadline);
                int countAfter = containerSlotCount(afterRight, planksSlot);
                boolean rightOk = countAfter == countBefore - (countBefore + 1) / 2;
                System.out.println("GEO_OPS_PROBE_RIGHT_CLICK slot=" + planksSlot + " countBefore="
                        + countBefore + " countAfter=" + countAfter + " ok=" + rightOk);
                if (!rightOk) {
                    System.err.println("GEO_OPS_PROBE_FAILED right-click PICKUP did not pick up half");
                    return 1;
                }
            } else {
                System.out.println("GEO_OPS_PROBE_RIGHT_CLICK skipped");
            }
            client.send(BridgeClient.message("close_screen"));
            drainTicks(client, source, 8, deadline);
            System.out.println("GEO_OPS_PROBE_CRAFT_OK");

            // 10) furnace: raw iron + coal -> iron ingot through real container clicks.
            System.out.println("GEO_OPS_PROBE_FURNACE_READY x=" + craftBlockX + " y=" + craftBlockY
                    + " z=" + craftBlockZ);
            drainTicks(client, source, 20, deadline);
            if (!requestBlocks(client, source, "ops-furnace-block", craftBlockX - 1, craftBlockY - 1,
                    craftBlockZ - 1, craftBlockX + 1, craftBlockY + 1, craftBlockZ + 1, deadline)) {
                System.err.println("GEO_OPS_PROBE_FAILED no furnace block snapshot");
                return 1;
            }
            if (!"minecraft:furnace".equals(source.blockIdAt(craftBlockX, craftBlockY, craftBlockZ))) {
                System.err.println("GEO_OPS_PROBE_FAILED furnace was not placed: "
                        + source.blockIdAt(craftBlockX, craftBlockY, craftBlockZ));
                return 1;
            }
            JsonObject furnaceMenu = openBlockScreen(client, source, craftBlockX, craftBlockY, craftBlockZ, 39, deadline);
            if (furnaceMenu == null) {
                System.err.println("GEO_OPS_PROBE_FAILED furnace screen did not open");
                return 1;
            }
            JsonObject furnaceWithItems = awaitContainerItem(client, source, "ops-furnace-items", "minecraft:raw_iron", deadline);
            if (furnaceWithItems == null) {
                System.err.println("GEO_OPS_PROBE_FAILED raw_iron was not supplied for furnace");
                return 1;
            }
            int rawSlot = findContainerSlot(furnaceWithItems, "minecraft:raw_iron");
            int coalSlot = findContainerSlot(furnaceWithItems, "minecraft:coal");
            if (rawSlot < 0 || coalSlot < 0) {
                System.err.println("GEO_OPS_PROBE_FAILED furnace input/fuel items missing");
                return 1;
            }
            moveSlot(client, rawSlot, 0);
            drainTicks(client, source, 6, deadline);
            JsonObject furnaceAfterRaw = requestContainer(client, source, "ops-furnace-raw", deadline);
            int coalSlot2 = findContainerSlot(furnaceAfterRaw, "minecraft:coal");
            moveSlot(client, coalSlot2, 1);
            drainTicks(client, source, 6, deadline);
            JsonObject furnaceLoaded = requestContainer(client, source, "ops-furnace-loaded", deadline);
            boolean fuelLoaded = "minecraft:raw_iron".equals(containerSlotItem(furnaceLoaded, 0))
                    && "minecraft:coal".equals(containerSlotItem(furnaceLoaded, 1));
            System.out.println("GEO_OPS_PROBE_FURNACE_LOAD input=" + containerSlotItem(furnaceLoaded, 0)
                    + " fuel=" + containerSlotItem(furnaceLoaded, 1) + " ok=" + fuelLoaded);
            if (!fuelLoaded) {
                System.err.println("GEO_OPS_PROBE_FAILED furnace slots were not loaded");
                return 1;
            }
            // Smelting takes 200 client ticks; wait a little beyond one item.
            drainTicks(client, source, 260, deadline);
            JsonObject furnaceDone = requestContainer(client, source, "ops-furnace-done", deadline);
            String smelted = containerSlotItem(furnaceDone, 2);
            int ingotCount = containerSlotCount(furnaceDone, 2);
            int rawLeft = containerSlotCount(furnaceDone, 0);
            int coalLeft = containerSlotCount(furnaceDone, 1);
            boolean furnaceOk = "minecraft:iron_ingot".equals(smelted) && ingotCount >= 1
                    && rawLeft < 2 && coalLeft < 2;
            System.out.println("GEO_OPS_PROBE_FURNACE output=" + smelted + " count=" + ingotCount
                    + " rawLeft=" + rawLeft + " coalLeft=" + coalLeft + " ok=" + furnaceOk);
            if (!furnaceOk) {
                System.err.println("GEO_OPS_PROBE_FAILED furnace did not smelt iron ingot");
                return 1;
            }
            client.send(BridgeClient.message("close_screen"));
            drainTicks(client, source, 8, deadline);
            System.out.println("GEO_OPS_PROBE_FURNACE_OK");

            // 11) farming: hoe dirt -> farmland, plant wheat seeds, bone meal growth, harvest.
            // Use current player position as anchor (26.3 stand/previous ops can shift the player
            // far enough from spawn that the old bx-2/bz target is out of reach).
            JsonObject farmAnchor = awaitPlayerStateJson(client, source, deadline);
            int farmX = (int) Math.floor(farmAnchor.get("x").getAsDouble()) - 2;
            int farmGroundY = (int) Math.floor(farmAnchor.get("y").getAsDouble()) - 1;
            int farmCropY = (int) Math.floor(farmAnchor.get("y").getAsDouble());
            int farmZ = (int) Math.floor(farmAnchor.get("z").getAsDouble());
            System.out.println("GEO_OPS_PROBE_FARM_READY x=" + farmX + " y=" + farmGroundY + " z=" + farmZ);
            drainTicks(client, source, 20, deadline);
            if (!requestBlocks(client, source, "ops-farm-block", farmX - 1, farmGroundY - 1, farmZ - 1,
                    farmX + 1, farmCropY + 1, farmZ + 1, deadline)) {
                System.err.println("GEO_OPS_PROBE_FAILED no farm block snapshot");
                return 1;
            }
            String farmInitial = source.blockIdAt(farmX, farmGroundY, farmZ);
            boolean farmInitOk = "minecraft:dirt".equals(farmInitial) || "minecraft:grass_block".equals(farmInitial);
            if (!farmInitOk) {
                System.err.println("GEO_OPS_PROBE_FAILED farm ground not dirt/grass: " + farmInitial);
                return 1;
            }
            int hoeSlot = awaitHotbarItem(client, source, "minecraft:diamond_hoe", deadline);
            if (hoeSlot < 0) {
                System.err.println("GEO_OPS_PROBE_FAILED diamond_hoe missing from hotbar");
                return 1;
            }
            selectSlot(client, hoeSlot);
            drainTicks(client, source, 6, deadline);
            useBlock(client, farmX, farmGroundY, farmZ);
            drainTicks(client, source, 12, deadline);
            requestBlocks(client, source, "ops-farm-tilled", farmX, farmGroundY, farmZ, farmX, farmGroundY, farmZ, deadline);
            String tilled = source.blockIdAt(farmX, farmGroundY, farmZ);
            boolean tillOk = "minecraft:farmland".equals(tilled);
            System.out.println("GEO_OPS_PROBE_FARM_TILL block=" + tilled + " ok=" + tillOk);
            if (!tillOk) {
                System.err.println("GEO_OPS_PROBE_FAILED hoe did not create farmland");
                return 1;
            }
            int seedsSlot = awaitHotbarItem(client, source, "minecraft:wheat_seeds", deadline);
            if (seedsSlot < 0) {
                System.err.println("GEO_OPS_PROBE_FAILED wheat_seeds missing from hotbar");
                return 1;
            }
            selectSlot(client, seedsSlot);
            drainTicks(client, source, 6, deadline);
            useBlock(client, farmX, farmGroundY, farmZ);
            drainTicks(client, source, 12, deadline);
            requestBlocks(client, source, "ops-farm-planted", farmX, farmGroundY, farmZ, farmX, farmCropY, farmZ, deadline);
            String planted = source.blockIdAt(farmX, farmCropY, farmZ);
            boolean plantOk = "minecraft:wheat".equals(planted);
            System.out.println("GEO_OPS_PROBE_FARM_PLANT crop=" + planted + " ok=" + plantOk);
            if (!plantOk) {
                System.err.println("GEO_OPS_PROBE_FAILED seeds did not place wheat crop");
                return 1;
            }
            int boneSlot = awaitHotbarItem(client, source, "minecraft:bone_meal", deadline);
            if (boneSlot < 0) {
                System.err.println("GEO_OPS_PROBE_FAILED bone_meal missing from hotbar");
                return 1;
            }
            selectSlot(client, boneSlot);
            drainTicks(client, source, 6, deadline);
            Integer cropStateBefore = source.stateIdAt(farmX, farmCropY, farmZ);
            for (int i = 0; i < 4; i++) {
                useBlock(client, farmX, farmCropY, farmZ);
                drainTicks(client, source, 8, deadline);
                requestBlocks(client, source, "ops-farm-bonemeal-" + i, farmX, farmCropY, farmZ,
                        farmX, farmCropY, farmZ, deadline);
            }
            Integer cropStateAfter = source.stateIdAt(farmX, farmCropY, farmZ);
            boolean boneOk = cropStateBefore != null && cropStateAfter != null
                    && !cropStateBefore.equals(cropStateAfter);
            System.out.println("GEO_OPS_PROBE_FARM_BONEMEAL stateBefore=" + cropStateBefore
                    + " stateAfter=" + cropStateAfter + " ok=" + boneOk);
            if (!boneOk) {
                System.err.println("GEO_OPS_PROBE_FAILED bone meal did not change crop state");
                return 1;
            }
            JsonObject harvest = BridgeClient.message("action_break");
            harvest.addProperty("x", farmX);
            harvest.addProperty("y", farmCropY);
            harvest.addProperty("z", farmZ);
            harvest.addProperty("face", "up");
            client.send(harvest);
            drainTicks(client, source, 30, deadline);
            requestBlocks(client, source, "ops-farm-harvest", farmX, farmCropY, farmZ, farmX, farmCropY, farmZ, deadline);
            String afterHarvest = source.blockIdAt(farmX, farmCropY, farmZ);
            boolean harvestOk = !"minecraft:wheat".equals(afterHarvest);
            System.out.println("GEO_OPS_PROBE_FARM_HARVEST crop=" + afterHarvest + " ok=" + harvestOk);
            if (!harvestOk) {
                System.err.println("GEO_OPS_PROBE_FAILED harvested wheat still present");
                return 1;
            }
            System.out.println("GEO_OPS_PROBE_FARM_OK");

            // 12) breeding: feed two cows wheat, wait for baby cow to appear.
            System.out.println("GEO_OPS_PROBE_BREED_READY x=" + bx + " y=" + by + " z=" + bz);
            drainTicks(client, source, 20, deadline);
            long cowIds = -1;
            long secondCowId = -1;
            long breedDeadline = System.currentTimeMillis() + 10000L;
            while (System.currentTimeMillis() < breedDeadline && secondCowId < 0) {
                JsonObject entities = requestEntities(client, source, "ops-breed-cows", 8, breedDeadline);
                if (entities != null) {
                    java.util.List<Long> ids = new java.util.ArrayList<>();
                    for (var element : entities.getAsJsonArray("entities")) {
                        JsonObject entity = element.getAsJsonObject();
                        if ("minecraft:cow".equals(entity.get("type").getAsString())) {
                            ids.add(entity.get("entityId").getAsLong());
                        }
                    }
                    if (ids.size() >= 2) {
                        cowIds = ids.get(0);
                        secondCowId = ids.get(1);
                    }
                }
                if (secondCowId < 0) drainTicks(client, source, 10, breedDeadline);
            }
            if (secondCowId < 0) {
                System.err.println("GEO_OPS_PROBE_FAILED two cows were not observed for breeding");
                return 1;
            }
            int wheatSlot = awaitHotbarItem(client, source, "minecraft:wheat", deadline);
            if (wheatSlot < 0) {
                System.err.println("GEO_OPS_PROBE_FAILED wheat missing from hotbar");
                return 1;
            }
            selectSlot(client, wheatSlot);
            drainTicks(client, source, 6, deadline);
            interactEntity(client, source, cowIds, deadline);
            drainTicks(client, source, 8, deadline);
            interactEntity(client, source, secondCowId, deadline);
            drainTicks(client, source, 8, deadline);
            int cowsAfter = 0;
            long bestCowsSeen = 0;
            long breedWait = System.currentTimeMillis() + 40000L;
            while (System.currentTimeMillis() < breedWait) {
                JsonObject entities = requestEntities(client, source, "ops-breed-check", 8, breedWait);
                if (entities != null) {
                    int countCows = 0;
                    for (var element : entities.getAsJsonArray("entities")) {
                        JsonObject entity = element.getAsJsonObject();
                        if ("minecraft:cow".equals(entity.get("type").getAsString())) countCows++;
                    }
                    cowsAfter = countCows;
                    bestCowsSeen = countCows;
                    if (countCows >= 3) break;
                }
                drainTicks(client, source, 20, breedWait);
            }
            boolean breedOk = bestCowsSeen >= 3;
            System.out.println("GEO_OPS_PROBE_BREED cowsBefore=2 cowsAfter=" + bestCowsSeen + " ok=" + breedOk);
            if (!breedOk) {
                System.err.println("GEO_OPS_PROBE_FAILED breeding did not produce a baby cow");
                return 1;
            }
            System.out.println("GEO_OPS_PROBE_BREED_OK");

            // 13) redstone: lever toggles an adjacent redstone lamp (real block state).
            int leverX = bx - 2;
            int leverY = by;
            int leverZ = bz;
            int lampX = leverX + 1;
            System.out.println("GEO_OPS_PROBE_REDSTONE_READY x=" + leverX + " y=" + leverY + " z=" + leverZ);
            drainTicks(client, source, 20, deadline);
            if (!requestBlocks(client, source, "ops-redstone", leverX - 1, leverY - 1, leverZ - 1,
                    lampX + 1, leverY + 1, leverZ + 1, deadline)) {
                System.err.println("GEO_OPS_PROBE_FAILED no redstone block snapshot");
                return 1;
            }
            String leverBlock = source.blockIdAt(leverX, leverY, leverZ);
            String lampBlock = source.blockIdAt(lampX, leverY, leverZ);
            if (!"minecraft:lever".equals(leverBlock) || !"minecraft:redstone_lamp".equals(lampBlock)) {
                System.err.println("GEO_OPS_PROBE_FAILED redstone blocks missing: lever=" + leverBlock
                        + " lamp=" + lampBlock);
                return 1;
            }
            Integer lampOffState = source.stateIdAt(lampX, leverY, leverZ);
            useBlock(client, leverX, leverY, leverZ);
            drainTicks(client, source, 12, deadline);
            requestBlocks(client, source, "ops-redstone-on", lampX, leverY, leverZ, lampX, leverY, leverZ, deadline);
            Integer lampOnState = source.stateIdAt(lampX, leverY, leverZ);
            boolean redstoneOnOk = lampOffState != null && lampOnState != null
                    && !lampOffState.equals(lampOnState);
            System.out.println("GEO_OPS_PROBE_REDSTONE_ON stateBefore=" + lampOffState
                    + " stateAfter=" + lampOnState + " ok=" + redstoneOnOk);
            if (!redstoneOnOk) {
                System.err.println("GEO_OPS_PROBE_FAILED lever did not power redstone lamp");
                return 1;
            }
            useBlock(client, leverX, leverY, leverZ);
            drainTicks(client, source, 12, deadline);
            requestBlocks(client, source, "ops-redstone-off", lampX, leverY, leverZ, lampX, leverY, leverZ, deadline);
            Integer lampOffAgain = source.stateIdAt(lampX, leverY, leverZ);
            boolean redstoneOffOk = lampOffState != null && lampOffState.equals(lampOffAgain);
            System.out.println("GEO_OPS_PROBE_REDSTONE_OFF state=" + lampOffAgain + " ok=" + redstoneOffOk);
            if (!redstoneOffOk) {
                System.err.println("GEO_OPS_PROBE_FAILED lever did not unpower redstone lamp");
                return 1;
            }
            System.out.println("GEO_OPS_PROBE_REDSTONE_OK");

            // 14) vehicle: place a minecart entity on the ground and observe it in entities_snapshot.
            int vehicleGroundX = bx + 2;
            int vehicleGroundY = by - 1;
            int vehicleGroundZ = bz + 2;
            System.out.println("GEO_OPS_PROBE_VEHICLE_READY x=" + vehicleGroundX + " y=" + vehicleGroundY
                    + " z=" + vehicleGroundZ);
            drainTicks(client, source, 20, deadline);
            int cartSlot = awaitHotbarItem(client, source, "minecraft:minecart", deadline);
            if (cartSlot < 0) {
                System.err.println("GEO_OPS_PROBE_FAILED minecart missing from hotbar");
                return 1;
            }
            selectSlot(client, cartSlot);
            drainTicks(client, source, 6, deadline);
            int railX = vehicleGroundX;
            int railY = vehicleGroundY + 1;
            int railZ = vehicleGroundZ;
            requestBlocks(client, source, "ops-vehicle-rail", railX, railY, railZ, railX, railY, railZ, deadline);
            String railBlockNow = source.blockIdAt(railX, railY, railZ);
            if (!"minecraft:rail".equals(railBlockNow) && !"minecraft:powered_rail".equals(railBlockNow)) {
                System.err.println("GEO_OPS_PROBE_FAILED rail missing for minecart: "
                        + railBlockNow);
                return 1;
            }
            // MinecartItem.useOn requires the clicked block itself to be in BlockTags.RAILS;
            // click the rail block directly (no raycast/aim dependency).
            useBlock(client, railX, railY, railZ);
            drainTicks(client, source, 12, deadline);
            long cartDeadline = System.currentTimeMillis() + 8000L;
            long cartId = -1;
            while (System.currentTimeMillis() < cartDeadline && cartId < 0) {
                JsonObject entities = requestEntities(client, source, "ops-vehicle", 8, cartDeadline);
                if (entities != null) {
                    for (var element : entities.getAsJsonArray("entities")) {
                        JsonObject entity = element.getAsJsonObject();
                        if ("minecraft:minecart".equals(entity.get("type").getAsString())) {
                            cartId = entity.get("entityId").getAsLong();
                            break;
                        }
                    }
                }
                if (cartId < 0) drainTicks(client, source, 8, cartDeadline);
            }
            System.out.println("GEO_OPS_PROBE_VEHICLE_MINECART placed=" + (cartId >= 0) + " ok=" + (cartId >= 0));
            if (cartId < 0) {
                System.err.println("GEO_OPS_PROBE_FAILED minecart entity was not observed");
                return 1;
            }
            // Minecart mount/dismount: interact mounts; sneak input dismounts.
            interactEntity(client, source, cartId, deadline);
            boolean mounted = awaitPassenger(client, source, true, deadline);
            System.out.println("GEO_OPS_PROBE_MINECART_MOUNT passenger=" + mounted + " ok=" + mounted);
            if (!mounted) {
                System.err.println("GEO_OPS_PROBE_FAILED minecart mount did not set passenger");
                return 1;
            }
            sendInput(client, 0f, 0f, false, true, false);
            drainTicks(client, source, 14, deadline);
            client.send(BridgeClient.message("release_input"));
            boolean dismounted = awaitPassenger(client, source, false, deadline);
            System.out.println("GEO_OPS_PROBE_MINECART_DISMOUNT passenger=" + dismounted + " ok=" + dismounted);
            if (!dismounted) {
                System.err.println("GEO_OPS_PROBE_FAILED minecart dismount did not clear passenger");
                return 1;
            }
            // Powered rail: lever adjacent to the powered rail should move the dismounted minecart.
            if (System.getenv("MCAI_OPS_MINECART_POWER") == null) {
                System.out.println("GEO_OPS_PROBE_MINECART_POWER_SKIPPED reason=unverified_powered_rail");
            } else {
            JsonObject cartBefore = requestEntities(client, source, "ops-cart-before2", 32, deadline);
            double cartX0 = 0, cartY0 = 0, cartZ0 = 0;
            boolean cartFoundBefore = false;
            if (cartBefore != null) {
                double bestDist = Double.MAX_VALUE;
                for (var element : cartBefore.getAsJsonArray("entities")) {
                    JsonObject entity = element.getAsJsonObject();
                    if ("minecraft:minecart".equals(entity.get("type").getAsString())) {
                        double ex = entity.get("x").getAsDouble();
                        double ey = entity.get("y").getAsDouble();
                        double ez = entity.get("z").getAsDouble();
                        double dist = Math.hypot(ex - (railX + 0.5), ez - (railZ + 0.5));
                        if (!cartFoundBefore || dist < bestDist) {
                            cartFoundBefore = true;
                            bestDist = dist;
                            cartX0 = ex; cartY0 = ey; cartZ0 = ez;
                        }
                    }
                }
            }
            System.out.println("GEO_OPS_PROBE_MINECART_CART blockAtCart="
                    + (cartFoundBefore ? source.blockIdAt((int) Math.floor(cartX0), (int) Math.floor(cartY0),
                    (int) Math.floor(cartZ0)) : "none")
                    + " railAt=" + railX + "," + railY + "," + railZ
                    + " cart=" + String.format(java.util.Locale.ROOT, "%.3f,%.3f,%.3f", cartX0, cartY0, cartZ0));
            System.out.println("GEO_OPS_PROBE_MINECART_POWER_READY x=" + vehicleGroundX
                    + " y=" + vehicleGroundY + " z=" + vehicleGroundZ);
            drainTicks(client, source, 12, deadline);
            int powerLeverX = vehicleGroundX - 1;
            int powerLeverY = vehicleGroundY + 1;
            int powerLeverZ = vehicleGroundZ;
            requestBlocks(client, source, "ops-power-rail-before", railX, railY, railZ, railX, railY, railZ, deadline);
            Integer railStateBefore = source.stateIdAt(railX, railY, railZ);
            requestBlocks(client, source, "ops-power-lever-before", powerLeverX, powerLeverY, powerLeverZ,
                    powerLeverX, powerLeverY, powerLeverZ, deadline);
            Integer leverStateBefore = source.stateIdAt(powerLeverX, powerLeverY, powerLeverZ);
            useBlock(client, powerLeverX, powerLeverY, powerLeverZ);
            drainTicks(client, source, 30, deadline);
            requestBlocks(client, source, "ops-power-rail-after", railX, railY, railZ, railX, railY, railZ, deadline);
            Integer railStateAfter = source.stateIdAt(railX, railY, railZ);
            requestBlocks(client, source, "ops-power-lever-after", powerLeverX, powerLeverY, powerLeverZ,
                    powerLeverX, powerLeverY, powerLeverZ, deadline);
            Integer leverStateAfter = source.stateIdAt(powerLeverX, powerLeverY, powerLeverZ);
            System.out.println("GEO_OPS_PROBE_MINECART_POWER_CHECK x=" + railX + " y=" + railY + " z=" + railZ);
            JsonObject cartAfter = requestEntities(client, source, "ops-cart-after", 32, deadline);
            double cartX1 = cartX0, cartY1 = cartY0, cartZ1 = cartZ0;
            boolean cartFoundAfter = false;
            if (cartAfter != null) {
                for (var element : cartAfter.getAsJsonArray("entities")) {
                    JsonObject entity = element.getAsJsonObject();
                    if ("minecraft:minecart".equals(entity.get("type").getAsString())) {
                        cartFoundAfter = true;
                        cartX1 = entity.get("x").getAsDouble();
                        cartY1 = entity.get("y").getAsDouble();
                        cartZ1 = entity.get("z").getAsDouble();
                    }
                }
            }
            double cartMoved = Math.hypot(cartX1 - cartX0, cartZ1 - cartZ0);
            System.out.println("GEO_OPS_PROBE_MINECART_DIAG before=" + cartFoundBefore + "@"
                    + String.format(java.util.Locale.ROOT, "%.3f,%.3f,%.3f", cartX0, cartY0, cartZ0)
                    + " after=" + cartFoundAfter + "@"
                    + String.format(java.util.Locale.ROOT, "%.3f,%.3f,%.3f", cartX1, cartY1, cartZ1)
                    + " leverState=" + leverStateBefore + "->" + leverStateAfter
                    + " railState=" + railStateBefore + "->" + railStateAfter);
            boolean cartPowerOk = cartMoved > 0.15;
            System.out.println("GEO_OPS_PROBE_MINECART_MOVE moved=" + String.format(java.util.Locale.ROOT, "%.3f", cartMoved)
                    + " ok=" + cartPowerOk);
            if (!cartPowerOk) {
                // Empty stationary minecart may not get launched by a single powered rail in
                // vanilla; retry with the player mounted (vanilla input/physics active).
                interactEntity(client, source, cartId, deadline);
                boolean remounted = awaitPassenger(client, source, true, deadline);
                drainTicks(client, source, 35, deadline);
                JsonObject cartRidden = requestEntities(client, source, "ops-cart-ridden", 32, deadline);
                double rx = cartX0, ry = cartY0, rz = cartZ0;
                boolean riddenFound = false;
                if (cartRidden != null) {
                    for (var element : cartRidden.getAsJsonArray("entities")) {
                        JsonObject entity = element.getAsJsonObject();
                        if ("minecraft:minecart".equals(entity.get("type").getAsString())) {
                            riddenFound = true;
                            rx = entity.get("x").getAsDouble();
                            ry = entity.get("y").getAsDouble();
                            rz = entity.get("z").getAsDouble();
                        }
                    }
                }
                double riddenMoved = Math.hypot(rx - cartX0, rz - cartZ0);
                System.out.println("GEO_OPS_PROBE_MINECART_RIDDEN_MOVE remounted=" + remounted
                        + " found=" + riddenFound + " moved="
                        + String.format(java.util.Locale.ROOT, "%.3f", riddenMoved)
                        + " pos=" + String.format(java.util.Locale.ROOT, "%.3f,%.3f,%.3f", rx, ry, rz));
                if (remounted) {
                    sendInput(client, 0f, 0f, false, true, false);
                    drainTicks(client, source, 12, deadline);
                    client.send(BridgeClient.message("release_input"));
                }
                if (!(remounted && riddenFound && riddenMoved > 0.15)) {
                    System.err.println("GEO_OPS_PROBE_FAILED powered rail/lever did not move minecart (empty or ridden)");
                    return 1;
                }
                cartPowerOk = true;
            }
            System.out.println("GEO_OPS_PROBE_MINECART_POWERED_OK");
            }
            System.out.println("GEO_OPS_PROBE_VEHICLE_OK");

            // 15) boat: cast/place oak_boat on a water source and mount/dismount.
            // Gated: the item-use prediction still returns InteractionResult.FAIL (BoatItem spawn
            // collision) and the exact blocking entity was not identified yet. Not claimed as
            // supported; enable with MCAI_OPS_BOAT=1 when investigating.
            if (System.getenv("MCAI_OPS_BOAT") == null) {
                System.out.println("GEO_OPS_PROBE_BOAT_SKIPPED reason=unresolved_BoatItem_prediction_collision");
            } else {
            // Player may have been moved by the minecart mount/dismount; place water next to
            // the vehicle position and aim from the current player position.
            // Distance from the post-dismount player matters: BoatItem refuses placement when the
            // new boat's bounding box overlaps the player (InteractionResult.FAIL). Put the water
            // 2 blocks away from the vehicle so the hit point/side stays clear of the player.
            int waterX = vehicleGroundX - 4;
            int waterY = by;
            int waterZ = vehicleGroundZ;
            System.out.println("GEO_OPS_PROBE_BOAT_READY x=" + waterX + " y=" + waterY + " z=" + waterZ);
            drainTicks(client, source, 20, deadline);
            requestBlocks(client, source, "ops-boat-water", waterX, waterY, waterZ, waterX, waterY, waterZ, deadline);
            if (!"minecraft:water".equals(source.blockIdAt(waterX, waterY, waterZ))) {
                System.err.println("GEO_OPS_PROBE_FAILED water block missing for boat: "
                        + source.blockIdAt(waterX, waterY, waterZ));
                return 1;
            }
            int boatSlot = awaitHotbarItem(client, source, "minecraft:oak_boat", deadline);
            if (boatSlot < 0) {
                System.err.println("GEO_OPS_PROBE_FAILED oak_boat missing from hotbar");
                return 1;
            }
            selectSlot(client, boatSlot);
            drainTicks(client, source, 6, deadline);
            PlayerState boatOrigin = awaitPlayerState(client, source, deadline);
            if (boatOrigin == null) boatOrigin = start;
            double bdx = waterX + 0.5 - boatOrigin.x();
            double bdy = waterY + 0.5 - (boatOrigin.y() + 1.62);
            double bdz = waterZ + 0.5 - boatOrigin.z();
            float boatYaw = (float) (Math.toDegrees(Math.atan2(bdz, bdx)) - 90.0);
            float boatPitch = (float) (-Math.toDegrees(Math.atan2(bdy, Math.hypot(bdx, bdz))));
            System.out.println("GEO_OPS_PROBE_BOAT_AIM from=" + boatOrigin.x() + "," + boatOrigin.y()
                    + "," + boatOrigin.z() + " yaw=" + boatYaw + " pitch=" + boatPitch
                    + " water=" + waterX + "," + waterY + "," + waterZ);
            client.send(BridgeClient.setLook(boatYaw, boatPitch));
            drainTicks(client, source, 22, deadline);
            JsonObject boatNear = requestEntities(client, source, "ops-boat-near", 8, deadline);
            StringBuilder boatTypes = new StringBuilder();
            if (boatNear != null) {
                for (var element : boatNear.getAsJsonArray("entities")) {
                    JsonObject e = element.getAsJsonObject();
                    boatTypes.append(e.get("type").getAsString()).append('@')
                            .append(String.format(java.util.Locale.ROOT, "%.2f,%.2f", e.get("x").getAsDouble(),
                                    e.get("z").getAsDouble())).append(' ');
                }
            }
            System.out.println("GEO_OPS_PROBE_BOAT_NEAR " + boatTypes);
            JsonObject boatUse = BridgeClient.message("action_use");
            boatUse.addProperty("hand", "main");
            boatUse.addProperty("requestId", "ops-boat-use");
            client.send(boatUse);
            JsonObject boatUseResult = awaitTerminalAction(client, source, "ops-boat-use", deadline);
            System.out.println("GEO_OPS_PROBE_BOAT_USE_RESULT status="
                    + (boatUseResult == null ? "null" : boatUseResult.get("status").getAsString())
                    + " reason=" + (boatUseResult == null ? "" : boatUseResult.get("reason").getAsString()));
            drainTicks(client, source, 14, deadline);
            long boatDeadline = System.currentTimeMillis() + 8000L;
            long boatId = -1;
            while (System.currentTimeMillis() < boatDeadline && boatId < 0) {
                JsonObject entities = requestEntities(client, source, "ops-boat", 8, boatDeadline);
                if (entities != null) {
                    for (var element : entities.getAsJsonArray("entities")) {
                        JsonObject entity = element.getAsJsonObject();
                        String boatType = entity.get("type").getAsString();
                        // 1.21.1 uses the single "minecraft:boat" entity type (variant in data);
                        // 26.x splits boat variants into "minecraft:oak_boat" etc.
                        if ("minecraft:oak_boat".equals(boatType) || "minecraft:boat".equals(boatType)) {
                            boatId = entity.get("entityId").getAsLong();
                            break;
                        }
                    }
                }
                if (boatId < 0) drainTicks(client, source, 8, boatDeadline);
            }
            System.out.println("GEO_OPS_PROBE_BOAT_PLACED placed=" + (boatId >= 0) + " ok=" + (boatId >= 0));
            if (boatId < 0) {
                System.err.println("GEO_OPS_PROBE_FAILED oak_boat entity was not observed");
                return 1;
            }
            interactEntity(client, source, boatId, deadline);
            boolean boatMounted = awaitPassenger(client, source, true, deadline);
            System.out.println("GEO_OPS_PROBE_BOAT_MOUNT passenger=" + boatMounted + " ok=" + boatMounted);
            if (!boatMounted) {
                System.err.println("GEO_OPS_PROBE_FAILED boat mount did not set passenger");
                return 1;
            }
            sendInput(client, 0f, 0f, false, true, false);
            drainTicks(client, source, 14, deadline);
            client.send(BridgeClient.message("release_input"));
            boolean boatDismounted = awaitPassenger(client, source, false, deadline);
            System.out.println("GEO_OPS_PROBE_BOAT_DISMOUNT passenger=" + boatDismounted + " ok=" + boatDismounted);
            if (!boatDismounted) {
                System.err.println("GEO_OPS_PROBE_FAILED boat dismount did not clear passenger");
                return 1;
            }
            System.out.println("GEO_OPS_PROBE_BOAT_OK");
            }

            // 15) protocol alignment: capability snapshot + operation_request/action_result/operation_result.
            JsonObject capRequest = BridgeClient.message("request_capabilities");
            capRequest.addProperty("requestId", "ops-cap");
            client.send(capRequest);
            JsonObject caps = awaitMessage(client, source, "capabilities_snapshot", null, deadline);
            boolean capOk = caps != null && caps.has("capabilities");
            if (caps != null) {
                for (var element : caps.getAsJsonArray("capabilities")) {
                    JsonObject cap = element.getAsJsonObject();
                    if ("player.state".equals(cap.get("id").getAsString())) {
                        capOk &= "AVAILABLE".equals(cap.get("availability").getAsString());
                    }
                }
            }
            System.out.println("GEO_OPS_PROBE_CAPABILITIES ok=" + capOk);
            if (!capOk) {
                System.err.println("GEO_OPS_PROBE_FAILED capabilities_snapshot missing player.state");
                return 1;
            }
            JsonObject opRequest = BridgeClient.message("operation_request");
            opRequest.addProperty("requestId", "ops-op-select");
            opRequest.addProperty("operation", "select_slot");
            JsonObject opArgs = new JsonObject();
            opArgs.addProperty("slot", 1);
            opRequest.add("arguments", opArgs);
            client.send(opRequest);
            JsonObject opResult = awaitMessage(client, source, "operation_result", "ops-op-select", deadline);
            boolean opOk = opResult != null && "VERIFIED".equals(opResult.get("state").getAsString())
                    && opResult.has("observation")
                    && opResult.getAsJsonObject("observation").has("selectedSlot")
                    && opResult.getAsJsonObject("observation").get("selectedSlot").getAsInt() == 1;
            System.out.println("GEO_OPS_PROBE_OPERATION state="
                    + (opResult == null ? "null" : opResult.get("state").getAsString())
                    + " verified=" + (opResult != null && opResult.has("verified")
                    && opResult.get("verified").getAsBoolean()) + " ok=" + opOk);
            if (!opOk) {
                System.err.println("GEO_OPS_PROBE_FAILED operation_request select_slot not VERIFIED");
                return 1;
            }
            send(client, "select_slot", "slot", 0);
            drainTicks(client, source, 4, deadline);
            // action_use_hold requestId -> STARTED/COMPLETED action_result.
            JsonObject holdReq = BridgeClient.message("action_use_hold");
            holdReq.addProperty("requestId", "ops-hold");
            holdReq.addProperty("ticks", 2);
            holdReq.addProperty("hand", "main");
            client.send(holdReq);
            JsonObject holdDone = awaitTerminalAction(client, source, "ops-hold", deadline);
            boolean holdOk = holdDone != null && "COMPLETED".equals(holdDone.get("status").getAsString());
            System.out.println("GEO_OPS_PROBE_HOLD_RESULT status="
                    + (holdDone == null ? "null" : holdDone.get("status").getAsString()) + " ok=" + holdOk);
            if (!holdOk) {
                System.err.println("GEO_OPS_PROBE_FAILED action_use_hold requestId result missing");
                return 1;
            }
            // world.blocks observation operation wrapper -> operation_result VERIFIED.
            JsonObject blocksOp = BridgeClient.message("operation_request");
            blocksOp.addProperty("requestId", "ops-op-blocks");
            blocksOp.addProperty("operation", "world.blocks");
            JsonObject blockArgs = new JsonObject();
            blockArgs.addProperty("minX", farmX - 1);
            blockArgs.addProperty("minY", farmGroundY - 1);
            blockArgs.addProperty("minZ", farmZ - 1);
            blockArgs.addProperty("maxX", farmX + 1);
            blockArgs.addProperty("maxY", farmCropY + 1);
            blockArgs.addProperty("maxZ", farmZ + 1);
            blocksOp.add("arguments", blockArgs);
            client.send(blocksOp);
            JsonObject blocksOpResult = awaitMessage(client, source, "operation_result", "ops-op-blocks", deadline);
            boolean blocksOpOk = blocksOpResult != null && "VERIFIED".equals(blocksOpResult.get("state").getAsString())
                    && blocksOpResult.has("observation")
                    && blocksOpResult.getAsJsonObject("observation").has("states");
            System.out.println("GEO_OPS_PROBE_OPERATION_BLOCKS state="
                    + (blocksOpResult == null ? "null" : blocksOpResult.get("state").getAsString())
                    + " ok=" + blocksOpOk);
            if (!blocksOpOk) {
                System.err.println("GEO_OPS_PROBE_FAILED world.blocks operation wrapper not VERIFIED");
                return 1;
            }
            JsonObject entitiesOp = BridgeClient.message("operation_request");
            entitiesOp.addProperty("requestId", "ops-op-entities");
            entitiesOp.addProperty("operation", "world.entities");
            JsonObject entityArgs = new JsonObject();
            entityArgs.addProperty("radius", 8);
            entitiesOp.add("arguments", entityArgs);
            client.send(entitiesOp);
            JsonObject entitiesOpResult = awaitMessage(client, source, "operation_result", "ops-op-entities", deadline);
            boolean entitiesOpOk = entitiesOpResult != null
                    && "VERIFIED".equals(entitiesOpResult.get("state").getAsString())
                    && entitiesOpResult.has("observation")
                    && entitiesOpResult.getAsJsonObject("observation").has("entities");
            System.out.println("GEO_OPS_PROBE_OPERATION_ENTITIES state="
                    + (entitiesOpResult == null ? "null" : entitiesOpResult.get("state").getAsString())
                    + " ok=" + entitiesOpOk);
            if (!entitiesOpOk) {
                System.err.println("GEO_OPS_PROBE_FAILED world.entities operation wrapper not VERIFIED");
                return 1;
            }
            // Operation wrapper while a screen is open (inventory observation).
            client.send(BridgeClient.message("open_inventory"));
            drainTicks(client, source, 8, deadline);
            JsonObject screenOp = BridgeClient.message("operation_request");
            screenOp.addProperty("requestId", "ops-op-screen");
            screenOp.addProperty("operation", "inventory");
            client.send(screenOp);
            JsonObject screenOpResult = awaitMessage(client, source, "operation_result", "ops-op-screen", deadline);
            boolean screenOpOk = screenOpResult != null && "VERIFIED".equals(screenOpResult.get("state").getAsString())
                    && screenOpResult.has("observation")
                    && screenOpResult.getAsJsonObject("observation").has("slots");
            System.out.println("GEO_OPS_PROBE_OPERATION_SCREEN state="
                    + (screenOpResult == null ? "null" : screenOpResult.get("state").getAsString())
                    + " ok=" + screenOpOk);
            client.send(BridgeClient.message("close_screen"));
            drainTicks(client, source, 8, deadline);
            if (!screenOpOk) {
                System.err.println("GEO_OPS_PROBE_FAILED operation wrapper while screen open not VERIFIED");
                return 1;
            }
            JsonObject survival = awaitPlayerStateJson(client, source, deadline);
            boolean survivalOk = survival != null
                    && survival.has("health") && survival.get("health").getAsFloat() > 0f
                    && survival.has("maxHealth") && survival.get("maxHealth").getAsFloat() > 0f
                    && survival.has("foodLevel") && survival.has("airSupply")
                    && survival.has("maxAirSupply") && survival.has("effects")
                    && survival.get("effects").isJsonArray();
            System.out.println("GEO_OPS_PROBE_SURVIVAL health="
                    + (survival == null ? "?" : survival.get("health"))
                    + " maxHealth=" + (survival == null ? "?" : survival.get("maxHealth"))
                    + " food=" + (survival == null ? "?" : survival.get("foodLevel"))
                    + " air=" + (survival == null ? "?" : survival.get("airSupply"))
                    + " effects=" + (survival != null && survival.has("effects")
                    ? survival.getAsJsonArray("effects").size() : -1)
                    + " ok=" + survivalOk);
            if (!survivalOk) {
                System.err.println("GEO_OPS_PROBE_FAILED survival fields missing from player_state");
                return 1;
            }
            // 17) survival real changes: damage, food drain+eat, potion effect, underwater air.
            JsonObject st0 = awaitPlayerStateJson(client, source, deadline);
            if (st0 == null) {
                System.err.println("GEO_OPS_PROBE_FAILED no player_state for survival scenario");
                return 1;
            }
            int sbx = (int) Math.floor(st0.get("x").getAsDouble());
            int sby = (int) Math.floor(st0.get("y").getAsDouble());
            int sbz = (int) Math.floor(st0.get("z").getAsDouble());
            System.out.println("GEO_OPS_PROBE_SURVIVAL_READY x=" + sbx + " y=" + sby + " z=" + sbz);
            drainTicks(client, source, 12, deadline);
            float healthNow = 20f;
            float foodNow = 20f;
            boolean speedEffect = false;
            long survDeadline = Math.min(deadline, System.currentTimeMillis() + 12000L);
            while (System.currentTimeMillis() < survDeadline) {
                JsonObject st = awaitPlayerStateJson(client, source, survDeadline);
                if (st == null) break;
                healthNow = st.has("health") ? st.get("health").getAsFloat() : healthNow;
                foodNow = st.has("foodLevel") ? st.get("foodLevel").getAsFloat() : foodNow;
                speedEffect = false;
                if (st.has("effects")) {
                    for (var e : st.getAsJsonArray("effects")) {
                        if ("minecraft:speed".equals(e.getAsJsonObject().get("effect").getAsString())) {
                            speedEffect = true;
                        }
                    }
                }
                if (healthNow < 20f && foodNow < 20f && speedEffect) break;
                drainTicks(client, source, 4, survDeadline);
            }
            boolean damageOk = healthNow < 20f;
            boolean effectsOk = speedEffect;
            boolean foodDrainOk = foodNow < 20f;
            System.out.println("GEO_OPS_PROBE_SURVIVAL_DAMAGE health=" + healthNow + " ok=" + damageOk);
            System.out.println("GEO_OPS_PROBE_SURVIVAL_EFFECTS speed=" + effectsOk + " ok=" + effectsOk);
            System.out.println("GEO_OPS_PROBE_SURVIVAL_FOOD_DRAIN food=" + foodNow + " ok=" + foodDrainOk);
            if (!damageOk || !effectsOk || !foodDrainOk) {
                System.err.println("GEO_OPS_PROBE_FAILED survival setup did not change health/food/effects");
                return 1;
            }
            System.out.println("GEO_OPS_PROBE_SURVIVAL_HUNGRY");
            drainTicks(client, source, 8, deadline);
            int beefSlot = awaitHotbarItem(client, source, "minecraft:cooked_beef", deadline);
            if (beefSlot < 0) {
                System.err.println("GEO_OPS_PROBE_FAILED cooked_beef missing from hotbar");
                return 1;
            }
            selectSlot(client, beefSlot);
            drainTicks(client, source, 6, deadline);
            JsonObject eatBefore = awaitPlayerStateJson(client, source, deadline);
            float foodBeforeEat = eatBefore.get("foodLevel").getAsFloat();
            float satBeforeEat = eatBefore.get("saturation").getAsFloat();
            JsonObject eatReq = BridgeClient.message("action_use_hold");
            eatReq.addProperty("requestId", "ops-eat");
            eatReq.addProperty("ticks", 48);
            eatReq.addProperty("hand", "main");
            client.send(eatReq);
            awaitTerminalAction(client, source, "ops-eat", deadline);
            drainTicks(client, source, 10, deadline);
            JsonObject eatAfter = awaitPlayerStateJson(client, source, deadline);
            float foodAfterEat = eatAfter.get("foodLevel").getAsFloat();
            float satAfterEat = eatAfter.get("saturation").getAsFloat();
            boolean eatOk = foodAfterEat > foodBeforeEat && satAfterEat > satBeforeEat;
            System.out.println("GEO_OPS_PROBE_SURVIVAL_EAT food=" + foodBeforeEat + "->" + foodAfterEat
                    + " saturation=" + satBeforeEat + "->" + satAfterEat + " ok=" + eatOk);
            if (!eatOk) {
                System.err.println("GEO_OPS_PROBE_FAILED eating did not raise food/saturation");
                return 1;
            }
            System.out.println("GEO_OPS_PROBE_SURVIVAL_AIR_READY x=" + sbx + " y=" + sby + " z=" + sbz);
            drainTicks(client, source, 20, deadline);
            boolean waterReady = false;
            for (int attempt = 0; attempt < 10; attempt++) {
                requestBlocks(client, source, "ops-air-water-" + attempt, sbx, sby, sbz, sbx, sby + 2, sbz, deadline);
                waterReady = "minecraft:water".equals(source.blockIdAt(sbx, sby, sbz))
                        && "minecraft:water".equals(source.blockIdAt(sbx, sby + 1, sbz));
                if (waterReady) break;
                drainTicks(client, source, 8, deadline);
            }
            System.out.println("GEO_OPS_PROBE_SURVIVAL_AIR_BLOCK feet=" + source.blockIdAt(sbx, sby, sbz)
                    + " head=" + source.blockIdAt(sbx, sby + 1, sbz) + " ok=" + waterReady);
            if (!waterReady) {
                System.err.println("GEO_OPS_PROBE_FAILED underwater water blocks not applied");
                return 1;
            }
            JsonObject airBefore = awaitPlayerStateJson(client, source, deadline);
            int airBeforeVal = airBefore.get("airSupply").getAsInt();
            loggerDrain: {
                for (int i = 0; i < 30; i++) {
                    drainTicks(client, source, 5, deadline);
                }
            }
            JsonObject airAfter = awaitPlayerStateJson(client, source, deadline);
            int airAfterVal = airAfter.get("airSupply").getAsInt();
            double airX = airAfter.has("x") ? airAfter.get("x").getAsDouble() : 0.0;
            double airY = airAfter.has("y") ? airAfter.get("y").getAsDouble() : 0.0;
            double airZ = airAfter.has("z") ? airAfter.get("z").getAsDouble() : 0.0;
            boolean airOk = airAfterVal < airBeforeVal && airAfterVal < 300;
            System.out.println("GEO_OPS_PROBE_SURVIVAL_AIR air=" + airBeforeVal + "->" + airAfterVal
                    + " pos=" + airX + "," + airY + "," + airZ + " ok=" + airOk);
            System.out.println("GEO_OPS_PROBE_SURVIVAL_AIR_OFF x=" + sbx + " y=" + sby + " z=" + sbz);
            if (!airOk) {
                System.err.println("GEO_OPS_PROBE_FAILED underwater airSupply did not decrease");
                return 1;
            }
            System.out.println("GEO_OPS_PROBE_SURVIVAL_OK");

            // 18) fishing: cast rod at a water source, observe fishing_bobber entity, reel in.
            JsonObject fishState = awaitPlayerStateJson(client, source, deadline);
            int fishX = (int) Math.floor(fishState.get("x").getAsDouble());
            // Put the water source at feet level (the surface one block below the eye): the
            // previous y-1 hole placed the bobber above the water block, so vanilla never
            // started the bite timer (biting stayed false for the whole wait).
            int fishY = (int) Math.floor(fishState.get("y").getAsDouble());
            int fishZ = (int) Math.floor(fishState.get("z").getAsDouble()) + 2;
            System.out.println("GEO_OPS_PROBE_FISH_READY x=" + fishX + " y=" + fishY + " z=" + fishZ);
            drainTicks(client, source, 20, deadline);
            requestBlocks(client, source, "ops-fish-water", fishX, fishY, fishZ, fishX, fishY, fishZ, deadline);
            if (!"minecraft:water".equals(source.blockIdAt(fishX, fishY, fishZ))) {
                System.err.println("GEO_OPS_PROBE_FAILED fishing water missing: " + source.blockIdAt(fishX, fishY, fishZ));
                return 1;
            }
            int rodSlot = awaitHotbarItem(client, source, "minecraft:fishing_rod", deadline);
            if (rodSlot < 0) {
                System.err.println("GEO_OPS_PROBE_FAILED fishing_rod missing from hotbar");
                return 1;
            }
            selectSlot(client, rodSlot);
            drainTicks(client, source, 6, deadline);
            PlayerState fishOrigin = awaitPlayerState(client, source, deadline);
            if (fishOrigin == null) fishOrigin = start;
            double fdx = fishX + 0.5 - fishOrigin.x();
            double fdy = fishY + 0.5 - (fishOrigin.y() + 1.62);
            double fdz = fishZ + 0.5 - fishOrigin.z();
            float fishYaw = (float) (Math.toDegrees(Math.atan2(fdz, fdx)) - 90.0);
            float fishPitch = (float) (-Math.toDegrees(Math.atan2(fdy, Math.hypot(fdx, fdz))));
            client.send(BridgeClient.setLook(fishYaw, fishPitch));
            drainTicks(client, source, 22, deadline);
            JsonObject fishUse = BridgeClient.message("action_use");
            fishUse.addProperty("hand", "main");
            client.send(fishUse);
            drainTicks(client, source, 16, deadline);
            long bobberDeadline = System.currentTimeMillis() + 10000L;
            long bobberId = -1;
            while (System.currentTimeMillis() < bobberDeadline && bobberId < 0) {
                JsonObject entities = requestEntities(client, source, "ops-fish", 8, bobberDeadline);
                if (entities != null) {
                    for (var element : entities.getAsJsonArray("entities")) {
                        JsonObject entity = element.getAsJsonObject();
                        if ("minecraft:fishing_bobber".equals(entity.get("type").getAsString())) {
                            bobberId = entity.get("entityId").getAsLong();
                            break;
                        }
                    }
                }
                if (bobberId < 0) drainTicks(client, source, 8, bobberDeadline);
            }
            boolean castOk = bobberId >= 0;
            System.out.println("GEO_OPS_PROBE_FISH_CAST bobberId=" + bobberId + " ok=" + castOk);
            if (!castOk) {
                System.err.println("GEO_OPS_PROBE_FAILED fishing bobber entity was not observed");
                return 1;
            }
            boolean fishBiteOptIn = "1".equals(System.getenv("MCAI_OPS_FISH_BITE"));
            if (fishBiteOptIn) {
                long biteStart = System.currentTimeMillis();
                long biteDeadline = Math.min(deadline, biteStart + 45000L);
                boolean biteSeen = false;
                boolean openWaterSeen = false;
                boolean inWaterSeen = false;
                String bobberInfo = "";
                double lastBobberX = Double.NaN, lastBobberY = Double.NaN, lastBobberZ = Double.NaN;
                boolean haveBobberPos = false;
                int lastNibble = -1;
                int lastTimeUntilHooked = -1;
                while (System.currentTimeMillis() < biteDeadline && !biteSeen) {
                    JsonObject ents = requestEntities(client, source, "ops-fish-bite", 8, biteDeadline);
                    if (ents != null) {
                        for (var element : ents.getAsJsonArray("entities")) {
                            JsonObject e = element.getAsJsonObject();
                            if (!"minecraft:fishing_bobber".equals(e.get("type").getAsString())) continue;
                            if (e.has("bobberBiting") && e.get("bobberBiting").getAsBoolean()) biteSeen = true;
                            if (e.has("bobberOpenWater") && e.get("bobberOpenWater").getAsBoolean()) openWaterSeen = true;
                            if (e.has("bobberNibble")) lastNibble = e.get("bobberNibble").getAsInt();
                            if (e.has("bobberTimeUntilHooked")) {
                                lastTimeUntilHooked = e.get("bobberTimeUntilHooked").getAsInt();
                            }
                            if (e.has("bobberInWater")) {
                                inWaterSeen = e.get("bobberInWater").getAsBoolean();
                            }
                            if (e.has("x")) {
                                lastBobberX = e.get("x").getAsDouble();
                                lastBobberY = e.get("y").getAsDouble();
                                lastBobberZ = e.get("z").getAsDouble();
                                haveBobberPos = true;
                            }
                        }
                    }
                    if (!biteSeen) drainTicks(client, source, 4, biteDeadline);
                }
                if (haveBobberPos) {
                    int bbx = (int) Math.floor(lastBobberX);
                    int bby = (int) Math.floor(lastBobberY);
                    int bbz = (int) Math.floor(lastBobberZ);
                    requestBlocks(client, source, "ops-fish-bobber-final", bbx, bby, bbz,
                            bbx, bby, bbz, deadline);
                    bobberInfo = String.format(java.util.Locale.ROOT, "pos=%.3f,%.3f,%.3f",
                            lastBobberX, lastBobberY, lastBobberZ) + " blockAt=" + source.blockIdAt(bbx, bby, bbz);
                }
                long waited = System.currentTimeMillis() - biteStart;
                System.out.println("GEO_OPS_PROBE_FISH_BITE biting=" + biteSeen + " openWater="
                        + openWaterSeen + " inWater=" + inWaterSeen + " bobber=" + bobberInfo
                        + " nibble=" + lastNibble + " timeUntilHooked="
                        + lastTimeUntilHooked + " waitedMs=" + waited + " ok=" + biteSeen);
                if (!biteSeen) {
                    System.err.println("GEO_OPS_PROBE_FAILED fishing bobber never reported biting");
                    return 1;
                }
                System.out.println("GEO_OPS_PROBE_FISH_BITE_OK");
            }
            JsonObject reelUse = BridgeClient.message("action_use");
            reelUse.addProperty("hand", "main");
            client.send(reelUse);
            drainTicks(client, source, 20, deadline);
            JsonObject afterReel = requestEntities(client, source, "ops-fish-reel", 8, deadline);
            boolean bobberGone = afterReel != null;
            if (afterReel != null) {
                for (var element : afterReel.getAsJsonArray("entities")) {
                    if ("minecraft:fishing_bobber".equals(element.getAsJsonObject().get("type").getAsString())) {
                        bobberGone = false;
                        break;
                    }
                }
            }
            System.out.println("GEO_OPS_PROBE_FISH_REEL bobberGone=" + bobberGone + " ok=" + bobberGone);
            if (!bobberGone) {
                System.err.println("GEO_OPS_PROBE_FAILED fishing bobber still present after reel");
                return 1;
            }
            System.out.println("GEO_OPS_PROBE_FISH_OK");

            // 19) enchanting table: real enchantOptions + click_menu_button + enchantments component.
            // Use the current player position: earlier phases (minecart tp / air / fishing) can move
            // the player far from the initial spawn, so blocks near (bx,by,bz) may be out of reach.
            JsonObject enchantAnchor = awaitPlayerStateJson(client, source, deadline);
            int enchantX = (int) Math.floor(enchantAnchor.get("x").getAsDouble()) + 2;
            int enchantY = (int) Math.floor(enchantAnchor.get("y").getAsDouble());
            int enchantZ = (int) Math.floor(enchantAnchor.get("z").getAsDouble());
            System.out.println("GEO_OPS_PROBE_ENCHANT_READY x=" + enchantX + " y=" + enchantY + " z=" + enchantZ);
            drainTicks(client, source, 25, deadline);
            requestBlocks(client, source, "ops-enchant-block", enchantX, enchantY, enchantZ, enchantX, enchantY, enchantZ, deadline);
            if (!"minecraft:enchanting_table".equals(source.blockIdAt(enchantX, enchantY, enchantZ))) {
                System.err.println("GEO_OPS_PROBE_FAILED enchanting table missing: " + source.blockIdAt(enchantX, enchantY, enchantZ));
                return 1;
            }
            JsonObject enchantMenu = openBlockScreen(client, source, enchantX, enchantY, enchantZ, 38, deadline);
            if (enchantMenu == null) {
                System.err.println("GEO_OPS_PROBE_FAILED enchanting screen did not open");
                return 1;
            }
            JsonObject enchantItems = awaitContainerItem(client, source, "ops-enchant-items", "minecraft:diamond_sword", deadline);
            if (enchantItems == null) {
                System.err.println("GEO_OPS_PROBE_FAILED diamond_sword/lapis not supplied for enchanting");
                return 1;
            }
            int swordSlot = findContainerSlot(enchantItems, "minecraft:diamond_sword");
            int lapisSlot = findContainerSlot(enchantItems, "minecraft:lapis_lazuli");
            if (swordSlot < 0 || lapisSlot < 0) {
                System.err.println("GEO_OPS_PROBE_FAILED enchanting inputs missing");
                return 1;
            }
            moveSlot(client, swordSlot, 0);
            drainTicks(client, source, 6, deadline);
            JsonObject enchantAfterSword = requestContainer(client, source, "ops-enchant-sword", deadline);
            int lapisSlot2 = findContainerSlot(enchantAfterSword, "minecraft:lapis_lazuli");
            moveSlot(client, lapisSlot2, 1);
            drainTicks(client, source, 8, deadline);
            JsonObject enchantLoaded = requestContainer(client, source, "ops-enchant-loaded", deadline);
            JsonArray enchantOptions = enchantLoaded != null && enchantLoaded.has("enchantOptions")
                    ? enchantLoaded.getAsJsonArray("enchantOptions") : null;
            boolean hasOptions = enchantOptions != null && enchantOptions.size() > 0;
            int optionButton = -1;
            String optionId = "";
            for (int i = 0; enchantOptions != null && i < enchantOptions.size(); i++) {
                JsonObject opt = enchantOptions.get(i).getAsJsonObject();
                String id = opt.has("enchantmentId") ? opt.get("enchantmentId").getAsString() : "";
                if (opt.get("levelCost").getAsInt() > 0 && !id.isEmpty()) {
                    optionButton = opt.get("slot").getAsInt();
                    optionId = id;
                    break;
                }
            }
            System.out.println("GEO_OPS_PROBE_ENCHANT_OPTIONS count=" + (enchantOptions == null ? 0 : enchantOptions.size())
                    + " button=" + optionButton + " enchantment=" + optionId + " ok=" + (hasOptions && optionButton >= 0));
            if (!hasOptions || optionButton < 0) {
                System.err.println("GEO_OPS_PROBE_FAILED enchantOptions missing/empty enchantmentId");
                return 1;
            }
            JsonObject enchantXpState = awaitPlayerStateJson(client, source, deadline);
            System.out.println("GEO_OPS_PROBE_ENCHANT_XP level=" + enchantXpState.get("experienceLevel")
                    + " progress=" + enchantXpState.get("experienceProgress")
                    + " optionCost=" + (enchantOptions == null ? -1 : enchantOptions.get(optionButton).getAsJsonObject().get("levelCost").getAsInt()));
            JsonObject enchantBeforeClick = requestContainer(client, source, "ops-enchant-before-click", deadline);
            JsonObject beforeSlot0 = null;
            if (enchantBeforeClick != null) {
                for (var element : enchantBeforeClick.getAsJsonArray("slots")) {
                    JsonObject slot = element.getAsJsonObject();
                    if (slot.get("slot").getAsInt() == 0) { beforeSlot0 = slot; break; }
                }
            }
            System.out.println("GEO_OPS_PROBE_ENCHANT_INPUT slot0=" + (beforeSlot0 == null ? "empty" : beforeSlot0.toString()));
            JsonObject enchantClick = BridgeClient.message("click_menu_button");
            enchantClick.addProperty("requestId", "ops-enchant-click");
            enchantClick.addProperty("buttonId", optionButton);
            client.send(enchantClick);
            JsonObject enchantClickResult = awaitTerminalAction(client, source, "ops-enchant-click", deadline);
            JsonObject enchantDone = null;
            JsonObject enchMap = null;
            for (int attempt = 0; attempt < 20; attempt++) {
                drainTicks(client, source, 8, deadline);
                enchantDone = requestContainer(client, source, "ops-enchant-done-" + attempt, deadline);
                JsonObject swordComponents = containerSlotComponents(enchantDone, 0);
                enchMap = swordComponents != null && swordComponents.has("enchantments")
                        ? swordComponents.getAsJsonObject("enchantments") : null;
                if (enchMap != null && enchMap.size() > 0) break;
            }
            String doneSlot0 = "empty";
            if (enchantDone != null) {
                for (var element : enchantDone.getAsJsonArray("slots")) {
                    JsonObject slot = element.getAsJsonObject();
                    if (slot.get("slot").getAsInt() == 0) { doneSlot0 = slot.toString(); break; }
                }
            }
            System.out.println("GEO_OPS_PROBE_ENCHANT_DONE slot0=" + doneSlot0 + " enchanted=" + (enchMap == null ? 0 : enchMap.size())
                    + " snapshot=" + (enchantDone == null ? "null" : enchantDone.toString()));
            if (enchMap == null) enchMap = new JsonObject();
            boolean enchantOk = enchantClickResult != null
                    && "COMPLETED".equals(enchantClickResult.get("status").getAsString())
                    && enchMap != null && enchMap.size() > 0;
            System.out.println("GEO_OPS_PROBE_ENCHANT_RESULT status="
                    + (enchantClickResult == null ? "null" : enchantClickResult.get("status").getAsString())
                    + " enchanted=" + (enchMap == null ? 0 : enchMap.size()) + " ok=" + enchantOk);
            if (!enchantOk) {
                System.err.println("GEO_OPS_PROBE_FAILED enchanting did not apply enchantment");
                return 1;
            }
            client.send(BridgeClient.message("close_screen"));
            if (!waitForScreen(client, source, false, deadline)) {
                System.err.println("GEO_OPS_PROBE_FAILED enchanting screen did not close");
                return 1;
            }
            System.out.println("GEO_OPS_PROBE_ENCHANT_OK");

            // 20) anvil: anvil_rename packet + output customName component.
            JsonObject anvilAnchor = awaitPlayerStateJson(client, source, deadline);
            int anvilX = (int) Math.floor(anvilAnchor.get("x").getAsDouble()) + 2;
            int anvilY = (int) Math.floor(anvilAnchor.get("y").getAsDouble());
            int anvilZ = (int) Math.floor(anvilAnchor.get("z").getAsDouble()) + 2;
            System.out.println("GEO_OPS_PROBE_ANVIL_READY x=" + anvilX + " y=" + anvilY + " z=" + anvilZ);
            drainTicks(client, source, 25, deadline);
            requestBlocks(client, source, "ops-anvil-block", anvilX, anvilY, anvilZ, anvilX, anvilY, anvilZ, deadline);
            if (!"minecraft:anvil".equals(source.blockIdAt(anvilX, anvilY, anvilZ))) {
                System.err.println("GEO_OPS_PROBE_FAILED anvil missing: " + source.blockIdAt(anvilX, anvilY, anvilZ));
                return 1;
            }
            JsonObject anvilMenu = openBlockScreen(client, source, anvilX, anvilY, anvilZ, 39, deadline);
            if (anvilMenu == null) {
                System.err.println("GEO_OPS_PROBE_FAILED anvil screen did not open");
                return 1;
            }
            JsonObject anvilItems = awaitContainerItem(client, source, "ops-anvil-items", "minecraft:diamond_sword", deadline);
            if (anvilItems == null) {
                System.err.println("GEO_OPS_PROBE_FAILED sword not supplied for anvil");
                return 1;
            }
            int anvilSwordSlot = findContainerSlot(anvilItems, "minecraft:diamond_sword");
            moveSlot(client, anvilSwordSlot, 0);
            drainTicks(client, source, 6, deadline);
            JsonObject anvilRename = BridgeClient.message("anvil_rename");
            anvilRename.addProperty("requestId", "ops-anvil-rename");
            anvilRename.addProperty("text", "McAiBlade");
            client.send(anvilRename);
            JsonObject anvilRenameResult = awaitTerminalAction(client, source, "ops-anvil-rename", deadline);
            drainTicks(client, source, 10, deadline);
            JsonObject anvilOutputMenu = requestContainer(client, source, "ops-anvil-output", deadline);
            String outputItem = containerSlotItem(anvilOutputMenu, 2);
            int outputCount = containerSlotCount(anvilOutputMenu, 2);
            boolean anvilResultOk = anvilRenameResult != null
                    && "COMPLETED".equals(anvilRenameResult.get("status").getAsString())
                    && outputCount > 0 && "minecraft:diamond_sword".equals(outputItem);
            if (!anvilResultOk) {
                System.out.println("GEO_OPS_PROBE_ANVIL_RESULT status="
                        + (anvilRenameResult == null ? "null" : anvilRenameResult.get("status").getAsString())
                        + " output=" + outputItem + " count=" + outputCount + " ok=false");
                System.err.println("GEO_OPS_PROBE_FAILED anvil rename output missing");
                return 1;
            }
            clickSlot(client, 2, 0, "QUICK_MOVE");
            drainTicks(client, source, 10, deadline);
            JsonObject anvilAfterTake = requestContainer(client, source, "ops-anvil-taken", deadline);
            boolean customNameOk = false;
            for (var element : anvilAfterTake.getAsJsonArray("slots")) {
                JsonObject slot = element.getAsJsonObject();
                JsonObject comps = slot.has("components") && slot.get("components").isJsonObject()
                        ? slot.getAsJsonObject("components") : null;
                if ("minecraft:diamond_sword".equals(slot.get("itemId").getAsString())
                        && comps != null && comps.has("customName")
                        && "McAiBlade".equals(comps.get("customName").getAsString())) {
                    customNameOk = true;
                }
            }
            System.out.println("GEO_OPS_PROBE_ANVIL_RESULT status="
                    + anvilRenameResult.get("status").getAsString() + " customName=" + customNameOk
                    + " ok=" + customNameOk);
            if (!customNameOk) {
                System.err.println("GEO_OPS_PROBE_FAILED anvil customName not observed");
                return 1;
            }
            client.send(BridgeClient.message("close_screen"));
            if (!waitForScreen(client, source, false, deadline)) {
                System.err.println("GEO_OPS_PROBE_FAILED anvil screen did not close");
                return 1;
            }
            System.out.println("GEO_OPS_PROBE_ANVIL_OK");

            // 21) bow: charged action_use_hold -> arrow entity + arrow consumed + bow durability.
            JsonObject bowAnchor = awaitPlayerStateJson(client, source, deadline);
            System.out.println("GEO_OPS_PROBE_BOW_READY x=" + bowAnchor.get("x") + " y=" + bowAnchor.get("y")
                    + " z=" + bowAnchor.get("z"));
            drainTicks(client, source, 25, deadline);
            int bowSlot = awaitHotbarItem(client, source, "minecraft:bow", deadline);
            if (bowSlot < 0) {
                System.err.println("GEO_OPS_PROBE_FAILED bow missing from hotbar");
                return 1;
            }
            selectSlot(client, bowSlot);
            drainTicks(client, source, 6, deadline);
            Map<String, Integer> bowBefore = requestInventory(client, source, "ops-bow-before", deadline);
            client.send(BridgeClient.setLook(0f, -10f));
            drainTicks(client, source, 6, deadline);
            JsonObject bowHold = BridgeClient.message("action_use_hold");
            bowHold.addProperty("hand", "main");
            bowHold.addProperty("ticks", 45);
            bowHold.addProperty("requestId", "ops-bow-hold");
            client.send(bowHold);
            JsonObject bowHoldResult = awaitTerminalAction(client, source, "ops-bow-hold", deadline);
            boolean arrowSeen = false;
            long arrowId = -1;
            // The arrow can hit a nearby entity/block and despawn before a single post-drain
            // snapshot; poll immediately and repeatedly over a wider radius (64) so 26.3
            // does not miss a real arrow entity because of sampling/timing.
            for (int attempt = 0; attempt < 10 && !arrowSeen; attempt++) {
                if (attempt > 0) drainTicks(client, source, 2, deadline);
                JsonObject bowEntities = requestEntities(client, source, "ops-bow-arrows-" + attempt, 64, deadline);
                if (bowEntities != null) {
                    for (var element : bowEntities.getAsJsonArray("entities")) {
                        JsonObject entity = element.getAsJsonObject();
                        if ("minecraft:arrow".equals(entity.get("type").getAsString())) {
                            arrowSeen = true;
                            arrowId = entity.get("entityId").getAsLong();
                            break;
                        }
                    }
                }
            }
            drainTicks(client, source, 8, deadline);
            Map<String, Integer> bowAfter = requestInventory(client, source, "ops-bow-after", deadline);
            int arrowsBefore = bowBefore.getOrDefault("minecraft:arrow", 0);
            int arrowsAfter = bowAfter.getOrDefault("minecraft:arrow", 0);
            if (!arrowSeen && arrowsAfter == arrowsBefore) {
                // 1.21.1 server can lag across start/release and ignore the release (no arrow, no
                // consume, no bow damage). Retry the same real charged shot once; verification
                // still requires an observed arrow + consumed arrow + bow damage.
                System.out.println("GEO_OPS_PROBE_BOW_RETRY reason=no_arrow_no_consume");
                JsonObject bowRetry = BridgeClient.message("action_use_hold");
                bowRetry.addProperty("hand", "main");
                bowRetry.addProperty("ticks", 45);
                bowRetry.addProperty("requestId", "ops-bow-hold-2");
                client.send(bowRetry);
                JsonObject bowRetryResult = awaitTerminalAction(client, source, "ops-bow-hold-2", deadline);
                if (bowRetryResult != null) bowHoldResult = bowRetryResult;
                for (int attempt = 0; attempt < 10 && !arrowSeen; attempt++) {
                    if (attempt > 0) drainTicks(client, source, 2, deadline);
                    JsonObject bowEntities = requestEntities(client, source, "ops-bow-arrows-r" + attempt, 64, deadline);
                    if (bowEntities != null) {
                        for (var element : bowEntities.getAsJsonArray("entities")) {
                            JsonObject entity = element.getAsJsonObject();
                            if ("minecraft:arrow".equals(entity.get("type").getAsString())) {
                                arrowSeen = true;
                                arrowId = entity.get("entityId").getAsLong();
                                break;
                            }
                        }
                    }
                }
                drainTicks(client, source, 8, deadline);
                bowAfter = requestInventory(client, source, "ops-bow-after-r", deadline);
                arrowsAfter = bowAfter.getOrDefault("minecraft:arrow", 0);
            }
            JsonObject bowInv = null;
            int bowDamage = 0;
            int bowMax = 0;
            for (int attempt = 0; attempt < 10; attempt++) {
                if (attempt > 0) drainTicks(client, source, 4, deadline);
                bowInv = requestInventoryMessage(client, source, "ops-bow-components-" + attempt, deadline);
                bowDamage = 0;
                bowMax = 0;
                if (bowInv != null) {
                    for (var element : bowInv.getAsJsonArray("slots")) {
                        JsonObject slot = element.getAsJsonObject();
                        if ("minecraft:bow".equals(slot.get("itemId").getAsString())) {
                            if (slot.has("components") && slot.get("components").isJsonObject()) {
                                JsonObject comps = slot.getAsJsonObject("components");
                                if (comps.has("damage")) bowDamage = comps.get("damage").getAsInt();
                                if (comps.has("maxDamage")) bowMax = comps.get("maxDamage").getAsInt();
                            }
                            break;
                        }
                    }
                }
                if (bowDamage > 0) break;
            }
            if (bowDamage <= 0) {
                System.out.println("GEO_OPS_PROBE_BOW_INV snapshot=" + (bowInv == null ? "null" : bowInv.toString()));
            }
            boolean bowOk = bowHoldResult != null && "COMPLETED".equals(bowHoldResult.get("status").getAsString())
                    && arrowSeen && arrowsAfter < arrowsBefore && bowDamage > 0;
            System.out.println("GEO_OPS_PROBE_BOW_RESULT status="
                    + (bowHoldResult == null ? "null" : bowHoldResult.get("status").getAsString())
                    + " arrowSeen=" + arrowSeen + " arrowId=" + arrowId
                    + " arrows=" + arrowsBefore + "->" + arrowsAfter
                    + " bowDamage=" + bowDamage + "/" + bowMax + " ok=" + bowOk);
            if (!bowOk) {
                System.err.println("GEO_OPS_PROBE_FAILED bow shot did not produce real arrow/durability change");
                return 1;
            }
            System.out.println("GEO_OPS_PROBE_BOW_OK");

            // 22) golden apple: consumption applies real absorption/regeneration effect.
            JsonObject appleAnchor = awaitPlayerStateJson(client, source, deadline);
            System.out.println("GEO_OPS_PROBE_APPLE_READY x=" + appleAnchor.get("x") + " y=" + appleAnchor.get("y")
                    + " z=" + appleAnchor.get("z"));
            drainTicks(client, source, 25, deadline);
            int appleSlot = awaitHotbarItem(client, source, "minecraft:golden_apple", deadline);
            if (appleSlot < 0) {
                System.err.println("GEO_OPS_PROBE_FAILED golden_apple missing from hotbar");
                return 1;
            }
            selectSlot(client, appleSlot);
            drainTicks(client, source, 7, deadline);
            JsonObject appleUse = BridgeClient.message("action_use_hold");
            appleUse.addProperty("hand", "main");
            appleUse.addProperty("ticks", 40);
            appleUse.addProperty("requestId", "ops-apple-use");
            client.send(appleUse);
            JsonObject appleResult = awaitTerminalAction(client, source, "ops-apple-use", deadline);
            drainTicks(client, source, 20, deadline);
            JsonObject appleState = awaitPlayerStateJson(client, source, deadline);
            boolean absorption = false;
            boolean regeneration = false;
            if (appleState.has("effects")) {
                for (var element : appleState.getAsJsonArray("effects")) {
                    JsonObject effect = element.getAsJsonObject();
                    String id = effect.has("effect") ? effect.get("effect").getAsString() : "";
                    if ("minecraft:absorption".equals(id)) absorption = true;
                    if ("minecraft:regeneration".equals(id)) regeneration = true;
                }
            }
            Map<String, Integer> appleAfter = requestInventory(client, source, "ops-apple-after", deadline);
            boolean appleOk = appleResult != null && "COMPLETED".equals(appleResult.get("status").getAsString())
                    && (absorption || regeneration)
                    && appleAfter.getOrDefault("minecraft:golden_apple", 0) == 0;
            System.out.println("GEO_OPS_PROBE_APPLE_RESULT status="
                    + (appleResult == null ? "null" : appleResult.get("status").getAsString())
                    + " absorption=" + absorption + " regeneration=" + regeneration
                    + " remaining=" + appleAfter.getOrDefault("minecraft:golden_apple", 0) + " ok=" + appleOk);
            if (!appleOk) {
                System.err.println("GEO_OPS_PROBE_FAILED golden apple did not apply effect/consume item");
                return 1;
            }
            System.out.println("GEO_OPS_PROBE_APPLE_OK");

            // Opt-in phases below can start after the base --place budget was mostly consumed
            // by slower versions (1.21.1); give them a fresh window so waits/summons are not
            // skipped by an already-expired deadline.
            deadline = Math.max(deadline, System.currentTimeMillis() + 120000L);
            // 23) player.experience observation: real XP level change + operation_request.
            JsonObject xpBefore = awaitPlayerStateJson(client, source, deadline);
            int levelBefore = xpBefore.has("experienceLevel") ? xpBefore.get("experienceLevel").getAsInt() : -1;
            System.out.println("GEO_OPS_PROBE_XP_READY x=" + xpBefore.get("x") + " y=" + xpBefore.get("y")
                    + " z=" + xpBefore.get("z") + " levelBefore=" + levelBefore);
            long xpWait = Math.min(deadline, System.currentTimeMillis() + 8000L);
            int levelAfter = levelBefore;
            while (System.currentTimeMillis() < xpWait && levelAfter <= levelBefore) {
                JsonObject st = awaitPlayerStateJson(client, source, xpWait);
                if (st.has("experienceLevel")) levelAfter = st.get("experienceLevel").getAsInt();
            }
            JsonObject xpOp = BridgeClient.message("operation_request");
            xpOp.addProperty("requestId", "ops-xp");
            xpOp.addProperty("operation", "player.experience");
            xpOp.add("arguments", new JsonObject());
            client.send(xpOp);
            JsonObject xpResult = awaitMessage(client, source, "operation_result", "ops-xp", deadline);
            JsonObject xpObs = xpResult != null && xpResult.has("observation")
                    && xpResult.get("observation").isJsonObject() ? xpResult.getAsJsonObject("observation") : null;
            int observedLevel = xpObs != null && xpObs.has("experienceLevel") ? xpObs.get("experienceLevel").getAsInt() : -1;
            boolean xpOk = levelBefore >= 0 && levelAfter > levelBefore && xpResult != null
                    && "VERIFIED".equals(xpResult.get("state").getAsString()) && observedLevel == levelAfter;
            System.out.println("GEO_OPS_PROBE_XP_RESULT level=" + levelBefore + "->" + levelAfter
                    + " observed=" + observedLevel + " ok=" + xpOk);
            if (!xpOk) {
                System.err.println("GEO_OPS_PROBE_FAILED player.experience fields/operation mismatch");
                return 1;
            }
            System.out.println("GEO_OPS_PROBE_XP_OK");

            // 24) game.mode: operator permission + command path + real player_state.gameMode change.
            System.out.println("GEO_OPS_PROBE_GAMEMODE_READY");
            drainTicks(client, source, 25, deadline);
            JsonObject gmCreative = BridgeClient.message("game.mode");
            gmCreative.addProperty("mode", "creative");
            gmCreative.addProperty("requestId", "ops-gm-c");
            client.send(gmCreative);
            JsonObject gmCreativeResult = awaitTerminalAction(client, source, "ops-gm-c", deadline);
            boolean creativeSeen = false;
            long gmDeadline = Math.min(deadline, System.currentTimeMillis() + 8000L);
            while (System.currentTimeMillis() < gmDeadline && !creativeSeen) {
                JsonObject st = awaitPlayerStateJson(client, source, gmDeadline);
                if (st.has("gameMode") && "creative".equals(st.get("gameMode").getAsString())) creativeSeen = true;
            }
            JsonObject gmSurvival = BridgeClient.message("game.mode");
            gmSurvival.addProperty("mode", "survival");
            gmSurvival.addProperty("requestId", "ops-gm-s");
            client.send(gmSurvival);
            JsonObject gmSurvivalResult = awaitTerminalAction(client, source, "ops-gm-s", deadline);
            boolean survivalSeen = false;
            long gmDeadline2 = Math.min(deadline, System.currentTimeMillis() + 8000L);
            while (System.currentTimeMillis() < gmDeadline2 && !survivalSeen) {
                JsonObject st = awaitPlayerStateJson(client, source, gmDeadline2);
                if (st.has("gameMode") && "survival".equals(st.get("gameMode").getAsString())) survivalSeen = true;
            }
            boolean gmOk = gmCreativeResult != null && "COMPLETED".equals(gmCreativeResult.get("status").getAsString())
                    && gmSurvivalResult != null && "COMPLETED".equals(gmSurvivalResult.get("status").getAsString())
                    && creativeSeen && survivalSeen;
            System.out.println("GEO_OPS_PROBE_GAMEMODE_RESULT creative=" + creativeSeen + " survival=" + survivalSeen
                    + " ok=" + gmOk);
            if (!gmOk) {
                System.err.println("GEO_OPS_PROBE_FAILED game.mode did not change real player_state.gameMode");
                return 1;
            }
            System.out.println("GEO_OPS_PROBE_GAMEMODE_OK");

            // 25) shield.block: hold shield and observe real blocking state during hold.
            System.out.println("GEO_OPS_PROBE_SHIELD_READY x=" + xpBefore.get("x") + " y=" + xpBefore.get("y")
                    + " z=" + xpBefore.get("z"));
            drainTicks(client, source, 25, deadline);
            int shieldSlot = awaitHotbarItem(client, source, "minecraft:shield", deadline);
            if (shieldSlot < 0) {
                System.err.println("GEO_OPS_PROBE_FAILED shield missing from hotbar");
                return 1;
            }
            selectSlot(client, shieldSlot);
            drainTicks(client, source, 6, deadline);
            JsonObject shieldUse = BridgeClient.message("shield.block");
            shieldUse.addProperty("ticks", 30);
            shieldUse.addProperty("hand", "main");
            shieldUse.addProperty("requestId", "ops-shield");
            client.send(shieldUse);
            boolean blockingSeen = false;
            JsonObject shieldTerminal = null;
            long shieldWait = Math.min(deadline, System.currentTimeMillis() + 12000L);
            while (System.currentTimeMillis() < shieldWait) {
                JsonObject m = client.read();
                if (m == null) throw new java.io.IOException("bridge closed while waiting for shield result");
                source.apply(m);
                if ("player_state".equals(m.get("type").getAsString()) && m.has("blocking")
                        && m.get("blocking").getAsBoolean()) {
                    blockingSeen = true;
                }
                if ("action_result".equals(m.get("type").getAsString())
                        && "ops-shield".equals(m.get("requestId").getAsString())) {
                    String st = m.get("status").getAsString();
                    if ("COMPLETED".equals(st) || "FAILED".equals(st) || "REJECTED".equals(st)) {
                        shieldTerminal = m;
                        break;
                    }
                }
            }
            drainTicks(client, source, 8, deadline);
            JsonObject shieldAfter = awaitPlayerStateJson(client, source, deadline);
            boolean blockingAfter = shieldAfter.has("blocking") && shieldAfter.get("blocking").getAsBoolean();
            boolean shieldOk = shieldTerminal != null && "COMPLETED".equals(shieldTerminal.get("status").getAsString())
                    && blockingSeen && !blockingAfter;
            System.out.println("GEO_OPS_PROBE_SHIELD_RESULT status="
                    + (shieldTerminal == null ? "null" : shieldTerminal.get("status").getAsString())
                    + " blockingSeen=" + blockingSeen + " blockingAfter=" + blockingAfter + " ok=" + shieldOk);
            if (!shieldOk) {
                System.err.println("GEO_OPS_PROBE_FAILED shield did not enter/exit real blocking state");
                return 1;
            }
            System.out.println("GEO_OPS_PROBE_SHIELD_OK");

            // 26) player.respawn last: server kills player, agent requests vanilla respawn, verify state.
            System.out.println("GEO_OPS_PROBE_RESPAWN_READY");
            drainTicks(client, source, 20, deadline);
            boolean deadSeen = false;
            long deathWait = Math.min(deadline, System.currentTimeMillis() + 8000L);
            while (System.currentTimeMillis() < deathWait && !deadSeen) {
                JsonObject st = awaitPlayerStateJson(client, source, deathWait);
                String screen = st.has("screen") ? st.get("screen").getAsString() : "";
                float health = st.has("health") ? st.get("health").getAsFloat() : 20f;
                if (screen.contains("DeathScreen") || health <= 0f) deadSeen = true;
            }
            if (!deadSeen) {
                System.err.println("GEO_OPS_PROBE_FAILED player death screen did not appear");
                return 1;
            }
            JsonObject respawn = BridgeClient.message("player.respawn");
            respawn.addProperty("requestId", "ops-respawn");
            client.send(respawn);
            JsonObject respawnResult = awaitTerminalAction(client, source, "ops-respawn", deadline);
            boolean respawnAlive = false;
            long respawnWait = Math.min(deadline, System.currentTimeMillis() + 10000L);
            while (System.currentTimeMillis() < respawnWait && !respawnAlive) {
                JsonObject st = awaitPlayerStateJson(client, source, respawnWait);
                String screen = st.has("screen") ? st.get("screen").getAsString() : "";
                boolean controllable = st.has("controllable") && st.get("controllable").getAsBoolean();
                float health = st.has("health") ? st.get("health").getAsFloat() : 0f;
                if (screen.isEmpty() && controllable && health > 0f) respawnAlive = true;
            }
            boolean respawnOk = respawnResult != null
                    && "COMPLETED".equals(respawnResult.get("status").getAsString()) && respawnAlive;
            System.out.println("GEO_OPS_PROBE_RESPAWN_RESULT status="
                    + (respawnResult == null ? "null" : respawnResult.get("status").getAsString())
                    + " alive=" + respawnAlive + " ok=" + respawnOk);
            if (!respawnOk) {
                System.err.println("GEO_OPS_PROBE_FAILED respawn did not recover controllable alive player");
                return 1;
            }
            System.out.println("GEO_OPS_PROBE_RESPAWN_OK");

            // 27) opt-in villager trade: open merchant menu, read offers, select offer 0, real delta.
            if (System.getenv("MCAI_OPS_VILLAGER") == null) {
                System.out.println("GEO_OPS_PROBE_VILLAGER_SKIPPED reason=opt_in");
            } else {
                JsonObject vState = awaitPlayerStateJson(client, source, deadline);
                System.out.println("GEO_OPS_PROBE_VILLAGER_READY x=" + vState.get("x") + " y=" + vState.get("y")
                        + " z=" + vState.get("z"));
                drainTicks(client, source, 25, deadline);
                deadline = Math.max(deadline, System.currentTimeMillis() + 60000L);
                long villagerId = -1;
                long vDeadline = System.currentTimeMillis() + 15000L;
                int vScan = 0;
                while (System.currentTimeMillis() < vDeadline && villagerId < 0) {
                    JsonObject ents = requestEntitiesDebug(client, source, "ops-villager", 64, vDeadline);
                    if (ents != null) {
                        StringBuilder types = new StringBuilder();
                        for (var element : ents.getAsJsonArray("entities")) {
                            JsonObject e = element.getAsJsonObject();
                            String et = e.get("type").getAsString();
                            if (vScan < 6 && !"minecraft:item".equals(et)
                                    && !"minecraft:experience_orb".equals(et)) {
                                types.append(et).append('@')
                                        .append(String.format(java.util.Locale.ROOT, "%.1f,%.1f",
                                                e.get("x").getAsDouble(), e.get("z").getAsDouble())).append(' ');
                            }
                            if (et.endsWith(":villager") || "minecraft:villager".equals(et)) {
                                villagerId = e.get("entityId").getAsLong();
                                break;
                            }
                        }
                        if (vScan < 6) {
                            System.out.println("GEO_OPS_PROBE_VILLAGER_SCAN count=" + ents.getAsJsonArray("entities").size()
                                    + " types=" + types);
                            vScan++;
                        }
                    }
                    if (villagerId < 0) drainTicks(client, source, 8, vDeadline);
                }
                if (villagerId < 0) {
                    System.err.println("GEO_OPS_PROBE_FAILED villager missing for trading probe");
                    return 1;
                }
                interactEntity(client, source, villagerId, deadline);
                drainTicks(client, source, 15, deadline);
                JsonObject vt = BridgeClient.message("operation_request");
                vt.addProperty("requestId", "ops-villager-trades");
                vt.addProperty("operation", "villager.trades");
                vt.add("arguments", new JsonObject());
                client.send(vt);
                JsonObject vtResult = awaitMessage(client, source, "operation_result",
                        "ops-villager-trades", deadline);
                JsonObject vtObs = vtResult != null && vtResult.has("observation")
                        && vtResult.get("observation").isJsonObject()
                        ? vtResult.getAsJsonObject("observation") : null;
                int offers = vtObs != null && vtObs.has("offers")
                        ? vtObs.getAsJsonArray("offers").size() : 0;
                int level = vtObs != null && vtObs.has("villagerLevel")
                        ? vtObs.get("villagerLevel").getAsInt() : -1;
                System.out.println("GEO_OPS_PROBE_VILLAGER_TRADES status="
                        + (vtResult == null ? "null" : vtResult.get("state").getAsString())
                        + " offers=" + offers + " level=" + level);
                if (vtResult == null || offers <= 0) {
                    System.err.println("GEO_OPS_PROBE_FAILED villager.trades returned no offers");
                    return 1;
                }
                JsonObject trade = BridgeClient.message("trade.select");
                trade.addProperty("offerIndex", 0);
                trade.addProperty("requestId", "ops-trade-select");
                client.send(trade);
                JsonObject tradeResult = awaitTerminalAction(client, source, "ops-trade-select", deadline);
                boolean tradeOk = tradeResult != null
                        && "COMPLETED".equals(tradeResult.get("status").getAsString());
                int used = tradeResult != null && tradeResult.has("stateDelta")
                        && tradeResult.getAsJsonObject("stateDelta").has("tradesUsed")
                        ? tradeResult.getAsJsonObject("stateDelta").get("tradesUsed").getAsInt() : -1;
                System.out.println("GEO_OPS_PROBE_VILLAGER_TRADE_RESULT status="
                        + (tradeResult == null ? "null" : tradeResult.get("status").getAsString())
                        + " tradesUsed=" + used + " ok=" + tradeOk);
                if (!tradeOk) {
                    System.err.println("GEO_OPS_PROBE_FAILED trade.select did not complete");
                    return 1;
                }
                System.out.println("GEO_OPS_PROBE_VILLAGER_OK");
            }

            // 28) opt-in mount: tame/mount a real horse, verify passenger=true, then dismount.
            if (System.getenv("MCAI_OPS_MOUNT") == null) {
                System.out.println("GEO_OPS_PROBE_MOUNT_SKIPPED reason=opt_in");
            } else {
                JsonObject mState = awaitPlayerStateJson(client, source, deadline);
                System.out.println("GEO_OPS_PROBE_MOUNT_READY x=" + mState.get("x") + " y=" + mState.get("y")
                        + " z=" + mState.get("z"));
                drainTicks(client, source, 25, deadline);
                long horseId = -1;
                long mountDeadline = Math.min(deadline, System.currentTimeMillis() + 8000L);
                while (System.currentTimeMillis() < mountDeadline && horseId < 0) {
                    JsonObject ents = requestEntities(client, source, "ops-mount-horse", 12, mountDeadline);
                    if (ents != null) {
                        for (var element : ents.getAsJsonArray("entities")) {
                            JsonObject e = element.getAsJsonObject();
                            if ("minecraft:horse".equals(e.get("type").getAsString())) {
                                horseId = e.get("entityId").getAsLong();
                                break;
                            }
                        }
                    }
                    if (horseId < 0) drainTicks(client, source, 8, mountDeadline);
                }
                if (horseId < 0) {
                    System.err.println("GEO_OPS_PROBE_FAILED horse missing for mount probe");
                    return 1;
                }
                boolean horseMounted = false;
                for (int attempt = 0; attempt < 15 && !horseMounted; attempt++) {
                    JsonObject ents = requestEntities(client, source, "ops-mount-find", 12, deadline);
                    if (ents != null) {
                        for (var element : ents.getAsJsonArray("entities")) {
                            JsonObject e = element.getAsJsonObject();
                            if ("minecraft:horse".equals(e.get("type").getAsString())) {
                                horseId = e.get("entityId").getAsLong();
                                break;
                            }
                        }
                    }
                    interactEntity(client, source, horseId, deadline);
                    drainTicks(client, source, 8, deadline);
                    JsonObject st = awaitPlayerStateJson(client, source, deadline);
                    horseMounted = st.has("passenger") && st.get("passenger").getAsBoolean();
                }
                System.out.println("GEO_OPS_PROBE_MOUNT_RESULT horse=" + horseId + " passenger=" + horseMounted
                        + " ok=" + horseMounted);
                if (!horseMounted) {
                    System.err.println("GEO_OPS_PROBE_FAILED horse mount did not set passenger");
                    return 1;
                }
                sendInput(client, 0f, 0f, false, true, false);
                drainTicks(client, source, 14, deadline);
                client.send(BridgeClient.message("release_input"));
                boolean horseDismounted = awaitPassenger(client, source, false, deadline);
                System.out.println("GEO_OPS_PROBE_MOUNT_DISMOUNT dismounted=" + horseDismounted
                    + " ok=" + horseDismounted);
                if (!horseDismounted) {
                    System.err.println("GEO_OPS_PROBE_FAILED horse dismount did not clear passenger");
                    return 1;
                }
                System.out.println("GEO_OPS_PROBE_MOUNT_OK");
            }

            // 29) opt-in grindstone menu: real menu slots + click_container_slot + result take.
            if (System.getenv("MCAI_OPS_GRINDSTONE") == null) {
                System.out.println("GEO_OPS_PROBE_GRINDSTONE_SKIPPED reason=opt_in");
            } else {
                JsonObject gState = awaitPlayerStateJson(client, source, deadline);
                int gx = (int) Math.floor(gState.get("x").getAsDouble()) + 2;
                int gy = (int) Math.floor(gState.get("y").getAsDouble());
                int gz = (int) Math.floor(gState.get("z").getAsDouble());
                System.out.println("GEO_OPS_PROBE_GRINDSTONE_READY x=" + gx + " y=" + gy + " z=" + gz);
                drainTicks(client, source, 25, deadline);
                Map<String, Integer> gBefore = requestInventory(client, source, "ops-grind-inv-before", deadline);
                JsonObject gMenu = openBlockScreen(client, source, gx, gy, gz, 39, deadline);
                if (gMenu == null) {
                    System.err.println("GEO_OPS_PROBE_FAILED grindstone menu did not open");
                    return 1;
                }
                for (int inputSlot = 0; inputSlot < 2; inputSlot++) {
                    JsonObject snap = requestContainer(client, source, "ops-grind-pick-" + inputSlot, deadline);
                    int from = findContainerSlotInRange(snap, "minecraft:iron_sword", 3, 100);
                    if (from < 0) {
                        System.err.println("GEO_OPS_PROBE_FAILED iron sword missing in inventory for grindstone input");
                        return 1;
                    }
                    clickSlot(client, from, 0, "PICKUP");
                    drainTicks(client, source, 4, deadline);
                    clickSlot(client, inputSlot, 0, "PICKUP");
                    drainTicks(client, source, 6, deadline);
                }
                JsonObject gSnap = null;
                boolean gResult = false;
                long gDeadline = Math.min(deadline, System.currentTimeMillis() + 5000L);
                while (System.currentTimeMillis() < gDeadline && !gResult) {
                    gSnap = requestContainer(client, source, "ops-grind-check", gDeadline);
                    gResult = gSnap != null
                            && "minecraft:iron_sword".equals(containerSlotItem(gSnap, 0))
                            && "minecraft:iron_sword".equals(containerSlotItem(gSnap, 1))
                            && "minecraft:iron_sword".equals(containerSlotItem(gSnap, 2));
                    if (!gResult) drainTicks(client, source, 6, gDeadline);
                }
                System.out.println("GEO_OPS_PROBE_GRINDSTONE_MENU input0="
                        + (gSnap == null ? "null" : containerSlotItem(gSnap, 0))
                        + " input1=" + (gSnap == null ? "null" : containerSlotItem(gSnap, 1))
                        + " result=" + (gSnap == null ? "null" : containerSlotItem(gSnap, 2))
                        + " ok=" + gResult);
                if (!gResult) {
                    System.err.println("GEO_OPS_PROBE_FAILED grindstone result slot missing");
                    return 1;
                }
                clickSlot(client, 2, 0, "QUICK_MOVE");
                drainTicks(client, source, 8, deadline);
                Map<String, Integer> gAfter = requestInventory(client, source, "ops-grind-inv-after", deadline);
                int grindBeforeCount = gBefore == null ? -1 : gBefore.getOrDefault("minecraft:iron_sword", 0);
                int grindAfterCount = gAfter == null ? -1 : gAfter.getOrDefault("minecraft:iron_sword", 0);
                boolean gTakeOk = grindBeforeCount >= 2 && grindAfterCount == grindBeforeCount - 1;
                System.out.println("GEO_OPS_PROBE_GRINDSTONE_TAKE before=" + grindBeforeCount + " after="
                        + grindAfterCount + " ok=" + gTakeOk);
                if (!gTakeOk) {
                    System.err.println("GEO_OPS_PROBE_FAILED grindstone result was not taken");
                    return 1;
                }
                client.send(BridgeClient.message("close_screen"));
                if (!waitForScreen(client, source, false, deadline)) {
                    System.err.println("GEO_OPS_PROBE_FAILED grindstone screen did not close");
                    return 1;
                }
                System.out.println("GEO_OPS_PROBE_GRINDSTONE_OK");
            }

            // 30) opt-in stonecutter menu: real input slot + click_menu_button recipe + result take.
            if (System.getenv("MCAI_OPS_STONECUTTER") == null) {
                System.out.println("GEO_OPS_PROBE_STONECUTTER_SKIPPED reason=opt_in");
            } else {
                JsonObject sState = awaitPlayerStateJson(client, source, deadline);
                int sx = (int) Math.floor(sState.get("x").getAsDouble()) - 2;
                int sy = (int) Math.floor(sState.get("y").getAsDouble());
                int sz = (int) Math.floor(sState.get("z").getAsDouble());
                System.out.println("GEO_OPS_PROBE_STONECUTTER_READY x=" + sx + " y=" + sy + " z=" + sz);
                drainTicks(client, source, 25, deadline);
                Map<String, Integer> scBefore = requestInventory(client, source, "ops-stonecutter-before", deadline);
                JsonObject scMenu = openBlockScreen(client, source, sx, sy, sz, 38, deadline);
                if (scMenu == null) {
                    System.err.println("GEO_OPS_PROBE_FAILED stonecutter menu did not open");
                    return 1;
                }
                JsonObject scSnap = requestContainer(client, source, "ops-stonecutter-pick", deadline);
                int stoneFrom = findContainerSlotInRange(scSnap, "minecraft:stone", 2, 100);
                if (stoneFrom < 0) {
                    System.err.println("GEO_OPS_PROBE_FAILED stone missing for stonecutter input");
                    return 1;
                }
                clickSlot(client, stoneFrom, 0, "PICKUP");
                drainTicks(client, source, 4, deadline);
                clickSlot(client, 0, 0, "PICKUP");
                drainTicks(client, source, 6, deadline);
                JsonObject scButton = BridgeClient.message("click_menu_button");
                scButton.addProperty("buttonId", 0);
                client.send(scButton);
                drainTicks(client, source, 10, deadline);
                JsonObject scAfter = null;
                String resultId = "";
                boolean scResult = false;
                long scDeadline = Math.min(deadline, System.currentTimeMillis() + 5000L);
                while (System.currentTimeMillis() < scDeadline && !scResult) {
                    scAfter = requestContainer(client, source, "ops-stonecutter-check", scDeadline);
                    if (scAfter != null) {
                        String slot0 = containerSlotItem(scAfter, 0);
                        String slot1 = containerSlotItem(scAfter, 1);
                        scResult = "minecraft:stone".equals(slot0) && slot1 != null
                                && !slot1.isEmpty() && !"minecraft:air".equals(slot1);
                        if (scResult) resultId = slot1;
                    }
                    if (!scResult) drainTicks(client, source, 6, scDeadline);
                }
                System.out.println("GEO_OPS_PROBE_STONECUTTER_MENU input="
                        + (scAfter == null ? "null" : containerSlotItem(scAfter, 0))
                        + " result=" + (scAfter == null ? "null" : containerSlotItem(scAfter, 1))
                        + " ok=" + scResult);
                if (!scResult) {
                    System.err.println("GEO_OPS_PROBE_FAILED stonecutter recipe result missing");
                    return 1;
                }
                clickSlot(client, 1, 0, "QUICK_MOVE");
                drainTicks(client, source, 8, deadline);
                Map<String, Integer> scTaken = requestInventory(client, source, "ops-stonecutter-after", deadline);
                int stoneBefore = scBefore == null ? -1 : scBefore.getOrDefault("minecraft:stone", 0);
                int stoneAfter = scTaken == null ? -1 : scTaken.getOrDefault("minecraft:stone", 0);
                int resultBefore = scBefore == null ? -1 : scBefore.getOrDefault(resultId, 0);
                int resultAfter = scTaken == null ? -1 : scTaken.getOrDefault(resultId, 0);
                boolean scTakeOk = stoneBefore > 0 && stoneAfter < stoneBefore
                        && resultAfter > resultBefore;
                System.out.println("GEO_OPS_PROBE_STONECUTTER_TAKE stone=" + stoneBefore + "->" + stoneAfter
                        + " result=" + resultId + ":" + resultBefore + "->" + resultAfter
                        + " ok=" + scTakeOk);
                if (!scTakeOk) {
                    System.err.println("GEO_OPS_PROBE_FAILED stonecutter result was not taken");
                    return 1;
                }
                client.send(BridgeClient.message("close_screen"));
                if (!waitForScreen(client, source, false, deadline)) {
                    System.err.println("GEO_OPS_PROBE_FAILED stonecutter screen did not close");
                    return 1;
                }
                System.out.println("GEO_OPS_PROBE_STONECUTTER_OK");
            }

            // 31) opt-in loom menu: banner + dye + pattern input, click_menu_button, result take.
            if (System.getenv("MCAI_OPS_LOOM") == null) {
                System.out.println("GEO_OPS_PROBE_LOOM_SKIPPED reason=opt_in");
            } else {
                JsonObject lState = awaitPlayerStateJson(client, source, deadline);
                int lx = (int) Math.floor(lState.get("x").getAsDouble()) + 2;
                int ly = (int) Math.floor(lState.get("y").getAsDouble());
                int lz = (int) Math.floor(lState.get("z").getAsDouble()) + 2;
                System.out.println("GEO_OPS_PROBE_LOOM_READY x=" + lx + " y=" + ly + " z=" + lz);
                drainTicks(client, source, 25, deadline);
                Map<String, Integer> loomBefore = requestInventory(client, source, "ops-loom-before", deadline);
                JsonObject loomMenu = openBlockScreen(client, source, lx, ly, lz, 40, deadline);
                if (loomMenu == null) {
                    System.err.println("GEO_OPS_PROBE_FAILED loom menu did not open");
                    return 1;
                }
                String[] loomInputs = {"minecraft:white_banner", "minecraft:white_dye",
                        "minecraft:flower_banner_pattern"};
                for (int inputSlot = 0; inputSlot < 3; inputSlot++) {
                    JsonObject snap = requestContainer(client, source, "ops-loom-pick-" + inputSlot, deadline);
                    int from = findContainerSlotInRange(snap, loomInputs[inputSlot], 4, 100);
                    if (from < 0) {
                        System.err.println("GEO_OPS_PROBE_FAILED loom input missing: " + loomInputs[inputSlot]);
                        return 1;
                    }
                    clickSlot(client, from, 0, "PICKUP");
                    drainTicks(client, source, 4, deadline);
                    clickSlot(client, inputSlot, 0, "PICKUP");
                    drainTicks(client, source, 6, deadline);
                }
                JsonObject loomButton = BridgeClient.message("click_menu_button");
                loomButton.addProperty("buttonId", 0);
                client.send(loomButton);
                drainTicks(client, source, 10, deadline);
                JsonObject loomSnap = null;
                boolean loomResult = false;
                long loomDeadline = Math.min(deadline, System.currentTimeMillis() + 5000L);
                while (System.currentTimeMillis() < loomDeadline && !loomResult) {
                    loomSnap = requestContainer(client, source, "ops-loom-check", loomDeadline);
                    String out = loomSnap == null ? "" : containerSlotItem(loomSnap, 3);
                    loomResult = "minecraft:white_banner".equals(containerSlotItem(loomSnap, 0))
                            && "minecraft:white_dye".equals(containerSlotItem(loomSnap, 1))
                            && "minecraft:flower_banner_pattern".equals(containerSlotItem(loomSnap, 2))
                            && out != null && !out.isEmpty() && !"minecraft:air".equals(out);
                    if (!loomResult) drainTicks(client, source, 6, loomDeadline);
                }
                System.out.println("GEO_OPS_PROBE_LOOM_MENU banner="
                        + (loomSnap == null ? "null" : containerSlotItem(loomSnap, 0))
                        + " dye=" + (loomSnap == null ? "null" : containerSlotItem(loomSnap, 1))
                        + " pattern=" + (loomSnap == null ? "null" : containerSlotItem(loomSnap, 2))
                        + " result=" + (loomSnap == null ? "null" : containerSlotItem(loomSnap, 3))
                        + " ok=" + loomResult);
                if (!loomResult) {
                    System.err.println("GEO_OPS_PROBE_FAILED loom result slot missing");
                    return 1;
                }
                clickSlot(client, 3, 0, "QUICK_MOVE");
                drainTicks(client, source, 8, deadline);
                JsonObject loomAfter = requestContainer(client, source, "ops-loom-after", deadline);
                Map<String, Integer> loomInv = requestInventory(client, source, "ops-loom-inv", deadline);
                String loomSlot0 = loomAfter == null ? "null" : containerSlotItem(loomAfter, 0);
                String loomSlot1 = loomAfter == null ? "null" : containerSlotItem(loomAfter, 1);
                String loomSlot2 = loomAfter == null ? "null" : containerSlotItem(loomAfter, 2);
                String loomSlot3 = loomAfter == null ? "null" : containerSlotItem(loomAfter, 3);
                int loomBannerCount = loomInv == null ? -1
                        : loomInv.getOrDefault("minecraft:white_banner", 0);
                // Loom consumes banner+dye on take; the banner pattern item is reusable and stays.
                boolean loomTaken = isEmptySlot(loomSlot0) && isEmptySlot(loomSlot1)
                        && isEmptySlot(loomSlot3) && loomBannerCount >= 1;
                System.out.println("GEO_OPS_PROBE_LOOM_TAKE slot0=" + loomSlot0 + " slot1=" + loomSlot1
                        + " slot2=" + loomSlot2 + " slot3=" + loomSlot3
                        + " bannerCount=" + loomBannerCount + " ok=" + loomTaken);
                if (!loomTaken) {
                    System.err.println("GEO_OPS_PROBE_FAILED loom result was not taken");
                    return 1;
                }
                client.send(BridgeClient.message("close_screen"));
                if (!waitForScreen(client, source, false, deadline)) {
                    System.err.println("GEO_OPS_PROBE_FAILED loom screen did not close");
                    return 1;
                }
                System.out.println("GEO_OPS_PROBE_LOOM_OK");
            }

            // 32) opt-in smithing table: netherite upgrade template + sword + ingot -> netherite sword.
            if (System.getenv("MCAI_OPS_SMITHING") == null) {
                System.out.println("GEO_OPS_PROBE_SMITHING_SKIPPED reason=opt_in");
            } else {
                JsonObject smState = awaitPlayerStateJson(client, source, deadline);
                int smx = (int) Math.floor(smState.get("x").getAsDouble()) - 2;
                int smy = (int) Math.floor(smState.get("y").getAsDouble());
                int smz = (int) Math.floor(smState.get("z").getAsDouble()) + 2;
                System.out.println("GEO_OPS_PROBE_SMITHING_READY x=" + smx + " y=" + smy + " z=" + smz);
                drainTicks(client, source, 25, deadline);
                Map<String, Integer> smBefore = requestInventory(client, source, "ops-smith-before", deadline);
                JsonObject smMenu = openBlockScreen(client, source, smx, smy, smz, 40, deadline);
                if (smMenu == null) {
                    System.err.println("GEO_OPS_PROBE_FAILED smithing menu did not open");
                    return 1;
                }
                String[] smInputs = {"minecraft:netherite_upgrade_smithing_template",
                        "minecraft:diamond_sword", "minecraft:netherite_ingot"};
                for (int inputSlot = 0; inputSlot < 3; inputSlot++) {
                    JsonObject snap = requestContainer(client, source, "ops-smith-pick-" + inputSlot, deadline);
                    int from = findContainerSlotInRange(snap, smInputs[inputSlot], 4, 100);
                    if (from < 0) {
                        System.err.println("GEO_OPS_PROBE_FAILED smithing input missing: " + smInputs[inputSlot]);
                        return 1;
                    }
                    clickSlot(client, from, 0, "PICKUP");
                    drainTicks(client, source, 4, deadline);
                    clickSlot(client, inputSlot, 0, "PICKUP");
                    drainTicks(client, source, 6, deadline);
                }
                JsonObject smSnap = null;
                boolean smResult = false;
                long smDeadline = Math.min(deadline, System.currentTimeMillis() + 5000L);
                while (System.currentTimeMillis() < smDeadline && !smResult) {
                    smSnap = requestContainer(client, source, "ops-smith-check", smDeadline);
                    smResult = smSnap != null
                            && "minecraft:netherite_upgrade_smithing_template".equals(containerSlotItem(smSnap, 0))
                            && "minecraft:diamond_sword".equals(containerSlotItem(smSnap, 1))
                            && "minecraft:netherite_ingot".equals(containerSlotItem(smSnap, 2))
                            && "minecraft:netherite_sword".equals(containerSlotItem(smSnap, 3));
                    if (!smResult) drainTicks(client, source, 6, smDeadline);
                }
                System.out.println("GEO_OPS_PROBE_SMITHING_MENU template="
                        + (smSnap == null ? "null" : containerSlotItem(smSnap, 0))
                        + " base=" + (smSnap == null ? "null" : containerSlotItem(smSnap, 1))
                        + " addition=" + (smSnap == null ? "null" : containerSlotItem(smSnap, 2))
                        + " result=" + (smSnap == null ? "null" : containerSlotItem(smSnap, 3))
                        + " ok=" + smResult);
                if (!smResult) {
                    System.err.println("GEO_OPS_PROBE_FAILED smithing result slot missing netherite_sword");
                    return 1;
                }
                clickSlot(client, 3, 0, "QUICK_MOVE");
                drainTicks(client, source, 8, deadline);
                Map<String, Integer> smAfter = requestInventory(client, source, "ops-smith-after", deadline);
                int beforeNetherite = smBefore == null ? -1
                        : smBefore.getOrDefault("minecraft:netherite_sword", 0);
                int afterNetherite = smAfter == null ? -1
                        : smAfter.getOrDefault("minecraft:netherite_sword", 0);
                int beforeDiamond = smBefore == null ? -1
                        : smBefore.getOrDefault("minecraft:diamond_sword", 0);
                int afterDiamond = smAfter == null ? -1
                        : smAfter.getOrDefault("minecraft:diamond_sword", 0);
                boolean smTakeOk = beforeNetherite >= 0 && afterNetherite > beforeNetherite
                        && beforeDiamond > afterDiamond;
                System.out.println("GEO_OPS_PROBE_SMITHING_TAKE netherite=" + beforeNetherite + "->"
                        + afterNetherite + " diamond=" + beforeDiamond + "->" + afterDiamond
                        + " ok=" + smTakeOk);
                if (!smTakeOk) {
                    System.err.println("GEO_OPS_PROBE_FAILED smithing result was not taken");
                    return 1;
                }
                client.send(BridgeClient.message("close_screen"));
                if (!waitForScreen(client, source, false, deadline)) {
                    System.err.println("GEO_OPS_PROBE_FAILED smithing screen did not close");
                    return 1;
                }
                System.out.println("GEO_OPS_PROBE_SMITHING_OK");
            }

            // 33) opt-in cartography table: map + paper -> result, inputs consumed on take.
            if (System.getenv("MCAI_OPS_CARTOGRAPHY") == null) {
                System.out.println("GEO_OPS_PROBE_CARTOGRAPHY_SKIPPED reason=opt_in");
            } else {
                JsonObject ctState = awaitPlayerStateJson(client, source, deadline);
                int ctx = (int) Math.floor(ctState.get("x").getAsDouble()) + 2;
                int cty = (int) Math.floor(ctState.get("y").getAsDouble());
                int ctz = (int) Math.floor(ctState.get("z").getAsDouble()) - 2;
                System.out.println("GEO_OPS_PROBE_CARTOGRAPHY_READY x=" + ctx + " y=" + cty + " z=" + ctz);
                drainTicks(client, source, 25, deadline);
                // Cartography result setup needs real MapItemSavedData; an empty map given by
                // command has none. Use the empty map once (real useItem) to create a filled map.
                int emptyMapSlot = awaitHotbarItem(client, source, "minecraft:map", deadline);
                if (emptyMapSlot >= 0) {
                    selectSlot(client, emptyMapSlot);
                    drainTicks(client, source, 6, deadline);
                    JsonObject mapUse = BridgeClient.message("action_use");
                    mapUse.addProperty("hand", "main");
                    mapUse.addProperty("requestId", "ops-carto-map-use");
                    client.send(mapUse);
                    awaitTerminalAction(client, source, "ops-carto-map-use", deadline);
                    drainTicks(client, source, 15, deadline);
                }
                Map<String, Integer> ctMapCheck = requestInventory(client, source,
                        "ops-carto-map-check", deadline);
                if (ctMapCheck == null || !ctMapCheck.containsKey("minecraft:filled_map")) {
                    System.err.println("GEO_OPS_PROBE_FAILED cartography could not obtain filled_map from empty map");
                    return 1;
                }
                Map<String, Integer> ctBefore = requestInventory(client, source, "ops-carto-before", deadline);
                JsonObject ctMenu = openBlockScreen(client, source, ctx, cty, ctz, 39, deadline);
                if (ctMenu == null) {
                    System.err.println("GEO_OPS_PROBE_FAILED cartography menu did not open");
                    return 1;
                }
                String[] ctInputs = {"minecraft:filled_map", "minecraft:paper"};
                for (int inputSlot = 0; inputSlot < 2; inputSlot++) {
                    JsonObject snap = requestContainer(client, source, "ops-carto-pick-" + inputSlot, deadline);
                    int from = findContainerSlotInRange(snap, ctInputs[inputSlot], 3, 100);
                    if (from < 0) {
                        System.err.println("GEO_OPS_PROBE_FAILED cartography input missing: " + ctInputs[inputSlot]);
                        return 1;
                    }
                    clickSlot(client, from, 0, "PICKUP");
                    drainTicks(client, source, 4, deadline);
                    clickSlot(client, inputSlot, 0, "PICKUP");
                    drainTicks(client, source, 6, deadline);
                }
                JsonObject ctSnap = null;
                String ctResultId = "";
                boolean ctResult = false;
                long ctDeadline = Math.min(deadline, System.currentTimeMillis() + 5000L);
                while (System.currentTimeMillis() < ctDeadline && !ctResult) {
                    ctSnap = requestContainer(client, source, "ops-carto-check", ctDeadline);
                    ctResultId = ctSnap == null ? "" : containerSlotItem(ctSnap, 2);
                    ctResult = ctSnap != null && "minecraft:filled_map".equals(containerSlotItem(ctSnap, 0))
                            && "minecraft:paper".equals(containerSlotItem(ctSnap, 1))
                            && !isEmptySlot(ctResultId);
                    if (!ctResult) drainTicks(client, source, 6, ctDeadline);
                }
                System.out.println("GEO_OPS_PROBE_CARTOGRAPHY_MENU map="
                        + (ctSnap == null ? "null" : containerSlotItem(ctSnap, 0))
                        + " paper=" + (ctSnap == null ? "null" : containerSlotItem(ctSnap, 1))
                        + " result=" + ctResultId + " ok=" + ctResult);
                if (!ctResult) {
                    System.err.println("GEO_OPS_PROBE_FAILED cartography result missing for map+paper");
                    return 1;
                }
                clickSlot(client, 2, 0, "QUICK_MOVE");
                drainTicks(client, source, 8, deadline);
                JsonObject ctAfter = requestContainer(client, source, "ops-carto-after", deadline);
                Map<String, Integer> ctInv = requestInventory(client, source, "ops-carto-inv", deadline);
                int ctPaperBefore = ctBefore == null ? -1 : ctBefore.getOrDefault("minecraft:paper", 0);
                int ctPaperAfter = ctInv == null ? -1 : ctInv.getOrDefault("minecraft:paper", 0);
                boolean ctTaken = ctAfter != null && isEmptySlot(containerSlotItem(ctAfter, 0))
                        && isEmptySlot(containerSlotItem(ctAfter, 1))
                        && isEmptySlot(containerSlotItem(ctAfter, 2))
                        && ctPaperAfter < ctPaperBefore;
                System.out.println("GEO_OPS_PROBE_CARTOGRAPHY_TAKE paper=" + ctPaperBefore + "->"
                        + ctPaperAfter + " ok=" + ctTaken);
                if (!ctTaken) {
                    System.err.println("GEO_OPS_PROBE_FAILED cartography result was not taken");
                    return 1;
                }
                client.send(BridgeClient.message("close_screen"));
                if (!waitForScreen(client, source, false, deadline)) {
                    System.err.println("GEO_OPS_PROBE_FAILED cartography screen did not close");
                    return 1;
                }
                System.out.println("GEO_OPS_PROBE_CARTOGRAPHY_OK");
            }

            // 34) opt-in beacon: real pyramid + payment slot + click_menu_button + player effect.
            if (System.getenv("MCAI_OPS_BEACON") == null) {
                System.out.println("GEO_OPS_PROBE_BEACON_SKIPPED reason=opt_in");
            } else {
                JsonObject bcState = awaitPlayerStateJson(client, source, deadline);
                int bcx = (int) Math.floor(bcState.get("x").getAsDouble()) + 2;
                int bcy = (int) Math.floor(bcState.get("y").getAsDouble());
                int bcz = (int) Math.floor(bcState.get("z").getAsDouble()) - 2;
                deadline = Math.max(deadline, System.currentTimeMillis() + 30000L);
                System.out.println("GEO_OPS_PROBE_BEACON_READY x=" + bcx + " y=" + bcy + " z=" + bcz);
                drainTicks(client, source, 25, deadline);
                // Wait until the server script actually placed the beacon + 3x3 iron pyramid,
                // then give BeaconBlockEntity time to recompute its pyramid level (it updates
                // periodically); opening the menu while levels=0 makes the server reject the
                // effect packet with "tried to set invalid beacon effects".
                boolean bcBlocks = false;
                long bcBlockDeadline = Math.min(deadline, System.currentTimeMillis() + 10000L);
                while (System.currentTimeMillis() < bcBlockDeadline && !bcBlocks) {
                    if (requestBlocks(client, source, "ops-beacon-blocks", bcx - 1, bcy - 1, bcz - 1,
                            bcx + 1, bcy, bcz + 1, bcBlockDeadline)) {
                        boolean ok = "minecraft:beacon".equals(source.blockIdAt(bcx, bcy, bcz));
                        for (int dx = -1; dx <= 1 && ok; dx++) {
                            for (int dzz = -1; dzz <= 1; dzz++) {
                                if (!"minecraft:iron_block".equals(source.blockIdAt(bcx + dx, bcy - 1, bcz + dzz))) {
                                    ok = false;
                                    break;
                                }
                            }
                        }
                        bcBlocks = ok;
                    }
                    if (!bcBlocks) drainTicks(client, source, 8, bcBlockDeadline);
                }
                System.out.println("GEO_OPS_PROBE_BEACON_BLOCKS ready=" + bcBlocks);
                if (!bcBlocks) {
                    System.err.println("GEO_OPS_PROBE_FAILED beacon pyramid blocks not present");
                    return 1;
                }
                drainTicks(client, source, 100, deadline);
                JsonObject bcMenu = openBlockScreen(client, source, bcx, bcy, bcz, 37, deadline);
                if (bcMenu == null) {
                    System.err.println("GEO_OPS_PROBE_FAILED beacon menu did not open");
                    return 1;
                }
                JsonObject bcSnap = requestContainer(client, source, "ops-beacon-pick", deadline);
                int ingotFrom = findContainerSlotInRange(bcSnap, "minecraft:iron_ingot", 1, 100);
                if (ingotFrom < 0) {
                    System.err.println("GEO_OPS_PROBE_FAILED iron_ingot missing for beacon payment");
                    return 1;
                }
                clickSlot(client, ingotFrom, 0, "PICKUP");
                drainTicks(client, source, 4, deadline);
                clickSlot(client, 0, 0, "PICKUP");
                drainTicks(client, source, 8, deadline);
                JsonObject bcClick = BridgeClient.message("beacon.effect");
                bcClick.addProperty("primary", "speed");
                bcClick.addProperty("requestId", "ops-beacon-effect");
                client.send(bcClick);
                JsonObject bcEffectResult = awaitTerminalAction(client, source, "ops-beacon-effect", deadline);
                System.out.println("GEO_OPS_PROBE_BEACON_SELECT status="
                        + (bcEffectResult == null ? "null" : bcEffectResult.get("status").getAsString()));
                drainTicks(client, source, 15, deadline);
                boolean bcEffect = false;
                String bcEffects = "";
                long bcDeadline = Math.min(deadline, System.currentTimeMillis() + 5000L);
                while (System.currentTimeMillis() < bcDeadline && !bcEffect) {
                    JsonObject st = awaitPlayerStateJson(client, source, bcDeadline);
                    if (st.has("effects") && st.get("effects").isJsonArray()) {
                        bcEffects = st.get("effects").toString();
                        for (var element : st.getAsJsonArray("effects")) {
                            if (element.isJsonObject()) {
                                JsonObject ef = element.getAsJsonObject();
                                String id = ef.has("effect") ? ef.get("effect").getAsString()
                                        : (ef.has("id") ? ef.get("id").getAsString() : "");
                                if (id.toLowerCase(java.util.Locale.ROOT).contains("speed")) bcEffect = true;
                            }
                        }
                    }
                    if (!bcEffect) drainTicks(client, source, 6, bcDeadline);
                }
                System.out.println("GEO_OPS_PROBE_BEACON_EFFECT speed=" + bcEffect
                        + " effects=" + bcEffects + " ok=" + bcEffect);
                if (!bcEffect) {
                    System.err.println("GEO_OPS_PROBE_FAILED beacon did not apply speed effect");
                    return 1;
                }
                client.send(BridgeClient.message("close_screen"));
                if (!waitForScreen(client, source, false, deadline)) {
                    System.err.println("GEO_OPS_PROBE_FAILED beacon screen did not close");
                    return 1;
                }
                System.out.println("GEO_OPS_PROBE_BEACON_OK");
            }

            // 35) opt-in brewing: water -> awkward -> speed potion, then drink and verify effect.
            if (System.getenv("MCAI_OPS_BREWING") == null) {
                System.out.println("GEO_OPS_PROBE_BREWING_SKIPPED reason=opt_in");
            } else {
                JsonObject bwState = awaitPlayerStateJson(client, source, deadline);
                int bwx = (int) Math.floor(bwState.get("x").getAsDouble()) + 2;
                int bwy = (int) Math.floor(bwState.get("y").getAsDouble());
                int bwz = (int) Math.floor(bwState.get("z").getAsDouble()) - 2;
                deadline = Math.max(deadline, System.currentTimeMillis() + 45000L);
                System.out.println("GEO_OPS_PROBE_BREWING_READY x=" + bwx + " y=" + bwy + " z=" + bwz);
                drainTicks(client, source, 25, deadline);
                JsonObject bwMenu = openBlockScreen(client, source, bwx, bwy, bwz, 41, deadline);
                if (bwMenu == null) {
                    System.err.println("GEO_OPS_PROBE_FAILED brewing stand menu did not open");
                    return 1;
                }
                for (int potionSlot = 0; potionSlot < 3; potionSlot++) {
                    JsonObject snap = requestContainer(client, source, "ops-brew-pick-potion-" + potionSlot, deadline);
                    int from = findContainerSlotInRange(snap, "minecraft:potion", 5, 100);
                    if (from < 0) {
                        System.err.println("GEO_OPS_PROBE_FAILED water bottle missing for brewing");
                        return 1;
                    }
                    clickSlot(client, from, 0, "PICKUP");
                    drainTicks(client, source, 4, deadline);
                    clickSlot(client, potionSlot, 0, "PICKUP");
                    drainTicks(client, source, 5, deadline);
                }
                // Fuel first (slot 4), then the first ingredient (slot 3). Do NOT put sugar
                // yet: slot 3 already holds nether wart; a second PICKUP there would swap
                // with the cursor and lose the ingredient.
                String[][] brewPlan = {{"minecraft:blaze_powder", "4"}, {"minecraft:nether_wart", "3"}};
                for (String[] item : brewPlan) {
                    JsonObject snap = requestContainer(client, source, "ops-brew-pick-" + item[0], deadline);
                    int from = findContainerSlotInRange(snap, item[0], 5, 100);
                    if (from < 0) {
                        System.err.println("GEO_OPS_PROBE_FAILED brewing item missing: " + item[0]);
                        return 1;
                    }
                    clickSlot(client, from, 0, "PICKUP");
                    drainTicks(client, source, 4, deadline);
                    clickSlot(client, Integer.parseInt(item[1]), 0, "PICKUP");
                    drainTicks(client, source, 6, deadline);
                }
                long brewDeadline = Math.min(deadline, System.currentTimeMillis() + 20000L);
                while (System.currentTimeMillis() < brewDeadline) {
                    JsonObject snap = requestContainer(client, source, "ops-brew-wart", brewDeadline);
                    if (snap != null && isEmptySlot(containerSlotItem(snap, 3))) break;
                    drainTicks(client, source, 10, brewDeadline);
                }
                JsonObject brewMid = requestContainer(client, source, "ops-brew-mid", deadline);
                System.out.println("GEO_OPS_PROBE_BREWING_STAGE1 wartConsumed="
                        + isEmptySlot(brewMid == null ? null : containerSlotItem(brewMid, 3))
                        + " potion0=" + (brewMid == null ? "null" : containerSlotItem(brewMid, 0)));
                if (brewMid == null || !isEmptySlot(containerSlotItem(brewMid, 3))) {
                    System.err.println("GEO_OPS_PROBE_FAILED nether wart was not consumed by brewing");
                    return 1;
                }
                // Put sugar into ingredient slot for awkward -> speed potion.
                JsonObject sugarSnap = requestContainer(client, source, "ops-brew-pick-sugar2", deadline);
                int sugarFrom = findContainerSlotInRange(sugarSnap, "minecraft:sugar", 5, 100);
                if (sugarFrom < 0) {
                    System.err.println("GEO_OPS_PROBE_FAILED sugar missing for second brew");
                    return 1;
                }
                clickSlot(client, sugarFrom, 0, "PICKUP");
                drainTicks(client, source, 4, deadline);
                clickSlot(client, 3, 0, "PICKUP");
                drainTicks(client, source, 6, deadline);
                long brewDeadline2 = Math.min(deadline, System.currentTimeMillis() + 20000L);
                while (System.currentTimeMillis() < brewDeadline2) {
                    JsonObject snap = requestContainer(client, source, "ops-brew-sugar-wait", brewDeadline2);
                    if (snap != null && isEmptySlot(containerSlotItem(snap, 3))) break;
                    drainTicks(client, source, 10, brewDeadline2);
                }
                JsonObject brewDone = requestContainer(client, source, "ops-brew-done", deadline);
                System.out.println("GEO_OPS_PROBE_BREWING_STAGE2 sugarConsumed="
                        + isEmptySlot(brewDone == null ? null : containerSlotItem(brewDone, 3))
                        + " potion0=" + (brewDone == null ? "null" : containerSlotItem(brewDone, 0)));
                if (brewDone == null || !isEmptySlot(containerSlotItem(brewDone, 3))) {
                    System.err.println("GEO_OPS_PROBE_FAILED sugar was not consumed by brewing");
                    return 1;
                }
                clickSlot(client, 0, 0, "QUICK_MOVE");
                drainTicks(client, source, 8, deadline);
                client.send(BridgeClient.message("close_screen"));
                if (!waitForScreen(client, source, false, deadline)) {
                    System.err.println("GEO_OPS_PROBE_FAILED brewing screen did not close");
                    return 1;
                }
                JsonObject bwInv = requestInventoryMessage(client, source, "ops-brew-inv", deadline);
                int potionInvSlot = -1;
                int emptyHotbar = -1;
                if (bwInv != null) {
                    for (var element : bwInv.getAsJsonArray("slots")) {
                        JsonObject slot = element.getAsJsonObject();
                        int si = slot.get("slot").getAsInt();
                        String id = slot.get("itemId").getAsString();
                        if (si <= 8 && "".equals(id) && emptyHotbar < 0) emptyHotbar = si;
                        if ("minecraft:potion".equals(id) && potionInvSlot < 0) potionInvSlot = si;
                    }
                }
                if (potionInvSlot > 8 && emptyHotbar >= 0) {
                    moveSlot(client, potionInvSlot, emptyHotbar);
                    drainTicks(client, source, 10, deadline);
                    potionInvSlot = emptyHotbar;
                }
                if (potionInvSlot < 0 || potionInvSlot > 8) {
                    System.err.println("GEO_OPS_PROBE_FAILED brewed potion not found in hotbar slot=" + potionInvSlot);
                    return 1;
                }
                selectSlot(client, potionInvSlot);
                drainTicks(client, source, 6, deadline);
                JsonObject drink = BridgeClient.message("action_use_hold");
                drink.addProperty("hand", "main");
                drink.addProperty("ticks", 45);
                drink.addProperty("requestId", "ops-brew-drink");
                client.send(drink);
                awaitTerminalAction(client, source, "ops-brew-drink", deadline);
                drainTicks(client, source, 15, deadline);
                boolean brewEffect = false;
                String brewEffects = "";
                long effDeadline = Math.min(deadline, System.currentTimeMillis() + 5000L);
                while (System.currentTimeMillis() < effDeadline && !brewEffect) {
                    JsonObject st = awaitPlayerStateJson(client, source, effDeadline);
                    if (st != null && st.has("effects") && st.get("effects").isJsonArray()) {
                        brewEffects = st.get("effects").toString();
                        for (var element : st.getAsJsonArray("effects")) {
                            if (element.isJsonObject()) {
                                JsonObject ef = element.getAsJsonObject();
                                String id = ef.has("effect") ? ef.get("effect").getAsString()
                                        : (ef.has("id") ? ef.get("id").getAsString() : "");
                                if (id.toLowerCase(java.util.Locale.ROOT).contains("speed")) brewEffect = true;
                            }
                        }
                    }
                    if (!brewEffect) drainTicks(client, source, 6, effDeadline);
                }
                System.out.println("GEO_OPS_PROBE_BREWING_EFFECT speed=" + brewEffect
                        + " effects=" + brewEffects + " ok=" + brewEffect);
                if (!brewEffect) {
                    System.err.println("GEO_OPS_PROBE_FAILED brewed potion did not apply speed effect");
                    return 1;
                }
                System.out.println("GEO_OPS_PROBE_BREWING_OK");
            }

            // 36) opt-in crossbow: charge (hold) then real release fires an arrow.
            if (System.getenv("MCAI_OPS_CROSSBOW") == null) {
                System.out.println("GEO_OPS_PROBE_CROSSBOW_SKIPPED reason=opt_in");
            } else {
                deadline = Math.max(deadline, System.currentTimeMillis() + 45000L);
                JsonObject cbState = awaitPlayerStateJson(client, source, deadline);
                System.out.println("GEO_OPS_PROBE_CROSSBOW_READY x=" + cbState.get("x").getAsDouble()
                        + " y=" + cbState.get("y").getAsDouble() + " z=" + cbState.get("z").getAsDouble());
                drainTicks(client, source, 40, deadline);
                int cbSlot = awaitHotbarItem(client, source, "minecraft:crossbow", deadline);
                if (cbSlot < 0) {
                    System.err.println("GEO_OPS_PROBE_FAILED crossbow missing from hotbar");
                    return 1;
                }
                selectSlot(client, cbSlot);
                drainTicks(client, source, 6, deadline);
                client.send(BridgeClient.setLook(0f, -10f));
                drainTicks(client, source, 8, deadline);
                Map<String, Integer> cbBefore = requestInventory(client, source, "ops-crossbow-before", deadline);
                int cbArrowsBefore = cbBefore.getOrDefault("minecraft:arrow", 0);
                boolean cbArrowSeen = false;
                long cbArrowId = -1;
                int cbArrowsAfter = cbArrowsBefore;
                for (int attempt = 0; attempt < 2 && !cbArrowSeen; attempt++) {
                    if (attempt > 0) System.out.println("GEO_OPS_PROBE_CROSSBOW_RETRY reason=no_arrow");
                    JsonObject cbHold = BridgeClient.message("action_use_hold");
                    cbHold.addProperty("hand", "main");
                    cbHold.addProperty("ticks", 40);
                    cbHold.addProperty("requestId", "ops-crossbow-hold-" + attempt);
                    client.send(cbHold);
                    awaitTerminalAction(client, source, "ops-crossbow-hold-" + attempt, deadline);
                    for (int poll = 0; poll < 12 && !cbArrowSeen; poll++) {
                        if (poll > 0) drainTicks(client, source, 2, deadline);
                        JsonObject cbEnts = requestEntities(client, source, "ops-crossbow-arrows-" + attempt + "-" + poll,
                                64, deadline);
                        if (cbEnts != null) {
                            for (var element : cbEnts.getAsJsonArray("entities")) {
                                JsonObject entity = element.getAsJsonObject();
                                if ("minecraft:arrow".equals(entity.get("type").getAsString())) {
                                    cbArrowSeen = true;
                                    cbArrowId = entity.get("entityId").getAsLong();
                                    break;
                                }
                            }
                        }
                    }
                    drainTicks(client, source, 8, deadline);
                    Map<String, Integer> cbAfter = requestInventory(client, source, "ops-crossbow-after-" + attempt, deadline);
                    cbArrowsAfter = cbAfter.getOrDefault("minecraft:arrow", 0);
                    if (cbArrowsAfter < cbArrowsBefore) cbArrowSeen = true;
                }
                boolean cbOk = cbArrowSeen && cbArrowsAfter < cbArrowsBefore;
                System.out.println("GEO_OPS_PROBE_CROSSBOW_RESULT arrowSeen=" + cbArrowSeen
                        + " arrowId=" + cbArrowId + " arrows=" + cbArrowsBefore + "->" + cbArrowsAfter
                        + " ok=" + cbOk);
                if (!cbOk) {
                    System.err.println("GEO_OPS_PROBE_FAILED crossbow did not fire a real arrow");
                    return 1;
                }
                System.out.println("GEO_OPS_PROBE_CROSSBOW_OK");
            }

            // 37) opt-in trident: charge (hold) + real release throws a trident entity.
            if (System.getenv("MCAI_OPS_TRIDENT") == null) {
                System.out.println("GEO_OPS_PROBE_TRIDENT_SKIPPED reason=opt_in");
            } else {
                deadline = Math.max(deadline, System.currentTimeMillis() + 45000L);
                JsonObject trState = awaitPlayerStateJson(client, source, deadline);
                System.out.println("GEO_OPS_PROBE_TRIDENT_READY x=" + trState.get("x").getAsDouble()
                        + " y=" + trState.get("y").getAsDouble() + " z=" + trState.get("z").getAsDouble());
                drainTicks(client, source, 40, deadline);
                int trSlot = awaitHotbarItem(client, source, "minecraft:trident", deadline);
                if (trSlot < 0) {
                    System.err.println("GEO_OPS_PROBE_FAILED trident missing from hotbar");
                    return 1;
                }
                selectSlot(client, trSlot);
                drainTicks(client, source, 6, deadline);
                client.send(BridgeClient.setLook(0f, -10f));
                drainTicks(client, source, 8, deadline);
                Map<String, Integer> trBefore = requestInventory(client, source, "ops-trident-before", deadline);
                int trCountBefore = trBefore.getOrDefault("minecraft:trident", 0);
                boolean trEntitySeen = false;
                long trEntityId = -1;
                int trCountAfter = trCountBefore;
                for (int attempt = 0; attempt < 2 && !trEntitySeen; attempt++) {
                    if (attempt > 0) System.out.println("GEO_OPS_PROBE_TRIDENT_RETRY reason=no_entity");
                    JsonObject trHold = BridgeClient.message("action_use_hold");
                    trHold.addProperty("hand", "main");
                    trHold.addProperty("ticks", 25);
                    trHold.addProperty("requestId", "ops-trident-hold-" + attempt);
                    client.send(trHold);
                    awaitTerminalAction(client, source, "ops-trident-hold-" + attempt, deadline);
                    for (int poll = 0; poll < 12 && !trEntitySeen; poll++) {
                        if (poll > 0) drainTicks(client, source, 2, deadline);
                        JsonObject trEnts = requestEntities(client, source, "ops-trident-entities-" + attempt + "-" + poll,
                                64, deadline);
                        if (trEnts != null) {
                            for (var element : trEnts.getAsJsonArray("entities")) {
                                JsonObject entity = element.getAsJsonObject();
                                if ("minecraft:trident".equals(entity.get("type").getAsString())) {
                                    trEntitySeen = true;
                                    trEntityId = entity.get("entityId").getAsLong();
                                    break;
                                }
                            }
                        }
                    }
                    drainTicks(client, source, 8, deadline);
                    Map<String, Integer> trAfter = requestInventory(client, source, "ops-trident-after-" + attempt, deadline);
                    trCountAfter = trAfter.getOrDefault("minecraft:trident", 0);
                    if (trCountAfter < trCountBefore) trEntitySeen = true;
                }
                boolean trOk = trEntitySeen && trCountAfter < trCountBefore;
                System.out.println("GEO_OPS_PROBE_TRIDENT_RESULT entitySeen=" + trEntitySeen
                        + " entityId=" + trEntityId + " count=" + trCountBefore + "->" + trCountAfter
                        + " ok=" + trOk);
                if (!trOk) {
                    System.err.println("GEO_OPS_PROBE_FAILED trident did not throw a real entity");
                    return 1;
                }
                System.out.println("GEO_OPS_PROBE_TRIDENT_OK");
            }

            // 38) opt-in elytra: equip in chest slot, drop from height, jump to glide.
            if (System.getenv("MCAI_OPS_ELYTRA") == null) {
                System.out.println("GEO_OPS_PROBE_ELYTRA_SKIPPED reason=opt_in");
            } else {
                deadline = Math.max(deadline, System.currentTimeMillis() + 45000L);
                JsonObject elState = awaitPlayerStateJson(client, source, deadline);
                System.out.println("GEO_OPS_PROBE_ELYTRA_READY x=" + elState.get("x").getAsDouble()
                        + " y=" + elState.get("y").getAsDouble() + " z=" + elState.get("z").getAsDouble());
                drainTicks(client, source, 30, deadline);
                // move_item uses container slot IDs (armor 5..8, inventory 9..44); an inventory
                // snapshot's 0-based hotbar index would address the wrong slot. Open inventory
                // screen first because closed container snapshots are empty (open=false,size=0).
                client.send(BridgeClient.message("open_inventory"));
                drainTicks(client, source, 8, Math.max(deadline, System.currentTimeMillis() + 2000L));
                JsonObject elInv = null;
                long elOpenDeadline = Math.min(deadline, System.currentTimeMillis() + 5000L);
                while (System.currentTimeMillis() < elOpenDeadline) {
                    elInv = requestContainer(client, source, "ops-elytra-inv", elOpenDeadline);
                    if (elInv != null && elInv.has("open") && elInv.get("open").getAsBoolean()
                            && findContainerSlot(elInv, "minecraft:elytra") >= 0) break;
                    drainTicks(client, source, 4, elOpenDeadline);
                }
                int elFrom = findContainerSlot(elInv, "minecraft:elytra");
                if (elInv == null || !elInv.has("open") || !elInv.get("open").getAsBoolean() || elFrom < 0) {
                    client.send(BridgeClient.message("close_screen"));
                    drainTicks(client, source, 8, Math.max(deadline, System.currentTimeMillis() + 2000L));
                    System.err.println("GEO_OPS_PROBE_FAILED elytra missing from container inventory: from=" + elFrom
                            + " containerOpen=" + (elInv != null && elInv.has("open") ? elInv.get("open").getAsBoolean() : null)
                            + " size=" + (elInv != null && elInv.has("size") ? elInv.get("size").getAsInt() : -1));
                    return 1;
                }
                if (elFrom != 6) {
                    JsonObject elMove = BridgeClient.message("move_item");
                    elMove.addProperty("fromSlot", elFrom);
                    elMove.addProperty("toSlot", 6);
                    elMove.addProperty("button", 0);
                    client.send(elMove);
                    drainTicks(client, source, 12, deadline);
                }
                JsonObject elEq = requestContainer(client, source, "ops-elytra-equipped", deadline);
                boolean elEquipped = elEq != null
                        && "minecraft:elytra".equals(containerSlotItem(elEq, 6))
                        && (elFrom == 6 || isEmptySlot(containerSlotItem(elEq, elFrom)));
                System.out.println("GEO_OPS_PROBE_ELYTRA_EQUIP from=" + elFrom + " chest="
                        + (elEq == null ? "null" : containerSlotItem(elEq, 6)) + " ok=" + elEquipped);
                client.send(BridgeClient.message("close_screen"));
                drainTicks(client, source, 8, Math.max(deadline, System.currentTimeMillis() + 2000L));
                if (!elEquipped) {
                    System.err.println("GEO_OPS_PROBE_FAILED elytra did not equip in chest slot");
                    return 1;
                }
                // Marker for the server script: teleport the player 10 blocks up so the jump
                // input can start fall-flying without dying on a failed attempt.
                System.out.println("GEO_OPS_PROBE_ELYTRA_LAUNCH x=" + elState.get("x").getAsDouble()
                        + " y=" + elState.get("y").getAsDouble() + " z=" + elState.get("z").getAsDouble());
                // Jump from the clean stone pad with elytra equipped; vanilla starts
                // fall-flying once airborne while the jump input is held.
                drainTicks(client, source, 10, deadline);
                boolean airborne = false;
                boolean gliding = false;
                JsonObject elResult = null;
                long elDeadline = Math.min(deadline, System.currentTimeMillis() + 6000L);
                int stateLogs = 0;
                boolean flySent = false;
                int flySends = 0;
                long lastFlyAt = 0L;
                // First jump press from the ground; then a second fresh press while airborne
                // (some versions/input paths only start fall-flying on an air press).
                for (int press = 0; press < 2 && !gliding; press++) {
                    client.send(BridgeClient.setInput(0f, 0f, true, false, false));
                    long pressDeadline = Math.min(elDeadline, System.currentTimeMillis() + (press == 0 ? 2500L : 3500L));
                    while (System.currentTimeMillis() < pressDeadline && !gliding) {
                        JsonObject st = awaitPlayerStateJson(client, source, pressDeadline);
                        if (st == null) break;
                        elResult = st;
                        if (!st.get("onGround").getAsBoolean()) {
                            airborne = true;
                            long now = System.currentTimeMillis();
                            if (!gliding && flySends < 20 && now - lastFlyAt >= 150L) {
                                lastFlyAt = now;
                                flySends++;
                                flySent = true;
                                JsonObject flyReq = BridgeClient.message("elytra.fly");
                                flyReq.addProperty("requestId", "ops-elytra-fly-" + flySends);
                                client.send(flyReq);
                                System.out.println("GEO_OPS_PROBE_ELYTRA_FLY_SENT n=" + flySends);
                            }
                        }
                        gliding = st.has("flying") && st.get("flying").getAsBoolean();
                        if (stateLogs < 4) {
                            System.out.println("GEO_OPS_PROBE_ELYTRA_STATE press=" + press
                                    + " onGround=" + st.get("onGround") + " y=" + st.get("y")
                                    + " vy=" + (st.has("vy") ? st.get("vy") : "null")
                                    + " flying=" + (st.has("flying") ? st.get("flying") : "null")
                                    + " fallFlyingTicks=" + (st.has("fallFlyingTicks") ? st.get("fallFlyingTicks") : "null")
                                    + " inWater=" + (st.has("inWater") ? st.get("inWater") : "null"));
                            stateLogs++;
                        }
                        if (!gliding) drainTicks(client, source, 2, pressDeadline);
                    }
                    client.send(BridgeClient.releaseInput());
                    if (!gliding) drainTicks(client, source, 4, elDeadline);
                }
                System.out.println("GEO_OPS_PROBE_ELYTRA_AIRBORNE ok=" + airborne);
                System.out.println("GEO_OPS_PROBE_ELYTRA_RESULT flying=" + gliding
                        + " onGround=" + (elResult == null ? "null" : elResult.get("onGround"))
                        + " y=" + (elResult == null ? "null" : elResult.get("y"))
                        + " vy=" + (elResult == null || !elResult.has("vy") ? "null" : elResult.get("vy"))
                        + " inWater=" + (elResult == null || !elResult.has("inWater") ? "null" : elResult.get("inWater"))
                        + " inLava=" + (elResult == null || !elResult.has("inLava") ? "null" : elResult.get("inLava"))
                        + " fallFlyingTicks=" + (elResult == null || !elResult.has("fallFlyingTicks") ? "null"
                        : elResult.get("fallFlyingTicks"))
                        + " ok=" + gliding);
                if (!gliding) {
                    System.err.println("GEO_OPS_PROBE_FAILED elytra did not enter fall-flying");
                    return 1;
                }
                System.out.println("GEO_OPS_PROBE_ELYTRA_OK");
            }

            // 39) opt-in bed: sleep at midnight, wake after night skip, respawn near bed.
            if (System.getenv("MCAI_OPS_BED") == null) {
                System.out.println("GEO_OPS_PROBE_BED_SKIPPED reason=opt_in");
            } else {
                deadline = Math.max(deadline, System.currentTimeMillis() + 45000L);
                JsonObject bedState = awaitPlayerStateJson(client, source, deadline);
                int bedX = (int) Math.floor(bedState.get("x").getAsDouble()) + 2;
                int bedY = (int) Math.floor(bedState.get("y").getAsDouble());
                int bedZ = (int) Math.floor(bedState.get("z").getAsDouble());
                System.out.println("GEO_OPS_PROBE_BED_READY x=" + bedX + " y=" + bedY + " z=" + bedZ);
                drainTicks(client, source, 30, deadline);
                selectSlot(client, 0);
                drainTicks(client, source, 6, deadline);
                useBlock(client, bedX, bedY, bedZ);
                boolean sleepSeen = false;
                long sleepWait = Math.min(deadline, System.currentTimeMillis() + 6000L);
                while (System.currentTimeMillis() < sleepWait && !sleepSeen) {
                    JsonObject st = awaitPlayerStateJson(client, source, sleepWait);
                    if (st == null) break;
                    sleepSeen = st.has("sleeping") && st.get("sleeping").getAsBoolean();
                    if (!sleepSeen) drainTicks(client, source, 4, sleepWait);
                }
                System.out.println("GEO_OPS_PROBE_BED_SLEEP sleeping=" + sleepSeen);
                if (!sleepSeen) {
                    System.err.println("GEO_OPS_PROBE_FAILED bed did not start sleeping");
                    return 1;
                }
                boolean woke = false;
                long wakeWait = Math.min(deadline, System.currentTimeMillis() + 12000L);
                while (System.currentTimeMillis() < wakeWait && !woke) {
                    JsonObject st = awaitPlayerStateJson(client, source, wakeWait);
                    if (st == null) break;
                    woke = !st.has("sleeping") || !st.get("sleeping").getAsBoolean();
                    if (!woke) drainTicks(client, source, 8, wakeWait);
                }
                System.out.println("GEO_OPS_PROBE_BED_WAKE woke=" + woke);
                if (!woke) {
                    System.err.println("GEO_OPS_PROBE_FAILED bed did not finish sleeping/night skip");
                    return 1;
                }
                System.out.println("GEO_OPS_PROBE_BED_RESPAWN_READY");
                boolean bedDead = false;
                long bedDeadWait = Math.min(deadline, System.currentTimeMillis() + 8000L);
                while (System.currentTimeMillis() < bedDeadWait && !bedDead) {
                    JsonObject st = awaitPlayerStateJson(client, source, bedDeadWait);
                    if (st == null) break;
                    String screen = st.has("screen") ? st.get("screen").getAsString() : "";
                    float health = st.has("health") ? st.get("health").getAsFloat() : 20f;
                    if (screen.contains("DeathScreen") || health <= 0f) bedDead = true;
                }
                if (!bedDead) {
                    System.err.println("GEO_OPS_PROBE_FAILED bed respawn death screen did not appear");
                    return 1;
                }
                JsonObject bedRespawn = BridgeClient.message("player.respawn");
                bedRespawn.addProperty("requestId", "ops-bed-respawn");
                client.send(bedRespawn);
                awaitTerminalAction(client, source, "ops-bed-respawn", deadline);
                JsonObject bedAfter = null;
                boolean bedAlive = false;
                long bedRespawnWait = Math.min(deadline, System.currentTimeMillis() + 10000L);
                while (System.currentTimeMillis() < bedRespawnWait && !bedAlive) {
                    JsonObject st = awaitPlayerStateJson(client, source, bedRespawnWait);
                    if (st == null) break;
                    String screen = st.has("screen") ? st.get("screen").getAsString() : "";
                    boolean controllable = st.has("controllable") && st.get("controllable").getAsBoolean();
                    float health = st.has("health") ? st.get("health").getAsFloat() : 0f;
                    if (screen.isEmpty() && controllable && health > 0f) {
                        bedAlive = true;
                        bedAfter = st;
                    }
                }
                double bedDist = -1.0;
                if (bedAfter != null) {
                    double dx = bedAfter.get("x").getAsDouble() - (bedX + 0.5);
                    double dz = bedAfter.get("z").getAsDouble() - (bedZ + 0.5);
                    bedDist = Math.hypot(dx, dz);
                }
                boolean bedOk = bedAlive && bedDist >= 0.0 && bedDist <= 6.0;
                System.out.println("GEO_OPS_PROBE_BED_RESPAWN alive=" + bedAlive
                        + " dist=" + bedDist + " ok=" + bedOk);
                if (!bedOk) {
                    System.err.println("GEO_OPS_PROBE_FAILED player did not respawn near bed");
                    return 1;
                }
                System.out.println("GEO_OPS_PROBE_BED_OK");
            }

            System.out.println("GEO_OPS_PROBE_OK");
            return 0;
        }
    }

    private static int findHotbarSlot(JsonObject inv, String itemId) {
        if (inv == null) return -1;
        for (var element : inv.getAsJsonArray("slots")) {
            JsonObject slot = element.getAsJsonObject();
            if (itemId.equals(slot.get("itemId").getAsString()) && slot.get("slot").getAsInt() < 9) {
                return slot.get("slot").getAsInt();
            }
        }
        return -1;
    }

    private static JsonObject requestContainer(BridgeClient client, BridgeWorldStateSource source,
                                               String id, long deadline) throws Exception {
        JsonObject request = BridgeClient.message("request_container");
        request.addProperty("requestId", id);
        client.send(request);
        long limit = Math.min(deadline, System.currentTimeMillis() + 10000L);
        while (System.currentTimeMillis() < limit) {
            JsonObject message = client.read();
            if (message == null) throw new java.io.IOException("bridge closed while waiting for container");
            source.apply(message);
            if ("container_snapshot".equals(message.get("type").getAsString())
                    && id.equals(message.get("requestId").getAsString())) {
                return message;
            }
        }
        return null;
    }

    private static int findContainerSlot(JsonObject snapshot, String itemId) {
        if (snapshot == null) return -1;
        for (var element : snapshot.getAsJsonArray("slots")) {
            JsonObject slot = element.getAsJsonObject();
            if (itemId.equals(slot.get("itemId").getAsString())) return slot.get("slot").getAsInt();
        }
        return -1;
    }

    private static boolean isEmptySlot(String itemId) {
        return itemId == null || itemId.isEmpty() || "minecraft:air".equals(itemId);
    }

    private static String containerSlotItem(JsonObject snapshot, int slotId) {
        if (snapshot == null) return null;
        for (var element : snapshot.getAsJsonArray("slots")) {
            JsonObject slot = element.getAsJsonObject();
            if (slot.get("slot").getAsInt() == slotId) return slot.get("itemId").getAsString();
        }
        return null;
    }

    private static JsonObject requestEntities(BridgeClient client, BridgeWorldStateSource source,
                                              String id, int radius, long deadline) throws Exception {
        JsonObject request = BridgeClient.message("request_entities");
        request.addProperty("requestId", id);
        request.addProperty("radius", radius);
        client.send(request);
        long limit = Math.min(deadline, System.currentTimeMillis() + 5000L);
        while (System.currentTimeMillis() < limit) {
            JsonObject message = client.read();
            if (message == null) throw new java.io.IOException("bridge closed while waiting for entities");
            source.apply(message);
            if ("entities_snapshot".equals(message.get("type").getAsString())
                    && id.equals(message.get("requestId").getAsString())) {
                return message;
            }
        }
        return null;
    }

    private static JsonObject requestEntitiesDebug(BridgeClient client, BridgeWorldStateSource source,
                                                   String id, int radius, long deadline) throws Exception {
        JsonObject request = BridgeClient.message("request_entities");
        request.addProperty("requestId", id);
        request.addProperty("radius", radius);
        request.addProperty("debug", true);
        client.send(request);
        long limit = Math.min(deadline, System.currentTimeMillis() + 5000L);
        while (System.currentTimeMillis() < limit) {
            JsonObject message = client.read();
            if (message == null) throw new java.io.IOException("bridge closed while waiting for entities");
            source.apply(message);
            if ("entities_snapshot".equals(message.get("type").getAsString())
                    && id.equals(message.get("requestId").getAsString())) {
                return message;
            }
        }
        return null;
    }

    private static long findEntity(JsonObject snapshot, String type) {
        for (var element : snapshot.getAsJsonArray("entities")) {
            JsonObject entity = element.getAsJsonObject();
            if (type.equals(entity.get("type").getAsString())) {
                return entity.get("entityId").getAsLong();
            }
        }
        return -1;
    }

    private static void clickSlot(BridgeClient client, int slot, int button, String clickType) throws Exception {
        JsonObject message = BridgeClient.message("click_container_slot");
        message.addProperty("slot", slot);
        message.addProperty("button", button);
        message.addProperty("clickType", clickType);
        client.send(message);
    }

    private static void moveSlot(BridgeClient client, int fromSlot, int toSlot) throws Exception {
        JsonObject message = BridgeClient.message("inventory_move");
        message.addProperty("fromSlot", fromSlot);
        message.addProperty("toSlot", toSlot);
        client.send(message);
    }

    private static JsonObject containerSlotComponents(JsonObject snapshot, int slotId) {
        if (snapshot == null) return null;
        for (var element : snapshot.getAsJsonArray("slots")) {
            JsonObject slot = element.getAsJsonObject();
            if (slot.get("slot").getAsInt() == slotId && slot.has("components")
                    && slot.get("components").isJsonObject()) {
                return slot.getAsJsonObject("components");
            }
        }
        return null;
    }

    private static int containerSlotCount(JsonObject snapshot, int slotId) {
        if (snapshot == null) return 0;
        for (var element : snapshot.getAsJsonArray("slots")) {
            JsonObject slot = element.getAsJsonObject();
            if (slot.get("slot").getAsInt() == slotId) return slot.get("count").getAsInt();
        }
        return 0;
    }

    private static int findContainerSlotInRange(JsonObject snapshot, String itemId, int minSlot, int maxSlot) {
        if (snapshot == null) return -1;
        for (var element : snapshot.getAsJsonArray("slots")) {
            JsonObject slot = element.getAsJsonObject();
            int sid = slot.get("slot").getAsInt();
            if (sid >= minSlot && sid <= maxSlot && itemId.equals(slot.get("itemId").getAsString())) return sid;
        }
        return -1;
    }

    private static int findContainerSlotWithMinCount(JsonObject snapshot, String itemId, int minCount) {
        if (snapshot == null) return -1;
        for (var element : snapshot.getAsJsonArray("slots")) {
            JsonObject slot = element.getAsJsonObject();
            if (itemId.equals(slot.get("itemId").getAsString())
                    && slot.get("count").getAsInt() >= minCount) return slot.get("slot").getAsInt();
        }
        return -1;
    }

    private static boolean waitForScreen(BridgeClient client, BridgeWorldStateSource source, boolean open,
                                         long deadline) throws Exception {
        long limit = Math.min(deadline, System.currentTimeMillis() + 8000L);
        while (System.currentTimeMillis() < limit) {
            JsonObject message = client.read();
            if (message == null) throw new java.io.IOException("bridge closed while waiting for screen");
            source.apply(message);
            if ("player_state".equals(message.get("type").getAsString())) {
                boolean screenOpen = message.has("screen") && !message.get("screen").getAsString().isEmpty();
                if (screenOpen == open) return true;
            }
        }
        return false;
    }

    private static JsonObject openBlockScreen(BridgeClient client, BridgeWorldStateSource source,
                                              int x, int y, int z, int expectedSize, long deadline) throws Exception {
        JsonObject use = BridgeClient.message("action_use");
        use.addProperty("hand", "main");
        use.addProperty("x", x);
        use.addProperty("y", y);
        use.addProperty("z", z);
        use.addProperty("face", "up");
        use.addProperty("u", 0.5);
        use.addProperty("v", 0.5);
        client.send(use);
        if (!waitForScreen(client, source, true, deadline)) {
            return null;
        }
        long limit = Math.min(deadline, System.currentTimeMillis() + 8000L);
        while (System.currentTimeMillis() < limit) {
            JsonObject snapshot = requestContainer(client, source, "ops-open-menu", limit);
            if (snapshot != null && snapshot.has("size") && snapshot.get("size").getAsInt() >= expectedSize
                    && (!snapshot.has("containerId") || snapshot.get("containerId").getAsInt() != 0)) {
                return snapshot;
            }
            drainTicks(client, source, 4, limit);
        }
        return null;
    }

    private static JsonObject awaitContainerItem(BridgeClient client, BridgeWorldStateSource source,
                                                 String id, String itemId, long deadline) throws Exception {
        long limit = Math.min(deadline, System.currentTimeMillis() + 12000L);
        while (System.currentTimeMillis() < limit) {
            JsonObject snapshot = requestContainer(client, source, id, limit);
            if (snapshot != null && findContainerSlot(snapshot, itemId) >= 0) {
                return snapshot;
            }
            drainTicks(client, source, 8, limit);
        }
        return null;
    }

    private static void selectSlot(BridgeClient client, int slot) throws Exception {
        JsonObject message = BridgeClient.message("select_slot");
        message.addProperty("slot", slot);
        client.send(message);
    }

    private static void useBlock(BridgeClient client, int x, int y, int z) throws Exception {
        JsonObject use = BridgeClient.message("action_use");
        use.addProperty("hand", "main");
        use.addProperty("x", x);
        use.addProperty("y", y);
        use.addProperty("z", z);
        use.addProperty("face", "up");
        use.addProperty("u", 0.5);
        use.addProperty("v", 0.5);
        client.send(use);
    }

    private static void interactEntity(BridgeClient client, BridgeWorldStateSource source, long entityId,
                                       long deadline) throws Exception {
        JsonObject interact = BridgeClient.message("action_interact");
        interact.addProperty("entityId", entityId);
        interact.addProperty("hand", "main");
        client.send(interact);
    }

    private static int awaitHotbarItem(BridgeClient client, BridgeWorldStateSource source, String itemId,
                                       long deadline) throws Exception {
        // container snapshots only carry slots while the inventory screen is open; open it, wait for
        // open=true + item/move, then close so subsequent useBlock actions run with no screen.
        client.send(BridgeClient.message("open_inventory"));
        drainTicks(client, source, 8, Math.max(deadline, System.currentTimeMillis() + 2000L));
        long limit = Math.min(deadline, System.currentTimeMillis() + 10000L);
        int result = -1;
        while (System.currentTimeMillis() < limit) {
            JsonObject menu = requestContainer(client, source, "ops-hotbar-" + itemId, limit);
            if (menu != null && menu.has("open") && menu.get("open").getAsBoolean()) {
                int slot = findContainerSlotInRange(menu, itemId, 36, 44);
                if (slot >= 0) { result = slot - 36; break; }
                // Item may have landed in the main inventory when the hotbar was full
                // (e.g. many earlier phases); move it into any empty hotbar slot.
                int invSlot = findContainerSlotInRange(menu, itemId, 9, 35);
                int emptyHotbar = -1;
                for (int h = 36; h <= 44; h++) {
                    if (isEmptySlot(containerSlotItem(menu, h))) {
                        emptyHotbar = h;
                        break;
                    }
                }
                if (invSlot >= 0 && emptyHotbar >= 0) {
                    JsonObject move = BridgeClient.message("move_item");
                    move.addProperty("fromSlot", invSlot);
                    move.addProperty("toSlot", emptyHotbar);
                    move.addProperty("button", 0);
                    client.send(move);
                    drainTicks(client, source, 8, Math.max(limit, System.currentTimeMillis() + 2000L));
                    result = emptyHotbar - 36;
                    break;
                }
            }
            drainTicks(client, source, 6, limit);
        }
        client.send(BridgeClient.message("close_screen"));
        drainTicks(client, source, 8, Math.max(deadline, System.currentTimeMillis() + 2000L));
        return result;
    }

    private static JsonObject awaitTerminalAction(BridgeClient client, BridgeWorldStateSource source,
                                                  String requestId, long deadline) throws Exception {
        long limit = Math.min(deadline, System.currentTimeMillis() + 10000L);
        while (System.currentTimeMillis() < limit) {
            JsonObject message = client.read();
            if (message == null) throw new java.io.IOException("bridge closed while waiting for action_result");
            source.apply(message);
            if ("action_result".equals(message.get("type").getAsString())
                    && requestId.equals(message.get("requestId").getAsString())) {
                String status = message.get("status").getAsString();
                if ("COMPLETED".equals(status) || "FAILED".equals(status) || "REJECTED".equals(status)) {
                    return message;
                }
            }
        }
        return null;
    }

    private static void sendInput(BridgeClient client, float forward, float sideways, boolean jump,
                                  boolean sneak, boolean sprint) throws Exception {
        JsonObject input = BridgeClient.message("set_input");
        input.addProperty("forward", forward);
        input.addProperty("sideways", sideways);
        input.addProperty("jump", jump);
        input.addProperty("sneak", sneak);
        input.addProperty("sprint", sprint);
        client.send(input);
    }

    private static JsonObject awaitPlayerStateJson(BridgeClient client, BridgeWorldStateSource source,
                                                   long deadline) throws Exception {
        long limit = Math.min(deadline, System.currentTimeMillis() + 4000L);
        while (System.currentTimeMillis() < limit) {
            JsonObject message = client.read();
            if (message == null) throw new java.io.IOException("bridge closed while waiting for player_state");
            source.apply(message);
            if ("player_state".equals(message.get("type").getAsString())) return message;
        }
        return null;
    }

    private static PlayerState awaitPlayerState(BridgeClient client, BridgeWorldStateSource source,
                                                long deadline) throws Exception {
        long limit = Math.min(deadline, System.currentTimeMillis() + 4000L);
        while (System.currentTimeMillis() < limit) {
            JsonObject message = client.read();
            if (message == null) throw new java.io.IOException("bridge closed while waiting for player_state");
            source.apply(message);
            if ("player_state".equals(message.get("type").getAsString())) {
                return PlayerState.from(message);
            }
        }
        return null;
    }

    private static boolean awaitPassenger(BridgeClient client, BridgeWorldStateSource source, boolean expected,
                                          long deadline) throws Exception {
        long limit = Math.min(deadline, System.currentTimeMillis() + 8000L);
        while (System.currentTimeMillis() < limit) {
            JsonObject message = client.read();
            if (message == null) throw new java.io.IOException("bridge closed while waiting for passenger state");
            source.apply(message);
            if ("player_state".equals(message.get("type").getAsString())) {
                boolean passenger = message.has("passenger") && message.get("passenger").getAsBoolean();
                if (passenger == expected) return true;
            }
        }
        return false;
    }

    private static JsonObject awaitMessage(BridgeClient client, BridgeWorldStateSource source, String type,
                                           String requestId, long deadline) throws Exception {
        long limit = Math.min(deadline, System.currentTimeMillis() + 10000L);
        while (System.currentTimeMillis() < limit) {
            JsonObject message = client.read();
            if (message == null) throw new java.io.IOException("bridge closed while waiting for " + type);
            source.apply(message);
            if (type.equals(message.get("type").getAsString())
                    && (requestId == null || requestId.equals(message.get("requestId").getAsString()))) {
                return message;
            }
        }
        return null;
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
        long limit = Math.min(deadline, System.currentTimeMillis() + Math.max(5000L, ticks * 100L + 2000L));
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
