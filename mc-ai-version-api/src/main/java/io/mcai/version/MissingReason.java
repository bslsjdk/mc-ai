package io.mcai.version;

/** Why a capability is missing or unavailable. */
public enum MissingReason {
    NOT_IMPLEMENTED,
    VERSION_UNSUPPORTED,
    LOADER_UNSUPPORTED,
    ENVIRONMENT_MISSING,
    NOT_VERIFIED,
    DISABLED_BY_CONFIGURATION,
    PROTOCOL_UNSUPPORTED,
    INTERNAL_ERROR
}
