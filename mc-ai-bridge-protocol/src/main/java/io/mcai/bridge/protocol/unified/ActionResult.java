package io.mcai.bridge.protocol.unified;

import com.google.gson.JsonObject;

/**
 * Stable action execution result. COMPLETED requires stateDelta evidence from a real game
 * observation; FAILED/REJECTED require reason/errorCode; ticks >= 0 is elapsed client ticks.
 */
public record ActionResult(String requestId, String action, ActionStatus status, int ticks,
                           String reason, String errorCode, JsonObject stateDelta) {
    public ActionResult {
        if (requestId == null || requestId.isBlank()) throw new IllegalArgumentException("requestId required");
        if (action == null || action.isBlank()) throw new IllegalArgumentException("action required");
        if (status == null) throw new IllegalArgumentException("status required");
        if (ticks < 0) throw new IllegalArgumentException("ticks must be >= 0");
        reason = reason == null ? "" : reason.strip();
        errorCode = errorCode == null ? "" : errorCode.strip();
        stateDelta = stateDelta == null ? new JsonObject() : stateDelta.deepCopy();
        if (status == ActionStatus.FAILED || status == ActionStatus.REJECTED) {
            if (errorCode.isBlank()) throw new IllegalArgumentException(status + " requires errorCode");
        }
        if (status == ActionStatus.COMPLETED && stateDelta.isEmpty() && reason.isBlank()) {
            throw new IllegalArgumentException("COMPLETED requires stateDelta evidence or reason");
        }
    }

    public JsonObject toJson() {
        JsonObject object = new JsonObject();
        object.addProperty("type", UnifiedOperations.MESSAGE_ACTION_RESULT);
        object.addProperty("requestId", requestId);
        object.addProperty("action", action);
        object.addProperty("status", status.name());
        object.addProperty("ticks", ticks);
        if (!reason.isEmpty()) object.addProperty("reason", reason);
        if (!errorCode.isEmpty()) object.addProperty("errorCode", errorCode);
        object.add("stateDelta", stateDelta.deepCopy());
        return object;
    }

    public static ActionResult from(JsonObject object) {
        return new ActionResult(object.get("requestId").getAsString(), object.get("action").getAsString(),
                ActionStatus.valueOf(object.get("status").getAsString()),
                object.has("ticks") ? object.get("ticks").getAsInt() : 0,
                object.has("reason") ? object.get("reason").getAsString() : "",
                object.has("errorCode") ? object.get("errorCode").getAsString() : "",
                object.has("stateDelta") && object.get("stateDelta").isJsonObject()
                        ? object.getAsJsonObject("stateDelta") : new JsonObject());
    }
}
