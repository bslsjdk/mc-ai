package io.mcai.api;

/** Lifecycle state of a registered plugin. */
public enum PluginState {
    REGISTERED,
    STARTING,
    STARTED,
    STOPPING,
    STOPPED,
    FAILED
}
