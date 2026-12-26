package io.mcai.runtime;

/** Immutable generic view of the client runtime state and current world session. */
public record RuntimeSnapshot(
        RuntimeState state,
        String gameVersion,
        String dimensionId,
        long sessionId,
        long tick,
        long eventSequence) {

    public RuntimeSnapshot {
        if (state == null) {
            throw new IllegalArgumentException("state must not be null");
        }
        if (gameVersion == null || gameVersion.isBlank()) {
            throw new IllegalArgumentException("gameVersion must not be blank");
        }
        if (dimensionId == null) {
            throw new IllegalArgumentException("dimensionId must not be null");
        }
        if (sessionId < 0) {
            throw new IllegalArgumentException("sessionId must be >= 0");
        }
        if (tick < 0) {
            throw new IllegalArgumentException("tick must be >= 0");
        }
        if (eventSequence < 0) {
            throw new IllegalArgumentException("eventSequence must be >= 0");
        }
    }

    /** True only while a world session is active. */
    public boolean inWorld() {
        return state == RuntimeState.IN_WORLD;
    }
}
