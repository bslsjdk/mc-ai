package io.mcai.api;

/** Lifecycle contract implemented by every explicitly registered mc-ai plugin. */
public interface McAiPlugin {
    /** Called when the plugin is started. A thrown exception fails startup and triggers rollback. */
    void onStart(PluginContext context) throws Exception;

    /** Called when the plugin is stopped or rolled back. */
    void onStop(PluginContext context) throws Exception;
}
