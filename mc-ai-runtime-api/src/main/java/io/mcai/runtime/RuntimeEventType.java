package io.mcai.runtime;

/** Kinds of runtime events delivered to {@link RuntimeEventListener}s. */
public enum RuntimeEventType {
    STATE_CHANGED,
    SESSION_JOINED,
    SESSION_LEFT,
    DIMENSION_CHANGED
}
