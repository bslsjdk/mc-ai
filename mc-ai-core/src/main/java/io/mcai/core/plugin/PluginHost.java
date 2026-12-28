package io.mcai.core.plugin;

import io.mcai.api.PluginApiVersion;
import io.mcai.api.PluginCapability;
import io.mcai.api.PluginDescriptor;
import io.mcai.api.PluginException;
import io.mcai.api.PluginState;
import io.mcai.core.PluginManager;

import java.io.IOException;
import java.util.LinkedHashMap;
import java.util.LinkedHashSet;
import java.util.Map;
import java.util.Set;

/**
 * Connects the managed plugin directory to the lifecycle kernel: an installed plugin is only
 * loaded into the {@link PluginManager} when its content hash matches a recorded permission
 * grant; enabled plugins are then started in dependency order.
 */
public final class PluginHost implements AutoCloseable {
    private final PluginStore store;
    private final PluginManager manager;
    private final Map<String, PluginLoader.LoadedPlugin> loaded = new LinkedHashMap<>();

    public PluginHost(PluginStore store, PluginManager manager) {
        this.store = store;
        this.manager = manager;
    }

    /** Loads an installed plugin into the kernel after checking its permission grant. */
    public PluginDescriptor load(String id) throws IOException {
        if (loaded.containsKey(id)) {
            throw new PluginException(id, "Plugin '" + id + "' is already loaded", null);
        }
        PluginStore.InstalledPlugin installed = store.find(id)
                .orElseThrow(() -> new PluginException(id, "Plugin '" + id + "' is not installed", null));
        if (!store.grants().isGranted(installed.manifest(), installed.contentHash())) {
            throw new PluginException(id, "Permissions for '" + id + "@" + installed.version()
                    + "' have not been granted (or changed since the last grant)", null);
        }
        PluginLoader.LoadedPlugin loadedPlugin = PluginLoader.load(installed.dir(), installed.manifest());
        PluginDescriptor descriptor = descriptorOf(installed.manifest());
        try {
            manager.register(loadedPlugin.plugin(), descriptor);
        } catch (RuntimeException e) {
            loadedPlugin.close();
            throw e;
        }
        loaded.put(id, loadedPlugin);
        return descriptor;
    }

    /** Loads every enabled plugin (requires a matching permission grant for each). */
    public void loadEnabled() throws IOException {
        for (String id : store.enabled()) {
            if (!loaded.containsKey(id)) {
                load(id);
            }
        }
    }

    /** Starts all loaded plugins in deterministic dependency order. */
    public void startAll() {
        manager.startAll();
    }

    public void stopAll() {
        manager.stopAll();
    }

    public void unload(String id) {
        if (loaded.containsKey(id) && manager.stateOf(id) == PluginState.STARTED) {
            manager.stop(id);
        }
        PluginLoader.LoadedPlugin plugin = loaded.remove(id);
        if (plugin != null) {
            plugin.close();
        }
    }

    public boolean isLoaded(String id) {
        return loaded.containsKey(id);
    }

    /** Kernel state of a loaded plugin; NOT_LOADED when it is not loaded. */
    public String stateOf(String id) {
        return loaded.containsKey(id) ? manager.stateOf(id).name() : "NOT_LOADED";
    }

    @Override
    public void close() {
        for (String id : new LinkedHashSet<>(loaded.keySet())) {
            try {
                unload(id);
            } catch (RuntimeException ignored) {
                // keep releasing the remaining plugins
            }
        }
    }

    private static PluginDescriptor descriptorOf(PluginManifest manifest) {
        Set<PluginCapability> capabilities = new LinkedHashSet<>();
        for (String capability : manifest.capabilities()) {
            try {
                capabilities.add(PluginCapability.valueOf(capability));
            } catch (IllegalArgumentException ignored) {
                // unknown capability tags stay descriptive only
            }
        }
        return new PluginDescriptor(manifest.id(), manifest.version(), PluginApiVersion.parse(manifest.apiVersion()),
                manifest.dependencies(), manifest.optionalDependencies(), capabilities);
    }
}
