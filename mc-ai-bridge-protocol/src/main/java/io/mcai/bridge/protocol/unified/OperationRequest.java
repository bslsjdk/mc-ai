package io.mcai.bridge.protocol.unified;

import com.google.gson.JsonObject;

/** Unified request: requestId + operation name + JSON arguments + optional deadline tick. */
public record OperationRequest(String requestId, String operation, JsonObject arguments, long deadlineTick) {
    public OperationRequest {
        if (requestId == null || requestId.isBlank()) throw new IllegalArgumentException("requestId required");
        if (operation == null || operation.isBlank()) throw new IllegalArgumentException("operation required");
        if (arguments == null) throw new IllegalArgumentException("arguments required");
        arguments = arguments.deepCopy();
        if (deadlineTick < -1) throw new IllegalArgumentException("deadlineTick must be >= -1");
    }

    public JsonObject toJson() {
        JsonObject object = new JsonObject();
        object.addProperty("type", UnifiedOperations.MESSAGE_OPERATION_REQUEST);
        object.addProperty("requestId", requestId);
        object.addProperty("operation", operation);
        object.add("arguments", arguments.deepCopy());
        if (deadlineTick >= 0) object.addProperty("deadlineTick", deadlineTick);
        return object;
    }

    public static OperationRequest from(JsonObject object) {
        return new OperationRequest(object.get("requestId").getAsString(), object.get("operation").getAsString(),
                object.has("arguments") ? object.getAsJsonObject("arguments").deepCopy() : new JsonObject(),
                object.has("deadlineTick") ? object.get("deadlineTick").getAsLong() : -1L);
    }
}
