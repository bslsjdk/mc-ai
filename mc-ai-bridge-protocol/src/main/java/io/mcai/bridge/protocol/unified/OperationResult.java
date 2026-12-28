package io.mcai.bridge.protocol.unified;

import com.google.gson.JsonObject;

/** Unified execution result; VERIFIED requires real observation verification. */
public record OperationResult(String requestId, String operation, ExecutionState state, boolean verified,
                              String detail, ApiError error, JsonObject observation, long tick) {
    public OperationResult {
        if (requestId == null || requestId.isBlank()) throw new IllegalArgumentException("requestId required");
        if (operation == null || operation.isBlank()) throw new IllegalArgumentException("operation required");
        if (state == null) throw new IllegalArgumentException("state required");
        if (detail == null) detail = "";
        if (observation == null) observation = new JsonObject();
        observation = observation.deepCopy();
        if (state == ExecutionState.VERIFIED && !verified) {
            throw new IllegalArgumentException("VERIFIED result requires verified=true");
        }
        if (state == ExecutionState.VERIFIED && error != null) {
            throw new IllegalArgumentException("VERIFIED result must not carry an error");
        }
        if (state == ExecutionState.FAILED && error == null) {
            throw new IllegalArgumentException("FAILED result requires an error");
        }
        if ((state == ExecutionState.UNSUPPORTED || state == ExecutionState.TIMEOUT) && error == null) {
            throw new IllegalArgumentException(state + " result requires an error");
        }
    }

    public JsonObject toJson() {
        JsonObject object = new JsonObject();
        object.addProperty("type", UnifiedOperations.MESSAGE_OPERATION_RESULT);
        object.addProperty("requestId", requestId);
        object.addProperty("operation", operation);
        object.addProperty("state", state.name());
        object.addProperty("verified", verified);
        object.addProperty("detail", detail);
        if (error != null) object.add("error", error.toJson());
        object.add("observation", observation.deepCopy());
        object.addProperty("tick", tick);
        return object;
    }

    public static OperationResult from(JsonObject object) {
        return new OperationResult(object.get("requestId").getAsString(), object.get("operation").getAsString(),
                ExecutionState.valueOf(object.get("state").getAsString()),
                object.has("verified") && object.get("verified").getAsBoolean(),
                object.has("detail") ? object.get("detail").getAsString() : "",
                object.has("error") && object.get("error").isJsonObject()
                        ? ApiError.from(object.getAsJsonObject("error")) : null,
                object.has("observation") && object.get("observation").isJsonObject()
                        ? object.getAsJsonObject("observation") : new JsonObject(),
                object.has("tick") ? object.get("tick").getAsLong() : -1L);
    }
}
