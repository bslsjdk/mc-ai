package io.mcai.task;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;

import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Deque;
import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.function.Consumer;

/**
 * Action queue/verification engine driven only by the service main loop. No threads; every send
 * goes through {@code sender} on the main loop (HTTP/reader threads never write the bridge).
 */
public final class ActionRuntime {
    public enum State { CREATED, QUEUED, RUNNING, COMPLETED, FAILED, REJECTED, TIMEOUT, CANCELLED }
    private enum Stage { SEND, WAIT_ACTION, SEND_VERIFY, WAIT_VERIFY, DONE }

    public static final class Action {
        public final String actionId;
        public final String taskId;
        public final int programVersion;
        public final String operationType;
        public final String requestId;
        public final JsonObject params;
        public final long timeoutMs;
        public final long startedAtMs;
        public State state = State.CREATED;
        public long updatedAtMs;
        public long finishedAtMs = -1;
        public boolean clientAccepted;
        public String executionResult = "";
        public String verificationState = "PENDING";
        public JsonObject verificationDetails;
        public String errorCode = "";
        public String errorMessage = "";
        public boolean retryable = true;
        Stage stage = Stage.SEND;
        long stageDeadlineMs;
        int settleTicksRemaining;
        boolean verifyInFlight;
        int verifyAttempts;
        long verifyNotBeforeMs;
        final Map<String, JsonObject> observations = new LinkedHashMap<>();
        JsonObject inventoryBefore;
        JsonObject entitiesBefore;
        JsonObject containerBefore;
        String verifyRequestIds = "";
        String verifyType = "";

        Action(String actionId, String taskId, int programVersion, String operationType,
               String requestId, JsonObject params, long timeoutMs, long nowMs) {
            this.actionId = actionId;
            this.taskId = taskId;
            this.programVersion = programVersion;
            this.operationType = operationType;
            this.requestId = requestId;
            this.params = params;
            this.timeoutMs = timeoutMs;
            this.startedAtMs = nowMs;
            this.updatedAtMs = nowMs;
        }

        public boolean terminal() {
            return state == State.COMPLETED || state == State.FAILED || state == State.REJECTED
                    || state == State.TIMEOUT || state == State.CANCELLED;
        }

        public JsonObject toJson() {
            JsonObject o = new JsonObject();
            o.addProperty("actionId", actionId);
            o.addProperty("operationType", operationType);
            o.addProperty("operationState", state.name());
            o.addProperty("taskId", taskId);
            o.addProperty("programVersion", programVersion);
            o.addProperty("requestId", requestId);
            o.addProperty("startedAt", startedAtMs / 1000);
            o.addProperty("startedAtMs", startedAtMs);
            o.addProperty("finishedAt", finishedAtMs >= 0 ? finishedAtMs / 1000 : null);
            o.addProperty("finishedAtMs", finishedAtMs >= 0 ? finishedAtMs : null);
            o.addProperty("clientAccepted", clientAccepted);
            o.addProperty("executionResult", executionResult);
            o.addProperty("verificationState", verificationState);
            o.add("verificationDetails", verificationDetails == null ? null : verificationDetails.deepCopy());
            o.addProperty("errorCode", errorCode == null || errorCode.isBlank() ? null : errorCode);
            o.addProperty("errorMessage", errorMessage == null || errorMessage.isBlank() ? null : errorMessage);
            o.addProperty("retryable", retryable);
            return o;
        }
    }

    private final Consumer<JsonObject> sender;
    private final int maxHistory;
    private final int maxPending;
    private final long requestIdTtlMs;
    private final Map<String, Action> pendingByRequest = new LinkedHashMap<>();
    private final Map<String, Action> actionsById = new LinkedHashMap<>();
    private final List<Action> actionsByTask = new ArrayList<>();
    private final Deque<Action> queue = new ArrayDeque<>();
    private final Deque<Action> history = new ArrayDeque<>();
    private final Map<String, Long> seenRequestIds = new LinkedHashMap<>();
    private final Map<Integer, String> blockIds = new LinkedHashMap<>();
    private Action active;
    private long seq;
    private long feedbackCount;
    private long completedCount;
    private long failedCount;
    private long unverifiedCount;
    private long ignoredResults;

    public ActionRuntime(Consumer<JsonObject> sender) {
        this(sender, 32, 64, 120_000L);
    }

    public ActionRuntime(Consumer<JsonObject> sender, int maxHistory, int maxPending, long requestIdTtlMs) {
        this.sender = sender;
        this.maxHistory = Math.max(1, maxHistory);
        this.maxPending = Math.max(1, maxPending);
        this.requestIdTtlMs = Math.max(1, requestIdTtlMs);
    }

    public long feedbackCount() { return feedbackCount; }
    public int pendingCount() { return pendingByRequest.size(); }
    public int historyCount() { return history.size(); }
    public int queueLength() { return queue.size(); }
    public int requestIdCacheCount() { return seenRequestIds.size(); }
    public long ignoredResults() { return ignoredResults; }

    public Action start(String taskId, int programVersion, String operationType, JsonObject params, long timeoutMs, long nowMs) {
        if (!isSupported(operationType)) {
            throw new TaskException(TaskErrorCode.UNSUPPORTED_ACTION, "unsupported action operation: " + operationType, operationType);
        }
        if (queue.size() + (active != null ? 1 : 0) >= maxPending) {
            throw new TaskException(TaskErrorCode.ACTION_QUEUE_FULL, "action queue full", "max=" + maxPending);
        }
        String actionId = "a-" + (++seq);
        String requestId = "task-" + taskId + "-" + actionId;
        Action action = new Action(actionId, taskId, programVersion, operationType,
                requestId, params == null ? new JsonObject() : params.deepCopy(), Math.max(1, timeoutMs), nowMs);
        actionsById.put(actionId, action);
        actionsByTask.add(action);
        seenRequestIds.put(requestId, nowMs);
        trimSeen(nowMs);
        if (active == null) startAction(action, nowMs);
        else { action.state = State.QUEUED; queue.add(action); }
        feedbackCount++;
        return action;
    }

    public Action get(String actionId) { return actionsById.get(actionId); }

    public boolean hasInFlight(String taskId) {
        if (active != null && !active.terminal() && active.taskId.equals(taskId)) return true;
        for (Action a : queue) if (a.taskId.equals(taskId) && !a.terminal()) return true;
        return false;
    }

    public boolean hasInFlight() { return active != null && !active.terminal(); }

    public Action activeForTask(String taskId) {
        if (active != null && active.taskId.equals(taskId)) return active;
        return null;
    }

    public Action lastForTask(String taskId) {
        Action last = null;
        for (Action a : actionsByTask) if (a.taskId.equals(taskId)) last = a;
        return last;
    }

    public List<Action> actionsForTask(String taskId) {
        List<Action> out = new ArrayList<>();
        for (Action a : actionsByTask) if (a.taskId.equals(taskId)) out.add(a);
        return out;
    }

    private void startAction(Action a, long nowMs) {
        active = a;
        a.state = State.RUNNING;
        a.updatedAtMs = nowMs;
        a.stageDeadlineMs = nowMs + a.timeoutMs;
        if (isContainerPreOp(a.operationType)) {
            a.stage = Stage.WAIT_VERIFY;
            a.verifyType = "pre";
            sendPreContainer(a, nowMs);
        } else if ("use_item".equals(a.operationType) || "interact_entity".equals(a.operationType)
                || "place_block".equals(a.operationType) || "drop_item".equals(a.operationType)
                || "attack_entity".equals(a.operationType)) {
            a.stage = Stage.WAIT_VERIFY;
            a.verifyType = "pre";
            sendPreInventory(a, nowMs);
            if ("attack_entity".equals(a.operationType)
                    || ("interact_entity".equals(a.operationType) && !a.params.has("entityId"))) {
                sendPreEntities(a, nowMs);
            }
        } else {
            a.stage = Stage.SEND;
            sendActionCommand(a, nowMs);
        }
    }

    private void sendActionCommand(Action a, long nowMs) {
        JsonObject cmd = new JsonObject();
        JsonObject p = a.params;
        switch (a.operationType) {
            case "select_slot" -> {
                cmd.addProperty("type", "select_slot");
                cmd.addProperty("slot", p.get("slot").getAsInt());
            }
            case "break_block" -> {
                JsonObject pos = p.getAsJsonObject("position");
                cmd.addProperty("type", "action_break");
                cmd.addProperty("x", pos.get("x").getAsInt());
                cmd.addProperty("y", pos.get("y").getAsInt());
                cmd.addProperty("z", pos.get("z").getAsInt());
                if (p.has("face")) cmd.addProperty("face", p.get("face").getAsString());
            }
            case "place_block" -> {
                JsonObject pos = p.getAsJsonObject("position");
                int x = pos.get("x").getAsInt();
                int y = pos.get("y").getAsInt();
                int z = pos.get("z").getAsInt();
                String face = p.has("face") ? p.get("face").getAsString().toUpperCase(java.util.Locale.ROOT) : "UP";
                int[] n = normal(face);
                cmd.addProperty("type", "action_use");
                cmd.addProperty("x", x - n[0]);
                cmd.addProperty("y", y - n[1]);
                cmd.addProperty("z", z - n[2]);
                cmd.addProperty("face", face);
            }
            case "use_item" -> {
                String hand = p.has("hand") ? p.get("hand").getAsString() : "main";
                int holdTicks = p.has("holdTicks") ? p.get("holdTicks").getAsInt() : 1;
                cmd.addProperty("type", holdTicks > 1 ? "action_use_hold" : "action_use");
                cmd.addProperty("hand", hand);
                if (holdTicks > 1) cmd.addProperty("ticks", holdTicks);
                cmd.addProperty("item", p.get("item").getAsString());
            }
            case "use_block" -> {
                JsonObject pos = p.getAsJsonObject("position");
                cmd.addProperty("type", "action_use");
                cmd.addProperty("x", pos.get("x").getAsInt());
                cmd.addProperty("y", pos.get("y").getAsInt());
                cmd.addProperty("z", pos.get("z").getAsInt());
                cmd.addProperty("face", p.has("face") ? p.get("face").getAsString().toLowerCase(java.util.Locale.ROOT) : "up");
                cmd.addProperty("u", 0.5);
                cmd.addProperty("v", 0.5);
                cmd.addProperty("hand", p.has("hand") ? p.get("hand").getAsString() : "main");
            }
            case "attack_entity" -> {
                Long entityId = resolveEntityId(a);
                if (entityId == null) {
                    finish(a, State.REJECTED, "", "NOT_APPLICABLE", null, TaskErrorCode.ACTION_REJECTED.name(),
                            "entity not found for entityType " + p.get("entityType"), nowMs);
                    return;
                }
                cmd.addProperty("type", "action_attack");
                cmd.addProperty("entityId", entityId);
            }
            case "open_inventory" -> cmd.addProperty("type", "open_inventory");
            case "close_screen" -> cmd.addProperty("type", "close_screen");
            case "click_slot" -> {
                cmd.addProperty("type", "click_container_slot");
                cmd.addProperty("slot", p.get("slot").getAsInt());
                cmd.addProperty("button", p.has("button") ? p.get("button").getAsInt() : 0);
                cmd.addProperty("clickType", p.has("clickType") ? p.get("clickType").getAsString() : "PICKUP");
            }
            case "move_item" -> {
                cmd.addProperty("type", "inventory_move");
                cmd.addProperty("fromSlot", p.get("fromSlot").getAsInt());
                cmd.addProperty("toSlot", p.get("toSlot").getAsInt());
                cmd.addProperty("button", p.has("button") ? p.get("button").getAsInt() : 0);
            }
            case "equip_item" -> {
                cmd.addProperty("type", "inventory_equip");
                cmd.addProperty("slot", p.get("slot").getAsInt());
                cmd.addProperty("armorSlot", p.get("armorSlot").getAsInt());
                cmd.addProperty("button", p.has("button") ? p.get("button").getAsInt() : 0);
            }
            case "drop_item" -> {
                cmd.addProperty("type", "action_drop");
                if (p.has("slot")) cmd.addProperty("slot", p.get("slot").getAsInt());
                if (p.has("fullStack") && p.get("fullStack").getAsBoolean()) cmd.addProperty("fullStack", true);
            }
            case "interact_entity" -> {
                Long entityId = resolveEntityId(a);
                if (entityId == null) {
                    finish(a, State.REJECTED, "", "NOT_APPLICABLE", null, TaskErrorCode.ACTION_REJECTED.name(),
                            "entity not found for entityType " + p.get("entityType"), nowMs);
                    return;
                }
                cmd.addProperty("type", "action_interact");
                cmd.addProperty("entityId", entityId);
                if (p.has("hand")) cmd.addProperty("hand", p.get("hand").getAsString());
            }
            default -> { }
        }
        cmd.addProperty("requestId", a.requestId);
        sender.accept(cmd);
        a.clientAccepted = true;
        a.executionResult = "SENT";
        a.stage = Stage.WAIT_ACTION;
        pendingByRequest.put(a.requestId, a);
        a.updatedAtMs = nowMs;
    }

    private Long resolveEntityId(Action a) {
        JsonObject p = a.params;
        if (p.has("entityId")) return p.get("entityId").getAsLong();
        String type = p.has("entityType") ? p.get("entityType").getAsString() : "";
        JsonObject entities = a.entitiesBefore != null ? a.entitiesBefore : lastInventoryOrEntities(a, "entities");
        if (entities != null && entities.has("entities")) {
            for (JsonElement e : entities.getAsJsonArray("entities")) {
                JsonObject ent = e.getAsJsonObject();
                String t = ent.has("type") ? ent.get("type").getAsString()
                        : ent.has("entityType") ? ent.get("entityType").getAsString() : "";
                if (type.equals(t)) {
                    if (ent.has("id")) return ent.get("id").getAsLong();
                    if (ent.has("entityId")) return ent.get("entityId").getAsLong();
                }
            }
        }
        return null;
    }

    private static JsonObject lastInventoryOrEntities(Action a, String key) {
        return a.observations.get(key);
    }

    private static int[] normal(String face) {
        return switch (face) {
            case "DOWN" -> new int[]{0, -1, 0};
            case "NORTH" -> new int[]{0, 0, -1};
            case "SOUTH" -> new int[]{0, 0, 1};
            case "WEST" -> new int[]{-1, 0, 0};
            case "EAST" -> new int[]{1, 0, 0};
            default -> new int[]{0, 1, 0};
        };
    }

    private void sendPreInventory(Action a, long nowMs) {
        String id = "obs-" + a.actionId + "-pre-inv";
        JsonObject req = new JsonObject();
        req.addProperty("type", "request_inventory");
        req.addProperty("requestId", id);
        registerObs(a, id, "inventory");
        sender.accept(req);
        a.updatedAtMs = nowMs;
    }

    private void sendPreEntities(Action a, long nowMs) {
        String id = "obs-" + a.actionId + "-pre-entities";
        JsonObject req = new JsonObject();
        req.addProperty("type", "request_entities");
        req.addProperty("requestId", id);
        req.addProperty("radius", 8);
        registerObs(a, id, "entities");
        sender.accept(req);
        a.updatedAtMs = nowMs;
    }

    private static boolean isContainerPreOp(String op) {
        return "open_inventory".equals(op) || "close_screen".equals(op) || "click_slot".equals(op)
                || "move_item".equals(op) || "equip_item".equals(op) || "use_block".equals(op);
    }

    private void sendPreContainer(Action a, long nowMs) {
        String id = "obs-" + a.actionId + "-pre-container";
        JsonObject req = new JsonObject();
        req.addProperty("type", "request_container");
        req.addProperty("requestId", id);
        registerObs(a, id, "container");
        sender.accept(req);
        a.updatedAtMs = nowMs;
    }

    private void sendContainerRequest(Action a, String tag, long nowMs) {
        String id = "obs-" + a.actionId + "-" + tag + "-" + a.verifyAttempts + "-container";
        JsonObject req = new JsonObject();
        req.addProperty("type", "request_container");
        req.addProperty("requestId", id);
        registerObs(a, id, "container");
        sender.accept(req);
        a.stage = Stage.WAIT_VERIFY;
        a.updatedAtMs = nowMs;
    }

    private void sendInventoryRequest(Action a, String tag, long nowMs) {
        String id = "obs-" + a.actionId + "-" + tag + "-" + a.verifyAttempts + "-inv";
        JsonObject req = new JsonObject();
        req.addProperty("type", "request_inventory");
        req.addProperty("requestId", id);
        registerObs(a, id, "inventory");
        sender.accept(req);
        a.stage = Stage.WAIT_VERIFY;
        a.updatedAtMs = nowMs;
    }

    private void sendBlocksRequest(Action a, String tag, int cx, int cy, int cz, long nowMs) {
        String id = "obs-" + a.actionId + "-" + tag + "-" + a.verifyAttempts + "-blocks";
        JsonObject req = new JsonObject();
        req.addProperty("type", "request_blocks");
        req.addProperty("requestId", id);
        req.addProperty("minX", cx - 1);
        req.addProperty("minY", cy - 1);
        req.addProperty("minZ", cz - 1);
        req.addProperty("maxX", cx + 1);
        req.addProperty("maxY", cy + 1);
        req.addProperty("maxZ", cz + 1);
        registerObs(a, id, "blocks");
        sender.accept(req);
        a.stage = Stage.WAIT_VERIFY;
        a.updatedAtMs = nowMs;
    }

    private void registerObs(Action a, String requestId, String kind) {
        a.observations.put(requestId, null);
        pendingByRequest.put(requestId, a);
        obsKind.put(requestId, kind);
        seenRequestIds.put(requestId, a.updatedAtMs);
    }

    private final Map<String, String> obsKind = new HashMap<>();

    private void sendCancel(Action a) {
        if (a == null || a.terminal()) return;
        JsonObject cancel = new JsonObject();
        cancel.addProperty("type", "action_cancel");
        cancel.addProperty("targetRequestId", a.requestId);
        cancel.addProperty("requestId", "cancel-" + a.actionId);
        sender.accept(cancel);
    }

    /** Main-loop message hook for action/observation messages. Unknown/late ids are only counted. */
    public void onMessage(JsonObject msg, long nowMs) {
        String type = msg.has("type") && msg.get("type").isJsonPrimitive() ? msg.get("type").getAsString() : "";
        if ("shape_entry".equals(type) && msg.has("stateId") && msg.has("blockId")) {
            blockIds.put(msg.get("stateId").getAsInt(), msg.get("blockId").getAsString());
            while (blockIds.size() > 4096) {
                blockIds.remove(blockIds.keySet().iterator().next());
            }
            return;
        }
        if ("player_state".equals(type)) {
            Action a = active;
            if (a != null && !a.terminal() && a.stage == Stage.WAIT_VERIFY && !a.verifyInFlight
                    && a.settleTicksRemaining > 0) {
                a.settleTicksRemaining--;
                if (a.settleTicksRemaining == 0) beginVerification(a, nowMs);
            }
            return;
        }
        String requestId = msg.has("requestId") && msg.get("requestId").isJsonPrimitive()
                ? msg.get("requestId").getAsString() : "";
        if (requestId.isEmpty()) return;
        trimSeen(nowMs);
        if ("operation_result".equals(type)) return; // never trust outer VERIFIED as real verification
        Action a = pendingByRequest.get(requestId);
        if (a == null) {
            if ("action_result".equals(type)) ignoredResults++;
            return;
        }
        seenRequestIds.put(requestId, nowMs);
        if ("action_result".equals(type)) {
            if (!a.requestId.equals(requestId) || a.stage != Stage.WAIT_ACTION) {
                ignoredResults++;
                return;
            }
            String status = msg.has("status") ? msg.get("status").getAsString() : "";
            a.executionResult = status;
            if ("ACCEPTED".equals(status) || "STARTED".equals(status)) {
                a.clientAccepted = true;
                a.updatedAtMs = nowMs;
                return;
            }
            if ("FAILED".equals(status) || "REJECTED".equals(status)) {
                a.clientAccepted = true;
                String code = msg.has("errorCode") && !msg.get("errorCode").getAsString().isBlank()
                        ? msg.get("errorCode").getAsString()
                        : ("REJECTED".equals(status) ? TaskErrorCode.ACTION_REJECTED.name() : TaskErrorCode.ACTION_FAILED.name());
                String reason = msg.has("reason") ? msg.get("reason").getAsString() : status.toLowerCase(java.util.Locale.ROOT);
                State terminalState = "CANCELLED".equals(code) ? State.CANCELLED
                        : ("REJECTED".equals(status) ? State.REJECTED : State.FAILED);
                finish(a, terminalState, status, "NOT_APPLICABLE", null, code, reason, nowMs);
                return;
            }
            if ("COMPLETED".equals(status)) {
                a.clientAccepted = true;
                a.executionResult = "COMPLETED";
                if (isContainerPreOp(a.operationType) || "use_item".equals(a.operationType)
                        || "interact_entity".equals(a.operationType) || "drop_item".equals(a.operationType)
                        || "attack_entity".equals(a.operationType)) {
                    a.stage = Stage.WAIT_VERIFY;
                    a.settleTicksRemaining = 3;
                    a.verifyNotBeforeMs = nowMs + 150L;
                    a.verifyInFlight = false;
                } else {
                    beginVerification(a, nowMs);
                }
                return;
            }
            ignoredResults++;
            return;
        }
        String kind = obsKind.get(requestId);
        if (kind == null) return;
        if (("inventory_snapshot".equals(type) && "inventory".equals(kind))
                || ("blocks_snapshot".equals(type) && "blocks".equals(kind))
                || ("entities_snapshot".equals(type) && "entities".equals(kind))
                || ("container_snapshot".equals(type) && "container".equals(kind))) {
            pendingByRequest.remove(requestId);
            obsKind.remove(requestId);
            if (requestId.contains("-pre-")) {
                a.observations.remove(requestId);
                if ("inventory".equals(kind)) a.inventoryBefore = msg;
                else if ("container".equals(kind)) a.containerBefore = msg;
                else a.entitiesBefore = msg;
                boolean needEntities = "attack_entity".equals(a.operationType)
                        || ("interact_entity".equals(a.operationType) && !a.params.has("entityId"));
                boolean needContainer = isContainerPreOp(a.operationType);
                boolean needInventory = !needContainer;
                if ((!needInventory || a.inventoryBefore != null)
                        && (!needEntities || a.entitiesBefore != null)
                        && (!needContainer || a.containerBefore != null)) {
                    if (!preflightItem(a, nowMs)) return;
                    sendActionCommand(a, nowMs);
                }
                return;
            }
            a.observations.put(requestId, msg);
            if (a.observations.values().stream().noneMatch(v -> v == null)) evaluateVerification(a, nowMs);
        }
    }

    /**
     * Precondition check before a mutating item/block action is sent: the requested item/block
     * must actually be held in the selected hotbar slot (or off hand), otherwise the action is
     * rejected without touching the world or consuming the wrong item.
     */
    private boolean preflightItem(Action a, long nowMs) {
        if (!"use_item".equals(a.operationType) && !"place_block".equals(a.operationType)
                && !"drop_item".equals(a.operationType)) return true;
        String expected = "place_block".equals(a.operationType)
                ? a.params.get("block").getAsString() : a.params.get("item").getAsString();
        String hand = a.params.has("hand") ? a.params.get("hand").getAsString() : "main";
        int slot;
        if ("use_item".equals(a.operationType) && "off".equals(hand)) {
            slot = 40;
        } else if ("drop_item".equals(a.operationType) && a.params.has("slot")) {
            slot = a.params.get("slot").getAsInt();
        } else {
            slot = a.inventoryBefore != null && a.inventoryBefore.has("selectedSlot")
                    ? a.inventoryBefore.get("selectedSlot").getAsInt() : -1;
        }
        String held = itemInSlot(a.inventoryBefore, slot);
        if (expected.equals(held)) return true;
        JsonObject details = new JsonObject();
        details.addProperty("expectedItem", expected);
        details.addProperty("hand", "use_item".equals(a.operationType) ? hand : "main");
        details.addProperty("slot", slot);
        details.addProperty("heldItem", held == null ? "" : held);
        finish(a, State.REJECTED, "", "NOT_APPLICABLE", details,
                TaskErrorCode.PRECONDITION_FAILED.name(),
                "requested " + expected + " is not held in slot " + slot
                        + " (held=" + (held == null ? "empty" : held) + ")", nowMs);
        return false;
    }

    private static String itemInSlot(JsonObject inv, int slot) {
        if (inv == null || slot < 0 || !inv.has("slots")) return null;
        for (JsonElement e : inv.getAsJsonArray("slots")) {
            JsonObject s = e.getAsJsonObject();
            if (s.has("slot") && s.get("slot").getAsInt() == slot) {
                if (s.has("itemId")) return s.get("itemId").getAsString();
                if (s.has("id")) return s.get("id").getAsString();
            }
        }
        return null;
    }

    private void beginVerification(Action a, long nowMs) {
        a.verificationState = "PENDING";
        a.verifyInFlight = true;
        a.verifyAttempts++;
        a.observations.clear();
        switch (a.operationType) {
            case "open_inventory", "close_screen", "click_slot", "move_item", "equip_item", "use_block" ->
                    sendContainerRequest(a, "ver", nowMs);
            case "select_slot" -> sendInventoryRequest(a, "ver", nowMs);
            case "break_block", "place_block" -> {
                JsonObject pos = a.params.getAsJsonObject("position");
                sendBlocksRequest(a, "ver", pos.get("x").getAsInt(), pos.get("y").getAsInt(), pos.get("z").getAsInt(), nowMs);
            }
            case "use_item", "drop_item" -> sendInventoryRequest(a, "ver", nowMs);
            case "attack_entity", "interact_entity" -> {
                if ("interact_entity".equals(a.operationType)) sendInventoryRequest(a, "ver", nowMs);
                JsonObject req = new JsonObject();
                req.addProperty("type", "request_entities");
                req.addProperty("radius", 8);
                String id = "obs-" + a.actionId + "-ver-" + a.verifyAttempts + "-entities";
                req.addProperty("requestId", id);
                registerObs(a, id, "entities");
                sender.accept(req);
            }
            default -> finish(a, State.FAILED, "COMPLETED", "UNVERIFIED", null, TaskErrorCode.ACTION_UNVERIFIED.name(), "no verifier", nowMs);
        }
    }

    private void evaluateVerification(Action a, long nowMs) {
        JsonObject details = new JsonObject();
        boolean ok;
        boolean unverified = false;
        String code = "";
        String msg = "";
        switch (a.operationType) {
            case "select_slot" -> {
                JsonObject inv = lastObsFor(a, "inventory");
                int expected = a.params.get("slot").getAsInt();
                int actual = inv != null && inv.has("selectedSlot") ? inv.get("selectedSlot").getAsInt() : -1;
                details.addProperty("expectedSelectedSlot", expected);
                details.addProperty("actualSelectedSlot", actual);
                ok = actual == expected;
                if (!ok) { code = TaskErrorCode.ACTION_MISMATCH.name(); msg = "selectedSlot mismatch"; }
            }
            case "break_block" -> {
                JsonObject blocks = lastObsFor(a, "blocks");
                String actual = blockAt(blocks, a.params.getAsJsonObject("position"));
                details.addProperty("expectedBlock", "minecraft:air");
                details.addProperty("actualBlock", actual);
                ok = "minecraft:air".equals(actual);
                if (!ok) { code = TaskErrorCode.ACTION_MISMATCH.name(); msg = "block not air after break: " + actual; }
            }
            case "place_block" -> {
                JsonObject blocks = lastObsFor(a, "blocks");
                String expected = a.params.get("block").getAsString();
                String actual = blockAt(blocks, a.params.getAsJsonObject("position"));
                details.addProperty("expectedBlock", expected);
                details.addProperty("actualBlock", actual);
                ok = expected.equals(actual);
                if (!ok) { code = TaskErrorCode.ACTION_MISMATCH.name(); msg = "block mismatch: " + actual; }
            }
            case "use_item" -> {
                JsonObject before = a.inventoryBefore;
                JsonObject after = lastObsFor(a, "inventory");
                String item = a.params.get("item").getAsString();
                int b = itemCount(before, item);
                int af = itemCount(after, item);
                details.addProperty("item", item);
                details.addProperty("before", b);
                details.addProperty("after", af);
                if (b < 0 || af < 0) {
                    unverified = true;
                    code = TaskErrorCode.ACTION_UNVERIFIED.name();
                    msg = "inventory evidence incomplete";
                    ok = false;
                } else if (af < b) ok = true;
                else {
                    unverified = true;
                    code = TaskErrorCode.ACTION_UNVERIFIED.name();
                    msg = "item count did not decrease (no reliable consumption evidence)";
                    ok = false;
                }
            }
                        case "open_inventory" -> {
                JsonObject c = lastObsFor(a, "container");
                boolean open = c != null && c.has("open") && c.get("open").getAsBoolean();
                details.addProperty("open", open);
                ok = open;
                if (!ok) { code = TaskErrorCode.ACTION_MISMATCH.name(); msg = "inventory screen not open"; }
            }
            case "use_block" -> {
                JsonObject c = lastObsFor(a, "container");
                boolean open = c != null && c.has("open") && c.get("open").getAsBoolean();
                int cid = c != null && c.has("containerId") ? c.get("containerId").getAsInt() : -1;
                details.addProperty("open", open);
                details.addProperty("containerId", cid);
                ok = open && cid != 0;
                if (!ok) { code = TaskErrorCode.ACTION_MISMATCH.name(); msg = "target block did not open a container/menu"; }
            }
            case "close_screen" -> {
                JsonObject c = lastObsFor(a, "container");
                boolean open = c != null && c.has("open") && c.get("open").getAsBoolean();
                details.addProperty("open", open);
                ok = c != null && !open;
                if (!ok) { code = TaskErrorCode.ACTION_MISMATCH.name(); msg = "screen still open"; }
            }
            case "click_slot", "move_item", "equip_item" -> {
                JsonObject before = a.containerBefore;
                JsonObject after = lastObsFor(a, "container");
                boolean open = after != null && after.has("open") && after.get("open").getAsBoolean();
                String beforeId = before != null && before.has("containerId") ? before.get("containerId").getAsString() : "";
                String afterId = after != null && after.has("containerId") ? after.get("containerId").getAsString() : "";
                JsonArray changed = new JsonArray();
                if (before != null && after != null) {
                    Map<Integer, String> bm = containerSlots(before), am = containerSlots(after);
                    java.util.Set<Integer> keys = new java.util.TreeSet<>(bm.keySet());
                    keys.addAll(am.keySet());
                    for (int k : keys) {
                        if (!java.util.Objects.equals(bm.get(k), am.get(k))) changed.add(k);
                    }
                }
                details.addProperty("open", open);
                details.addProperty("beforeContainerId", beforeId);
                details.addProperty("afterContainerId", afterId);
                details.add("changedSlots", changed);
                boolean idOk = beforeId.isEmpty() || afterId.isEmpty() || beforeId.equals(afterId);
                ok = before != null && after != null && open && idOk && changed.size() > 0;
                if (!ok) { code = TaskErrorCode.ACTION_MISMATCH.name(); msg = "container state did not change as expected"; }
            }
            case "attack_entity" -> {
                JsonObject before = a.entitiesBefore;
                JsonObject after = lastObsFor(a, "entities");
                Long target = a.params.has("entityId") ? a.params.get("entityId").getAsLong() : null;
                if (target == null && before != null) {
                    target = entityIdByType(before, a.params.has("entityType") ? a.params.get("entityType").getAsString() : "");
                }
                JsonObject b = target == null ? null : entityById(before, target);
                JsonObject af = target == null ? null : entityById(after, target);
                details.addProperty("entityId", target == null ? -1 : target);
                details.addProperty("healthBefore", b != null && b.has("health") ? b.get("health").getAsFloat() : -1f);
                details.addProperty("healthAfter", af != null && af.has("health") ? af.get("health").getAsFloat() : -1f);
                details.addProperty("aliveBefore", b != null && b.has("alive") ? b.get("alive").getAsBoolean() : null);
                details.addProperty("aliveAfter", af != null && af.has("alive") ? af.get("alive").getAsBoolean() : null);
                if (target == null || b == null) {
                    code = TaskErrorCode.ACTION_REJECTED.name(); msg = "attack target not observed before action"; ok = false;
                } else if (after == null) {
                    unverified = true; code = TaskErrorCode.ACTION_UNVERIFIED.name(); msg = "entities evidence unavailable after attack"; ok = false;
                } else if (af == null) {
                    // Target disappeared after attack: could be death OR despawn/unload/out of radius; cannot prove death.
                    unverified = true; code = TaskErrorCode.ACTION_UNVERIFIED.name(); msg = "target not observable after attack (death/drop not proven)"; ok = false;
                } else if (b.has("health") && af.has("health")) {
                    float hb = b.get("health").getAsFloat(), ha = af.get("health").getAsFloat();
                    boolean aliveAfter = !af.has("alive") || af.get("alive").getAsBoolean();
                    ok = ha < hb || !aliveAfter;
                    if (!ok) { code = TaskErrorCode.ACTION_MISMATCH.name(); msg = "target health did not decrease"; }
                } else if (b.has("alive") && af.has("alive")
                        && b.get("alive").getAsBoolean() && !af.get("alive").getAsBoolean()) {
                    ok = true;
                } else {
                    // Health is not observable and target is still alive; do not claim a hit/death.
                    unverified = true; code = TaskErrorCode.ACTION_UNVERIFIED.name();
                    msg = "target health/dead not observable on this version";
                    ok = false;
                }
            }
            case "drop_item" -> {
                JsonObject before = a.inventoryBefore;
                JsonObject after = lastObsFor(a, "inventory");
                String item = a.params.get("item").getAsString();
                int b = itemCount(before, item);
                int af = itemCount(after, item);
                boolean fullStack = a.params.has("fullStack") && a.params.get("fullStack").getAsBoolean();
                int slot = a.params.has("slot") ? a.params.get("slot").getAsInt()
                        : (before != null && before.has("selectedSlot") ? before.get("selectedSlot").getAsInt() : -1);
                details.addProperty("item", item);
                details.addProperty("before", b);
                details.addProperty("after", af);
                details.addProperty("fullStack", fullStack);
                details.addProperty("slot", slot);
                int expectedDrop = 1;
                if (fullStack) {
                    expectedDrop = 0;
                    if (before != null && before.has("slots")) {
                        for (JsonElement e : before.getAsJsonArray("slots")) {
                            JsonObject st = e.getAsJsonObject();
                            if (st.has("slot") && st.get("slot").getAsInt() == slot
                                    && st.has("itemId") && item.equals(st.get("itemId").getAsString())
                                    && st.has("count")) {
                                expectedDrop = st.get("count").getAsInt();
                            }
                        }
                    }
                }
                details.addProperty("expectedDrop", expectedDrop);
                if (b < 0 || af < 0) {
                    unverified = true; code = TaskErrorCode.ACTION_UNVERIFIED.name(); msg = "inventory evidence incomplete"; ok = false;
                } else {
                    ok = expectedDrop > 0 && af <= b - expectedDrop;
                    if (!ok) { code = TaskErrorCode.ACTION_MISMATCH.name(); msg = "item count did not decrease as expected"; }
                }
            }
            case "interact_entity" -> {
                JsonObject before = a.inventoryBefore;
                JsonObject after = lastObsFor(a, "inventory");
                boolean expectOk = true;
                boolean hasExpect = false;
                JsonObject expect = a.params.has("expect") && a.params.get("expect").isJsonObject()
                        ? a.params.getAsJsonObject("expect") : null;
                if (expect != null) {
                    if (expect.has("itemGain")) {
                        hasExpect = true;
                        JsonObject gain = expect.getAsJsonObject("itemGain");
                        for (Map.Entry<String, JsonElement> e : gain.entrySet()) {
                            int delta = itemCount(after, e.getKey()) - itemCount(before, e.getKey());
                            details.addProperty("gain_" + e.getKey(), delta);
                            if (delta < e.getValue().getAsInt()) expectOk = false;
                        }
                    }
                    if (expect.has("itemLoss")) {
                        hasExpect = true;
                        JsonObject loss = expect.getAsJsonObject("itemLoss");
                        for (Map.Entry<String, JsonElement> e : loss.entrySet()) {
                            int delta = itemCount(before, e.getKey()) - itemCount(after, e.getKey());
                            details.addProperty("loss_" + e.getKey(), delta);
                            if (delta < e.getValue().getAsInt()) expectOk = false;
                        }
                    }
                }
                if (hasExpect && expectOk) { ok = true; }
                else {
                    unverified = true;
                    code = hasExpect ? TaskErrorCode.ACTION_MISMATCH.name() : TaskErrorCode.ACTION_UNVERIFIED.name();
                    msg = hasExpect ? "expect item change not observed" : "no expect evidence";
                    ok = false;
                }
            }
            default -> { ok = false; code = TaskErrorCode.ACTION_UNVERIFIED.name(); msg = "no verifier"; }
        }
        boolean containerOp = isContainerPreOp(a.operationType);
        if (!ok && (("use_item".equals(a.operationType) || "interact_entity".equals(a.operationType)
                || "drop_item".equals(a.operationType) || "attack_entity".equals(a.operationType)) && a.verifyAttempts < 3
                || (containerOp && a.verifyAttempts < 3))) {
            // Bounded retry for inventory sync: wait 2 real player_state ticks and re-observe.
            a.verifyInFlight = false;
            a.settleTicksRemaining = 2;
            a.verifyNotBeforeMs = nowMs + 100L;
            a.observations.clear();
            return;
        }
        a.verifyInFlight = false;
        if (ok) {
            finish(a, State.COMPLETED, "COMPLETED", "VERIFIED", details, "", "", nowMs);
        } else if (unverified && a.params.has("allowUnverified") && a.params.get("allowUnverified").getAsBoolean()) {
            finish(a, State.COMPLETED, "COMPLETED", "UNVERIFIED", details, "", msg, nowMs);
        } else {
            finish(a, State.FAILED, "COMPLETED", unverified ? "UNVERIFIED" : "MISMATCH", details, code, msg, nowMs);
        }
    }

    private JsonObject lastObsFor(Action a, String kind) {
        for (Map.Entry<String, JsonObject> e : a.observations.entrySet()) {
            if (kind.equals(obsKindForRequest(e.getKey())) && e.getValue() != null) return e.getValue();
        }
        // Fallback: observations keyed by request id; kind mapping removed after consumption.
        for (JsonObject v : a.observations.values()) {
            if (v == null) continue;
            String t = v.has("type") ? v.get("type").getAsString() : "";
            if ("inventory".equals(kind) && t.contains("inventory")) return v;
            if ("blocks".equals(kind) && t.contains("block")) return v;
            if ("entities".equals(kind) && t.contains("entit")) return v;
            if ("container".equals(kind) && t.contains("container")) return v;
        }
        return null;
    }

    private String obsKindForRequest(String id) {
        String k = obsKind.get(id);
        if (k != null) return k;
        if (id.contains("-inv")) return "inventory";
        if (id.contains("-blocks")) return "blocks";
        if (id.contains("-entities")) return "entities";
        if (id.contains("-container")) return "container";
        return "";
    }

    private String blockAt(JsonObject snap, JsonObject pos) {
        if (snap == null) return null;
        int x = pos.get("x").getAsInt(), y = pos.get("y").getAsInt(), z = pos.get("z").getAsInt();
        int minX = snap.get("minX").getAsInt(), minY = snap.get("minY").getAsInt(), minZ = snap.get("minZ").getAsInt();
        int sizeX = snap.get("sizeX").getAsInt(), sizeY = snap.get("sizeY").getAsInt(), sizeZ = snap.get("sizeZ").getAsInt();
        int dx = x - minX, dy = y - minY, dz = z - minZ;
        if (dx < 0 || dy < 0 || dz < 0 || dx >= sizeX || dy >= sizeY || dz >= sizeZ) return "out_of_window";
        JsonArray states = snap.getAsJsonArray("states");
        int idx = (dy * sizeZ + dz) * sizeX + dx;
        if (states == null || idx >= states.size()) return null;
        int sid = states.get(idx).getAsInt();
        if (sid <= 0) return "minecraft:air";
        return blockIds.getOrDefault(sid, "unknown#" + sid);
    }

    private static JsonObject entityById(JsonObject snap, long id) {
        if (snap == null || !snap.has("entities") || !snap.get("entities").isJsonArray()) return null;
        for (JsonElement e : snap.getAsJsonArray("entities")) {
            if (!e.isJsonObject()) continue;
            JsonObject o = e.getAsJsonObject();
            if (o.has("entityId") && o.get("entityId").isJsonPrimitive()
                    && o.get("entityId").getAsLong() == id) return o;
        }
        return null;
    }

    private static Long entityIdByType(JsonObject snap, String type) {
        if (snap == null || !snap.has("entities") || !snap.get("entities").isJsonArray()) return null;
        for (JsonElement e : snap.getAsJsonArray("entities")) {
            if (!e.isJsonObject()) continue;
            JsonObject o = e.getAsJsonObject();
            if (o.has("type") && type.equals(o.get("type").getAsString()) && o.has("entityId")) {
                return o.get("entityId").getAsLong();
            }
        }
        return null;
    }

    private static Map<Integer, String> containerSlots(JsonObject snap) {
        Map<Integer, String> out = new java.util.TreeMap<>();
        if (snap == null || !snap.has("slots") || !snap.get("slots").isJsonArray()) return out;
        for (JsonElement e : snap.getAsJsonArray("slots")) {
            JsonObject s = e.getAsJsonObject();
            int slot = s.has("slot") ? s.get("slot").getAsInt() : -1;
            String val = (s.has("itemId") ? s.get("itemId").getAsString() : "")
                    + "/" + (s.has("count") ? s.get("count").getAsInt() : 0);
            out.put(slot, val);
        }
        return out;
    }

    private int itemCount(JsonObject inv, String item) {
        if (inv == null || !inv.has("slots")) return -1;
        int count = 0;
        for (JsonElement e : inv.getAsJsonArray("slots")) {
            JsonObject s = e.getAsJsonObject();
            String id = s.has("itemId") ? s.get("itemId").getAsString()
                    : s.has("id") ? s.get("id").getAsString() : "";
            if (item.equals(id) && s.has("count")) count += s.get("count").getAsInt();
        }
        return count;
    }

    /** Drives wall-clock timeouts/cancellations from the single main loop. */
    public void tick(long nowMs) {
        trimSeen(nowMs);
        Action a = active;
        if (a == null || a.terminal()) return;
        if (a.stage == Stage.WAIT_VERIFY && !a.verifyInFlight && a.settleTicksRemaining > 0
                && nowMs >= a.verifyNotBeforeMs) {
            a.settleTicksRemaining = 0;
            beginVerification(a, nowMs);
        }
        if (nowMs >= a.stageDeadlineMs) {
            sendCancel(a);
            String stageName = a.stage.name();
            finish(a, State.TIMEOUT, a.executionResult, a.verificationState, null,
                    TaskErrorCode.ACTION_TIMEOUT.name(), "action timeout in " + stageName, nowMs);
        }
    }

    public void cancelTask(String taskId, long nowMs) {
        List<Action> toCancel = new ArrayList<>();
        if (active != null && active.taskId.equals(taskId) && !active.terminal()) toCancel.add(active);
        for (Action a : queue) if (a.taskId.equals(taskId) && !a.terminal()) toCancel.add(a);
        for (Action a : toCancel) {
            if (a == active) { sendCancel(a); finish(a, State.CANCELLED, a.executionResult, a.verificationState, null, TaskErrorCode.ACTION_CANCELLED.name(), "task cancelled", nowMs); }
            else { queue.remove(a); finish(a, State.CANCELLED, "", "NOT_APPLICABLE", null, TaskErrorCode.ACTION_CANCELLED.name(), "task cancelled", nowMs); }
        }
    }

    public void cancelAll(long nowMs) {
        if (active != null && !active.terminal()) {
            sendCancel(active);
            finish(active, State.CANCELLED, active.executionResult, active.verificationState, null, TaskErrorCode.ACTION_CANCELLED.name(), "session invalidated", nowMs);
        }
        for (Action a : new ArrayList<>(queue)) {
            queue.remove(a);
            finish(a, State.CANCELLED, "", "NOT_APPLICABLE", null, TaskErrorCode.ACTION_CANCELLED.name(), "session invalidated", nowMs);
        }
    }

    /** Clears session-scoped caches after disconnect/world/dimension/reconnect; history stays bounded. */
    public void invalidateSession() {
        blockIds.clear();
        seenRequestIds.clear();
        pendingByRequest.clear();
        obsKind.clear();
    }

    private void finish(Action a, State state, String exec, String verification, JsonObject details,
                        String code, String message, long nowMs) {
        if (a.terminal()) return;
        a.state = state;
        a.executionResult = exec == null ? "" : exec;
        a.verificationState = verification == null ? "NOT_APPLICABLE" : verification;
        a.verificationDetails = details;
        a.errorCode = code == null ? "" : code;
        a.errorMessage = message == null ? "" : message;
        a.finishedAtMs = nowMs;
        a.updatedAtMs = nowMs;
        a.stage = Stage.DONE;
        a.observations.clear();
        for (String id : new ArrayList<>(pendingByRequest.keySet())) {
            if (pendingByRequest.get(id) == a) { pendingByRequest.remove(id); obsKind.remove(id); }
        }
        pendingByRequest.remove(a.requestId);
        if (state == State.COMPLETED) {
            completedCount++;
            if ("UNVERIFIED".equals(a.verificationState)) unverifiedCount++;
        } else if (state == State.FAILED || state == State.REJECTED || state == State.TIMEOUT) {
            failedCount++;
        }
        history.addLast(a);
        while (history.size() > maxHistory) {
            Action old = history.removeFirst();
            actionsById.remove(old.actionId);
            actionsByTask.remove(old);
        }
        if (active == a) {
            active = null;
            Action next = queue.poll();
            if (next != null) startAction(next, nowMs);
        }
        feedbackCount++;
    }

    private void trimSeen(long nowMs) {
        long cutoff = nowMs - requestIdTtlMs;
        seenRequestIds.entrySet().removeIf(e -> e.getValue() < cutoff && !pendingByRequest.containsKey(e.getKey()));
        while (seenRequestIds.size() > 512) {
            String first = seenRequestIds.keySet().iterator().next();
            seenRequestIds.remove(first);
        }
    }

    private static boolean isSupported(String op) {
        return "select_slot".equals(op) || "break_block".equals(op) || "place_block".equals(op)
                || "use_item".equals(op) || "interact_entity".equals(op) || "drop_item".equals(op)
                || isContainerPreOp(op) || "attack_entity".equals(op);
    }

    public JsonObject metrics() {
        JsonObject o = new JsonObject();
        o.addProperty("actionQueue", queue.size());
        o.addProperty("actionHistory", history.size());
        o.addProperty("pending", pendingByRequest.size());
        o.addProperty("requestIdCache", seenRequestIds.size());
        o.addProperty("feedbackCount", feedbackCount);
        o.addProperty("actionsCompleted", completedCount);
        o.addProperty("actionsFailed", failedCount);
        o.addProperty("actionsUnverified", unverifiedCount);
        o.addProperty("ignoredResults", ignoredResults);
        o.addProperty("blockIdCache", blockIds.size());
        return o;
    }

    public JsonObject lastActionResultJson(String taskId) {
        Action last = lastForTask(taskId);
        return last == null || !last.terminal() ? null : last.toJson();
    }

    public JsonObject currentActionJson(String taskId) {
        Action a = activeForTask(taskId);
        if (a == null) return null;
        return a.toJson();
    }

    public JsonArray actionsJson(String taskId) {
        JsonArray arr = new JsonArray();
        for (Action a : actionsForTask(taskId)) arr.add(a.toJson());
        return arr;
    }
}
