package io.mcai.bridge.protocol.unified;

import com.google.gson.JsonObject;

/** Machine-readable error for failed/unsupported/timed-out operations or missing capabilities. */
public record ApiError(String code, String message, boolean retryable, ErrorReason reason) {
    public ApiError {
        if (code == null || code.isBlank()) throw new IllegalArgumentException("error code required");
        if (message == null || message.isBlank()) throw new IllegalArgumentException("error message required");
        if (reason == null) throw new IllegalArgumentException("error reason required");
        code = code.strip();
        message = message.strip();
    }

    public JsonObject toJson() {
        JsonObject object = new JsonObject();
        object.addProperty("code", code);
        object.addProperty("message", message);
        object.addProperty("retryable", retryable);
        object.addProperty("reason", reason.name());
        return object;
    }

    public static ApiError from(JsonObject object) {
        return new ApiError(object.get("code").getAsString(), object.get("message").getAsString(),
                object.has("retryable") && object.get("retryable").getAsBoolean(),
                ErrorReason.valueOf(object.get("reason").getAsString()));
    }
}
