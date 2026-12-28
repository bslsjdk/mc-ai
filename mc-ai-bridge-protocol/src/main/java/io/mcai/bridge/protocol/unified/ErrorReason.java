package io.mcai.bridge.protocol.unified;

/** Missing/unsupported reasons mirrored by the version capability model. */
public enum ErrorReason {
    NOT_IMPLEMENTED,
    VERSION_UNSUPPORTED,
    LOADER_UNSUPPORTED,
    ENVIRONMENT_MISSING,
    NOT_VERIFIED,
    DISABLED_BY_CONFIGURATION,
    PROTOCOL_UNSUPPORTED,
    INVALID_ARGUMENT,
    TIMEOUT,
    ACTION_FAILED,
    INTERNAL_ERROR
}
