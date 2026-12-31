package io.mcai.bridge.protocol.unified;

import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import io.mcai.bridge.protocol.BridgeClient;
import io.mcai.bridge.protocol.BridgeEndpoint;
import io.mcai.bridge.protocol.PlayerState;

import java.io.Closeable;
import java.io.IOException;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.concurrent.atomic.AtomicLong;

/**
 * Callable control-side facade for external agents. It wraps the loopback BridgeClient and turns
 * the protocol into synchronous observe/execute calls that return real action_result evidence.
 *
 * <p>Single-threaded use only: reads are performed by the calling thread while waiting for the
 * matching response; unrelated frames are buffered/updated (latest player_state, block deltas,
 * action results) so no message is lost. This is intentionally a thin client: game logic and
 * action verification stay in the client-side agent.
 */
public final class UnifiedControlClient implements Closeable {
    private final BridgeClient bridge;
    private final AtomicLong sequence = new AtomicLong();
    private final Map<String, ActionResult> results = new LinkedHashMap<>();
    private final Map<Integer, String> shapeBlockIds = new LinkedHashMap<>();
    private final List<ActionResult> history = new ArrayList<>();
    private PlayerState latestPlayer;
    private JsonObject lastPlayerMessage;
    private long latestTick = -1;
    private JsonObject lastBlockDelta;
    private CapabilitySnapshot capabilities;
    private ActionResult lastAction;

    private UnifiedControlClient(BridgeClient bridge) {
        this.bridge = bridge;
    }

    public static UnifiedControlClient connect(BridgeEndpoint endpoint) throws IOException {
        return new UnifiedControlClient(BridgeClient.connect(endpoint));
    }

    public JsonObject hello() {
        return bridge.hello();
    }

    @Override public void close() throws IOException {
        bridge.close();
    }

    public PlayerState latestPlayer() { return latestPlayer; }
    public JsonObject lastPlayerMessage() { return lastPlayerMessage; }

    /** Optional additive experience/food fields from the latest player_state, or null if absent. */
    public PlayerExperience playerExperience() {
        return PlayerExperience.from(lastPlayerMessage);
    }

    /** Optional additive survival fields from the latest player_state, or null if absent. */
    public PlayerVitals playerVitals() {
        return PlayerVitals.from(lastPlayerMessage);
    }

    /** Optional enchanting options from a container_snapshot; empty when absent. */
    public List<EnchantOption> enchantOptions(JsonObject containerSnapshot) {
        return EnchantOption.listFrom(containerSnapshot);
    }

    /** Optional additive components of one slot in an inventory/container snapshot; null if absent. */
    public SlotComponents slotComponents(JsonObject snapshot, int slotId) {
        if (snapshot == null || !snapshot.has("slots")) return null;
        for (var element : snapshot.getAsJsonArray("slots")) {
            JsonObject slot = element.getAsJsonObject();
            if (slot.has("slot") && slot.get("slot").getAsInt() == slotId) return SlotComponents.fromSlot(slot);
        }
        return null;
    }
    public long latestTick() { return latestTick; }
    public JsonObject lastBlockDelta() { return lastBlockDelta; }

    /** Resolve a blocks_snapshot position through shape_entry block ids seen on the stream. */
    public String blockIdAt(JsonObject blocksSnapshot, int x, int y, int z) {
        if (blocksSnapshot == null || !blocksSnapshot.has("states")) return null;
        int minX = blocksSnapshot.get("minX").getAsInt();
        int minY = blocksSnapshot.get("minY").getAsInt();
        int minZ = blocksSnapshot.get("minZ").getAsInt();
        int sizeX = blocksSnapshot.get("sizeX").getAsInt();
        int sizeY = blocksSnapshot.get("sizeY").getAsInt();
        int sizeZ = blocksSnapshot.get("sizeZ").getAsInt();
        if (x < minX || y < minY || z < minZ || x >= minX + sizeX || y >= minY + sizeY
                || z >= minZ + sizeZ) return null;
        int index = (((y - minY) * sizeZ + (z - minZ)) * sizeX + (x - minX));
        var states = blocksSnapshot.getAsJsonArray("states");
        if (index >= states.size()) return null;
        int stateId = states.get(index).getAsInt();
        return shapeBlockIds.get(stateId);
    }
    public CapabilitySnapshot capabilities() { return capabilities; }
    public ActionResult lastAction() { return lastAction; }
    public List<ActionResult> actionHistory() { return List.copyOf(history); }

    /** Pumps all currently buffered frames without blocking. Returns number of frames processed. */
    public int drain() throws IOException {
        int count = 0;
        JsonObject message;
        while ((message = bridge.poll()) != null) {
            ingest(message);
            count++;
        }
        return count;
    }

    /** Reads until a player_state matching the predicate arrives (or timeout); keeps state updated. */
    public PlayerState awaitPlayerState(java.util.function.Predicate<PlayerState> predicate, long timeoutMs)
            throws IOException {
        long deadline = System.currentTimeMillis() + Math.max(0L, timeoutMs);
        while (true) {
            JsonObject message = nextMessage(deadline);
            if (message == null) return null;
            ingest(message);
            if (latestPlayer != null && predicate.test(latestPlayer)) return latestPlayer;
        }
    }

    public PlayerState awaitControllablePlayerState(long timeoutMs) throws IOException {
        return awaitPlayerState(p -> p.onGround() && p.controllable(), timeoutMs);
    }

    public JsonObject sendRaw(JsonObject message) throws IOException {
        bridge.send(message);
        return message;
    }

    public void setInput(float forward, float sideways, boolean jump, boolean sneak, boolean sprint)
            throws IOException {
        JsonObject command = BridgeClient.message("set_input");
        command.addProperty("forward", forward);
        command.addProperty("sideways", sideways);
        command.addProperty("jump", jump);
        command.addProperty("sneak", sneak);
        command.addProperty("sprint", sprint);
        bridge.send(command);
    }

    public void setLook(float yaw, float pitch) throws IOException {
        JsonObject command = BridgeClient.message("set_look");
        command.addProperty("yaw", yaw);
        command.addProperty("pitch", pitch);
        bridge.send(command);
    }

    public void releaseInput() throws IOException {
        bridge.send(BridgeClient.message("release_input"));
    }

    public CapabilitySnapshot requestCapabilities(long timeoutMs) throws IOException {
        JsonObject request = BridgeClient.message(UnifiedOperations.MESSAGE_CAPABILITY_REQUEST);
        request.addProperty("requestId", nextRequestId("cap"));
        JsonObject response = requestAndAwait(request, UnifiedOperations.MESSAGE_CAPABILITY_SNAPSHOT, timeoutMs);
        if (response == null) return capabilities;
        capabilities = CapabilitySnapshot.from(response);
        return capabilities;
    }

    public JsonObject requestInventory(long timeoutMs) throws IOException {
        String requestId = nextRequestId("inv");
        JsonObject request = BridgeClient.message("request_inventory");
        request.addProperty("requestId", requestId);
        return requestAndAwaitMatching(request, "inventory_snapshot", requestId, timeoutMs);
    }

    public JsonObject requestBlocks(int minX, int minY, int minZ, int maxX, int maxY, int maxZ, long timeoutMs)
            throws IOException {
        String requestId = nextRequestId("blocks");
        JsonObject request = BridgeClient.message("request_blocks");
        request.addProperty("requestId", requestId);
        request.addProperty("minX", minX);
        request.addProperty("minY", minY);
        request.addProperty("minZ", minZ);
        request.addProperty("maxX", maxX);
        request.addProperty("maxY", maxY);
        request.addProperty("maxZ", maxZ);
        return requestAndAwaitMatching(request, "blocks_snapshot", requestId, timeoutMs);
    }

    public JsonObject requestEntities(int radius, long timeoutMs) throws IOException {
        String requestId = nextRequestId("entities");
        JsonObject request = BridgeClient.message("request_entities");
        request.addProperty("requestId", requestId);
        request.addProperty("radius", radius);
        return requestAndAwaitMatching(request, "entities_snapshot", requestId, timeoutMs);
    }

    public JsonObject requestContainer(Integer x, Integer y, Integer z, long timeoutMs) throws IOException {
        String requestId = nextRequestId("container");
        JsonObject request = BridgeClient.message("request_container");
        request.addProperty("requestId", requestId);
        if (x != null && y != null && z != null) {
            request.addProperty("x", x);
            request.addProperty("y", y);
            request.addProperty("z", z);
        }
        return requestAndAwaitMatching(request, "container_snapshot", requestId, timeoutMs);
    }

    /**
     * Sends one action command and waits for its terminal action_result. STARTED/ACCEPTED
     * intermediate results are recorded but not returned; timeout produces a FAILED/TIMEOUT
     * ActionResult so external agents never mistake silence for success.
     */
    public ActionResult executeAction(String action, JsonObject arguments, long timeoutMs) throws IOException {
        if (action == null || action.isBlank()) throw new IllegalArgumentException("action required");
        JsonObject command = arguments == null ? new JsonObject() : arguments.deepCopy();
        String requestId = command.has("requestId") ? command.get("requestId").getAsString() : nextRequestId("act");
        command.addProperty("type", action);
        command.addProperty("requestId", requestId);
        bridge.send(command);
        long deadline = System.currentTimeMillis() + Math.max(0L, timeoutMs);
        while (true) {
            JsonObject message = nextMessage(deadline);
            if (message == null) {
                ActionResult timeout = new ActionResult(requestId, action, ActionStatus.FAILED,
                        (int) Math.max(0, latestTick), "timed out waiting for action_result", "TIMEOUT",
                        new JsonObject());
                lastAction = timeout;
                return timeout;
            }
            ingest(message);
            if ("action_result".equals(type(message)) && requestId.equals(string(message, "requestId"))) {
                ActionResult result = ActionResult.from(message);
                lastAction = result;
                results.put(requestId, result);
                if (result.status() == ActionStatus.COMPLETED || result.status() == ActionStatus.FAILED
                        || result.status() == ActionStatus.REJECTED) {
                    return result;
                }
            }
        }
    }

    /**
     * Outer unified operation API: one OperationResult for observations and actions. For wire
     * compatibility with the current agent, action operations are sent as their direct command
     * (type + requestId) and mapped from action_result; observation operations use the existing
     * request/snapshot messages. No silence is treated as success.
     */
    public OperationResult executeOperation(String operation, JsonObject arguments, long timeoutMs)
            throws IOException {
        if (operation == null || operation.isBlank()) throw new IllegalArgumentException("operation required");
        JsonObject args = arguments == null ? new JsonObject() : arguments.deepCopy();
        if (UnifiedOperations.PLAYER_EXPERIENCE.equals(operation)) {
            if (lastPlayerMessage == null) awaitPlayerState(p -> true, timeoutMs);
            PlayerExperience experience = playerExperience();
            if (experience == null) {
                return operationFailure(operation, ExecutionState.UNSUPPORTED,
                        "experience fields absent from player_state",
                        new ApiError("NOT_VERIFIED", "player_state has no experience fields", false,
                                ErrorReason.NOT_VERIFIED));
            }
            return new OperationResult(operation, operation, ExecutionState.VERIFIED, true,
                    "experience fields observed in player_state", null, experience.toJson(), latestTick);
        }
        if (isActionOperation(operation) || UnifiedOperations.PLAYER_STATE.equals(operation)
                || UnifiedOperations.INVENTORY.equals(operation)
                || UnifiedOperations.CONTAINER.equals(operation)
                || UnifiedOperations.CAPABILITY_DISCOVERY.equals(operation)
                || UnifiedOperations.WORLD_BLOCKS.equals(operation)
                || UnifiedOperations.ENTITIES.equals(operation)) {
            return executeNativeOperation(operation, args, timeoutMs);
        }
        if (UnifiedOperations.ITEM_PICKUP.equals(operation)) {
            return waitForPickup(operation, args, timeoutMs);
        }
        return operationFailure(operation, ExecutionState.UNSUPPORTED,
                "unknown unified operation: " + operation,
                new ApiError("NOT_IMPLEMENTED", "operation not implemented: " + operation, false,
                        ErrorReason.NOT_IMPLEMENTED));
    }

    private OperationResult executeNativeOperation(String operation, JsonObject args, long timeoutMs)
            throws IOException {
        String requestId = nextRequestId("op");
        JsonObject request = new JsonObject();
        request.addProperty("type", UnifiedOperations.MESSAGE_OPERATION_REQUEST);
        request.addProperty("requestId", requestId);
        request.addProperty("operation", operation);
        request.add("arguments", args.deepCopy());
        bridge.send(request);
        long deadline = System.currentTimeMillis() + Math.max(0L, timeoutMs);
        while (true) {
            JsonObject message = nextMessage(deadline);
            if (message == null) {
                return new OperationResult(requestId, operation, ExecutionState.TIMEOUT, false,
                        "timed out waiting for operation_result",
                        new ApiError("TIMEOUT", "no operation_result within " + timeoutMs + "ms", false,
                                ErrorReason.TIMEOUT), new JsonObject(), latestTick);
            }
            ingest(message);
            if (UnifiedOperations.MESSAGE_OPERATION_RESULT.equals(type(message))
                    && requestId.equals(string(message, "requestId"))) {
                return OperationResult.from(message);
            }
        }
    }

    private OperationResult executeActionOperation(String operation, JsonObject args, long timeoutMs)
            throws IOException {
        if (UnifiedOperations.ITEM_USE.equals(operation)) {
            boolean hold = args.has("holdTicks");
            JsonObject commandArgs = args.deepCopy();
            if (hold) {
                commandArgs.addProperty("ticks", commandArgs.get("holdTicks").getAsInt());
                commandArgs.remove("holdTicks");
                return mapActionResult(operation, executeWireAction(UnifiedOperations.ACTION_USE_HOLD,
                        commandArgs, timeoutMs));
            }
            return mapActionResult(operation, executeWireAction(UnifiedOperations.ACTION_USE,
                    commandArgs, timeoutMs));
        }
        return mapActionResult(operation, executeWireAction(operation, args, timeoutMs));
    }

    private ActionResult executeWireAction(String wireAction, JsonObject args, long timeoutMs) throws IOException {
        return executeAction(wireAction, args, timeoutMs);
    }

    private OperationResult mapActionResult(String operation, ActionResult result) {
        JsonObject observation = result.stateDelta() == null ? new JsonObject() : result.stateDelta().deepCopy();
        long tick = latestTick;
        if (result.status() == ActionStatus.COMPLETED) {
            return new OperationResult(result.requestId(), operation, ExecutionState.VERIFIED, true,
                    result.reason().isEmpty() ? "action completed with stateDelta" : result.reason(),
                    null, observation, tick);
        }
        if (result.status() == ActionStatus.ACCEPTED || result.status() == ActionStatus.STARTED) {
            return new OperationResult(result.requestId(), operation, ExecutionState.RUNNING, false,
                    result.reason(), null, observation, tick);
        }
        ExecutionState state = result.status() == ActionStatus.REJECTED
                && ("UNSUPPORTED".equals(result.errorCode()) || "NOT_IMPLEMENTED".equals(result.errorCode()))
                ? ExecutionState.UNSUPPORTED
                : (result.status() == ActionStatus.REJECTED ? ExecutionState.FAILED : ExecutionState.FAILED);
        ErrorReason reason = switch (result.errorCode()) {
            case "UNSUPPORTED" -> ErrorReason.NOT_IMPLEMENTED;
            case "NOT_IMPLEMENTED" -> ErrorReason.NOT_IMPLEMENTED;
            case "TIMEOUT" -> ErrorReason.TIMEOUT;
            case "INVALID_ARGUMENT" -> ErrorReason.INVALID_ARGUMENT;
            case "NOT_VERIFIED" -> ErrorReason.NOT_VERIFIED;
            case "ENVIRONMENT_MISSING" -> ErrorReason.ENVIRONMENT_MISSING;
            case "VERSION_UNSUPPORTED" -> ErrorReason.VERSION_UNSUPPORTED;
            case "LOADER_UNSUPPORTED" -> ErrorReason.LOADER_UNSUPPORTED;
            case "DISABLED_BY_CONFIGURATION" -> ErrorReason.DISABLED_BY_CONFIGURATION;
            case "PROTOCOL_UNSUPPORTED" -> ErrorReason.PROTOCOL_UNSUPPORTED;
            default -> ErrorReason.ACTION_FAILED;
        };
        String code = result.errorCode().isEmpty() ? "ACTION_FAILED" : result.errorCode();
        String message = result.reason().isEmpty() ? "action " + result.action() + " " + result.status() : result.reason();
        return new OperationResult(result.requestId(), operation, state, false, result.reason(),
                new ApiError(code, message, false, reason), observation, tick);
    }

    private OperationResult waitForPickup(String operation, JsonObject args, long timeoutMs) throws IOException {
        String itemId = args.has("itemId") ? args.get("itemId").getAsString() : "";
        long deadline = System.currentTimeMillis() + Math.max(0L, timeoutMs);
        JsonObject before = requestInventory(Math.max(1L, deadline - System.currentTimeMillis()));
        int baseline = before == null ? 0 : itemCount(before, itemId);
        while (System.currentTimeMillis() < deadline) {
            JsonObject after = requestInventory(Math.max(1L, deadline - System.currentTimeMillis()));
            if (after != null && itemCount(after, itemId) > baseline) {
                JsonObject observation = after.deepCopy();
                observation.addProperty("itemId", itemId);
                observation.addProperty("beforeCount", baseline);
                observation.addProperty("afterCount", itemCount(after, itemId));
                return new OperationResult(operation, operation, ExecutionState.VERIFIED, true,
                        "pickup verified by inventory_snapshot delta", null, observation, latestTick);
            }
            try {
                Thread.sleep(20L);
            } catch (InterruptedException interrupted) {
                Thread.currentThread().interrupt();
                break;
            }
        }
        return operationFailure(operation, ExecutionState.TIMEOUT,
                "no inventory increase for item " + itemId + " within " + timeoutMs + "ms",
                new ApiError("TIMEOUT", "pickup not observed within " + timeoutMs + "ms", false,
                        ErrorReason.TIMEOUT));
    }

    private static int itemCount(JsonObject inventorySnapshot, String itemId) {
        if (inventorySnapshot == null || !inventorySnapshot.has("slots")) return 0;
        int total = 0;
        for (var element : inventorySnapshot.getAsJsonArray("slots")) {
            JsonObject slot = element.getAsJsonObject();
            if (slot.has("itemId") && itemId.equals(slot.get("itemId").getAsString())) {
                total += slot.has("count") ? slot.get("count").getAsInt() : 1;
            }
        }
        return total;
    }

    private static boolean isActionOperation(String operation) {
        return switch (operation) {
            case UnifiedOperations.ACTION_BREAK, UnifiedOperations.SELECT_SLOT,
                    UnifiedOperations.ACTION_DROP, UnifiedOperations.CLICK_CONTAINER_SLOT,
                    UnifiedOperations.ACTION_INTERACT, UnifiedOperations.ACTION_USE,
                    UnifiedOperations.ACTION_ATTACK, UnifiedOperations.ACTION_USE_HOLD,
                    UnifiedOperations.INVENTORY_MOVE_COMMAND, UnifiedOperations.INVENTORY_EQUIP_COMMAND,
                    UnifiedOperations.ITEM_USE, UnifiedOperations.CLICK_MENU_BUTTON,
                    UnifiedOperations.ANVIL_RENAME, UnifiedOperations.BLOCK_BREAK,
                    UnifiedOperations.BLOCK_PLACE, UnifiedOperations.ITEM_DROP,
                    UnifiedOperations.ENTITY_ATTACK, UnifiedOperations.ENTITY_INTERACT,
                    UnifiedOperations.INVENTORY_MOVE, UnifiedOperations.INVENTORY_EQUIP,
                    UnifiedOperations.HOTBAR_EQUIP, UnifiedOperations.PLAYER_RESPAWN,
                    UnifiedOperations.SHIELD_BLOCK, UnifiedOperations.GAME_MODE,
                    UnifiedOperations.TRADE_SELECT, UnifiedOperations.BEACON_EFFECT,
                    UnifiedOperations.ELYTRA_FLY -> true;
            default -> false;
        };
    }

    private static OperationResult operationFailure(String operation, ExecutionState state, String detail,
                                                    ApiError error) {
        return new OperationResult(operation, operation, state, false, detail, error, new JsonObject(), -1L);
    }

    public ActionResult actionUse(String hand, long timeoutMs) throws IOException {
        JsonObject args = new JsonObject();
        if (hand != null) args.addProperty("hand", hand);
        return executeAction(UnifiedOperations.ACTION_USE, args, timeoutMs);
    }

    public ActionResult actionUseHold(String hand, int ticks, long timeoutMs) throws IOException {
        JsonObject args = new JsonObject();
        if (hand != null) args.addProperty("hand", hand);
        args.addProperty("ticks", ticks);
        return executeAction(UnifiedOperations.ACTION_USE_HOLD, args, timeoutMs);
    }

    public ActionResult clickMenuButton(int buttonId, long timeoutMs) throws IOException {
        JsonObject args = new JsonObject();
        args.addProperty("buttonId", buttonId);
        return executeAction(UnifiedOperations.CLICK_MENU_BUTTON, args, timeoutMs);
    }

    public ActionResult anvilRename(String text, long timeoutMs) throws IOException {
        JsonObject args = new JsonObject();
        args.addProperty("text", text == null ? "" : text);
        return executeAction(UnifiedOperations.ANVIL_RENAME, args, timeoutMs);
    }

    public OperationResult respawnPlayer(long timeoutMs) throws IOException {
        return executeOperation(UnifiedOperations.PLAYER_RESPAWN, new JsonObject(), timeoutMs);
    }

    public OperationResult shieldBlock(int ticks, String hand, long timeoutMs) throws IOException {
        JsonObject args = new JsonObject();
        args.addProperty("ticks", ticks);
        if (hand != null) args.addProperty("hand", hand);
        return executeOperation(UnifiedOperations.SHIELD_BLOCK, args, timeoutMs);
    }

    public OperationResult fishingState(long timeoutMs) throws IOException {
        OperationResult entities = executeOperation(UnifiedOperations.ENTITIES, new JsonObject(), timeoutMs);
        JsonObject observation = new JsonObject();
        int count = 0;
        boolean biting = false;
        if (entities.verified() && entities.observation().has("entities")) {
            for (JsonElement element : entities.observation().getAsJsonArray("entities")) {
                JsonObject entity = element.getAsJsonObject();
                if (entity.has("type") && entity.get("type").getAsString().endsWith(":fishing_bobber")) {
                    count++;
                    if (entity.has("bobberBiting") && entity.get("bobberBiting").getAsBoolean()) biting = true;
                    for (String field : new String[] {"bobberBiting", "bobberNibble", "bobberTimeUntilHooked",
                            "bobberOpenWater", "bobberHooked"}) {
                        if (entity.has(field)) observation.add(field, entity.get(field));
                    }
                }
            }
        }
        observation.addProperty("bobberPresent", count > 0);
        observation.addProperty("bobberCount", count);
        observation.addProperty("biteObserved", biting);
        if (!entities.verified()) {
            return new OperationResult(UnifiedOperations.FISHING_STATE, UnifiedOperations.FISHING_STATE,
                    entities.state(), false, entities.detail(), entities.error(), observation, entities.tick());
        }
        return new OperationResult(UnifiedOperations.FISHING_STATE, UnifiedOperations.FISHING_STATE,
                ExecutionState.VERIFIED, true, "fishing bobber presence observed via world.entities",
                null, observation, entities.tick());
    }

    public OperationResult villagerTrades(long timeoutMs) throws IOException {
        return executeOperation(UnifiedOperations.VILLAGER_TRADES, new JsonObject(), timeoutMs);
    }

    public OperationResult elytraFly(long timeoutMs) throws IOException {
        return executeOperation(UnifiedOperations.ELYTRA_FLY, new JsonObject(), timeoutMs);
    }

    public OperationResult beaconEffect(String primaryEffect, long timeoutMs) throws IOException {
        JsonObject args = new JsonObject();
        if (primaryEffect != null) args.addProperty("primary", primaryEffect);
        return executeOperation(UnifiedOperations.BEACON_EFFECT, args, timeoutMs);
    }

    public OperationResult selectTrade(int offerIndex, long timeoutMs) throws IOException {
        JsonObject args = new JsonObject();
        args.addProperty("offerIndex", offerIndex);
        return executeOperation(UnifiedOperations.TRADE_SELECT, args, timeoutMs);
    }

    public OperationResult setGameMode(String mode, long timeoutMs) throws IOException {
        JsonObject args = new JsonObject();
        args.addProperty("mode", mode == null ? "" : mode);
        return executeOperation(UnifiedOperations.GAME_MODE, args, timeoutMs);
    }

    public ActionResult actionAttack(int entityId, long timeoutMs) throws IOException {
        JsonObject args = new JsonObject();
        args.addProperty("entityId", entityId);
        return executeAction(UnifiedOperations.ACTION_ATTACK, args, timeoutMs);
    }

    public ActionResult actionBreak(int x, int y, int z, String face, long timeoutMs) throws IOException {
        JsonObject args = new JsonObject();
        args.addProperty("x", x);
        args.addProperty("y", y);
        args.addProperty("z", z);
        if (face != null) args.addProperty("face", face);
        return executeAction(UnifiedOperations.ACTION_BREAK, args, timeoutMs);
    }

    public ActionResult selectSlot(int slot, long timeoutMs) throws IOException {
        JsonObject args = new JsonObject();
        args.addProperty("slot", slot);
        return executeAction(UnifiedOperations.SELECT_SLOT, args, timeoutMs);
    }

    public ActionResult actionDrop(Integer slot, boolean all, long timeoutMs) throws IOException {
        JsonObject args = new JsonObject();
        if (slot != null) args.addProperty("slot", slot);
        args.addProperty("all", all);
        return executeAction(UnifiedOperations.ACTION_DROP, args, timeoutMs);
    }

    public ActionResult clickContainerSlot(int slot, int button, String clickType, long timeoutMs)
            throws IOException {
        JsonObject args = new JsonObject();
        args.addProperty("slot", slot);
        args.addProperty("button", button);
        if (clickType != null) args.addProperty("clickType", clickType);
        return executeAction(UnifiedOperations.CLICK_CONTAINER_SLOT, args, timeoutMs);
    }

    public ActionResult actionInteract(Integer entityId, String hand, long timeoutMs) throws IOException {
        JsonObject args = new JsonObject();
        if (entityId != null) args.addProperty("entityId", entityId);
        if (hand != null) args.addProperty("hand", hand);
        return executeAction(UnifiedOperations.ACTION_INTERACT, args, timeoutMs);
    }

    public ActionResult inventoryMove(int fromSlot, int toSlot, int button, long timeoutMs) throws IOException {
        JsonObject args = new JsonObject();
        args.addProperty("fromSlot", fromSlot);
        args.addProperty("toSlot", toSlot);
        args.addProperty("button", button);
        return executeAction(UnifiedOperations.INVENTORY_MOVE_COMMAND, args, timeoutMs);
    }

    public ActionResult inventoryEquip(int slot, int armorSlot, long timeoutMs) throws IOException {
        JsonObject args = new JsonObject();
        args.addProperty("slot", slot);
        args.addProperty("armorSlot", armorSlot);
        return executeAction(UnifiedOperations.INVENTORY_EQUIP_COMMAND, args, timeoutMs);
    }

    private JsonObject requestAndAwait(JsonObject request, String responseType, long timeoutMs) throws IOException {
        bridge.send(request);
        long deadline = System.currentTimeMillis() + Math.max(0L, timeoutMs);
        while (true) {
            JsonObject message = nextMessage(deadline);
            if (message == null) return null;
            ingest(message);
            if (responseType.equals(type(message))) return message;
        }
    }

    private JsonObject requestAndAwaitMatching(JsonObject request, String responseType, String requestId,
                                               long timeoutMs) throws IOException {
        bridge.send(request);
        long deadline = System.currentTimeMillis() + Math.max(0L, timeoutMs);
        while (true) {
            JsonObject message = nextMessage(deadline);
            if (message == null) return null;
            ingest(message);
            if (responseType.equals(type(message)) && requestId.equals(string(message, "requestId"))) {
                return message;
            }
        }
    }

    private JsonObject nextMessage(long deadlineMs) throws IOException {
        while (true) {
            JsonObject message = bridge.poll();
            if (message != null) return message;
            if (System.currentTimeMillis() >= deadlineMs) return null;
            try {
                Thread.sleep(10L);
            } catch (InterruptedException interrupted) {
                Thread.currentThread().interrupt();
                return null;
            }
        }
    }

    private void ingest(JsonObject message) {
        String type = type(message);
        if ("action_result".equals(type)) {
            try {
                ActionResult result = ActionResult.from(message);
                results.put(result.requestId(), result);
                history.add(result);
                if (result.status() != ActionStatus.ACCEPTED && result.status() != ActionStatus.STARTED) {
                    lastAction = result;
                }
            } catch (RuntimeException ignored) {
                // Malformed result stays in the raw stream; caller timeout/error handling applies.
            }
            return;
        }
        if ("player_state".equals(type)) {
            try {
                latestPlayer = PlayerState.from(message);
                lastPlayerMessage = message.deepCopy();
                latestTick = latestPlayer.tick();
            } catch (RuntimeException ignored) {
                // ignore malformed frame
            }
            return;
        }
        if ("capabilities_snapshot".equals(type)) {
            try {
                capabilities = CapabilitySnapshot.from(message);
            } catch (RuntimeException ignored) {
                // ignore malformed frame
            }
            return;
        }
        if ("block_delta".equals(type)) {
            lastBlockDelta = message.deepCopy();
        }
        if ("shape_entry".equals(type) && message.has("stateId") && message.has("blockId")) {
            shapeBlockIds.put(message.get("stateId").getAsInt(), message.get("blockId").getAsString());
        }
    }

    private String nextRequestId(String prefix) {
        return prefix + "-" + sequence.incrementAndGet();
    }

    private static String type(JsonObject message) {
        return message.has("type") ? message.get("type").getAsString() : "";
    }

    private static String string(JsonObject message, String key) {
        return message.has(key) && !message.get(key).isJsonNull() ? message.get(key).getAsString() : "";
    }
}
