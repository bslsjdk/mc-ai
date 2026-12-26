package io.mcai.api;

import java.util.Optional;

/**
 * Controlled service access handed to a plugin during lifecycle callbacks.
 *
 * <p>The context exposes only typed Java service interfaces. It never exposes game,
 * loader-specific or class-loader internals.
 */
public interface PluginContext {
    /** Id of the plugin this context belongs to. */
    String pluginId();

    /** Registers a service owned by this plugin. Duplicate service types are rejected. */
    <T> void registerService(Class<T> serviceType, T service);

    /** Looks up a service registered by a started plugin. */
    <T> Optional<T> findService(Class<T> serviceType);
}
