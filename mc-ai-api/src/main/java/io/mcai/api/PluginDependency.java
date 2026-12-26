package io.mcai.api;

/** A dependency on another plugin identified by its plugin id. */
public record PluginDependency(String pluginId) {
    public PluginDependency {
        PluginValidation.requirePluginId(pluginId, "pluginId");
    }
}
