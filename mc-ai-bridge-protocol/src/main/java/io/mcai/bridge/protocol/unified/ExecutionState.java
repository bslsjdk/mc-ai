package io.mcai.bridge.protocol.unified;

/** Stable operation result states shared by the external unified interface. */
public enum ExecutionState {
    REQUESTED,
    ACCEPTED,
    RUNNING,
    VERIFIED,
    FAILED,
    UNSUPPORTED,
    TIMEOUT,
    CANCELLED
}
