package io.mcai.runtime;

/** Immutable runtime event with monotonic sequence and client tick number. */
public record RuntimeEvent(
        long sequence,
        long tick,
        RuntimeEventType type,
        RuntimeState previousState,
        RuntimeState state,
        String dimensionId,
        long sessionId,
        String detail) {

    public RuntimeEvent {
        if (sequence < 0) {
            throw new IllegalArgumentException("sequence must be >= 0");
        }
        if (tick < 0) {
            throw new IllegalArgumentException("tick must be >= 0");
        }
        if (type == null) {
            throw new IllegalArgumentException("type must not be null");
        }
        if (previousState == null || state == null) {
            throw new IllegalArgumentException("previousState and state must not be null");
        }
        if (dimensionId == null) {
            throw new IllegalArgumentException("dimensionId must not be null");
        }
        if (sessionId < 0) {
            throw new IllegalArgumentException("sessionId must be >= 0");
        }
        if (detail == null) {
            detail = "";
        }
    }
}
