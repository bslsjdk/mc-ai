package io.mcai.version;

/** Lifecycle/verification state of one capability invocation. */
public enum OperationState {
    REQUESTED,
    ACCEPTED,
    RUNNING,
    VERIFIED,
    FAILED,
    UNSUPPORTED,
    TIMEOUT,
    CANCELLED
}
