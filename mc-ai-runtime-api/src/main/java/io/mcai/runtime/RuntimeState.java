package io.mcai.runtime;

/** Generic client runtime lifecycle states, independent of any game or mod loader. */
public enum RuntimeState {
    CLIENT_STARTING,
    CLIENT_READY,
    IN_WORLD,
    WORLD_DISCONNECTED,
    CLIENT_STOPPING,
    CLIENT_STOPPED,
    FAILED
}
