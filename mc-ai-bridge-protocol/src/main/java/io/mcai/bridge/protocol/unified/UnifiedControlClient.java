package io.mcai.bridge.protocol.unified;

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
    private final List<ActionResult> history = new ArrayList<>();
    private PlayerState latestPlayer;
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
    public long latestTick() { return latestTick; }
    public JsonObject lastBlockDelta() { return lastBlockDelta; }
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
        return awaitPlayerState(p -> p.onGround(), timeoutMs);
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
