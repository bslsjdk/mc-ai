package io.mcai.bridge.agent;

import com.google.gson.JsonObject;

/** Pure action receipt helpers shared by the agent action handlers (unit-testable). */
final class ActionReceipts {
    private ActionReceipts() {
    }

    static boolean terminalStatus(String status) {
        return "COMPLETED".equals(status) || "FAILED".equals(status)
                || "REJECTED".equals(status) || "CANCELLED".equals(status);
    }

    /** Canonical action name used by action_cancel matching. */
    static String canonicalAction(String action) {
        if (action == null) return "";
        return switch (action) {
            case "block.break", "action_break" -> "action_break";
            case "item.use_hold", "action_use_hold" -> "action_use_hold";
            default -> action;
        };
    }

    static boolean cancellableAction(String action) {
        String c = canonicalAction(action);
        return "action_break".equals(c) || "action_use_hold".equals(c);
    }

    static JsonObject result(String requestId, String action, String status, int ticks,
                             String reason, String errorCode, JsonObject stateDelta) {
        JsonObject result = new JsonObject();
        result.addProperty("type", "action_result");
        result.addProperty("requestId", requestId);
        result.addProperty("action", action);
        result.addProperty("status", status);
        result.addProperty("ticks", Math.max(0, ticks));
        if (reason != null && !reason.isEmpty()) result.addProperty("reason", reason);
        if (errorCode != null && !errorCode.isEmpty()) result.addProperty("errorCode", errorCode);
        result.add("stateDelta", stateDelta == null ? new JsonObject() : stateDelta);
        return result;
    }
}
