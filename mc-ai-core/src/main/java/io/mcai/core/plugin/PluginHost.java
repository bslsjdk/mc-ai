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
    private final PluginLog log;
    private final Map<String, PluginLoader.LoadedPlugin> loaded = new LinkedHashMap<>();

    public PluginHost(PluginStore store, PluginManager manager) {
        this(store, manager, new PluginLog());
    }

    public PluginHost(PluginStore store, PluginManager manager, PluginLog log) {
        this.store = store;
        this.manager = manager;
        this.log = log;
    }

    public PluginLog log() {
        return log;
    }

    /** Loads an installed plugin into the kernel after checking its permission grant. */
    public PluginDescriptor load(String id) throws IOException {
        if (loaded.containsKey(id)) {
            throw new PluginException(id, "Plugin '" + id + "' is already loaded", null);
        }
        PluginStore.InstalledPlugin installed = store.find(id)
                .orElseThrow(() -> new PluginException(id, "Plugin '" + id + "' is not installed", null));
        if (!store.grants().isGranted(installed.manifest(), installed.contentHash())) {
            String message = "Permissions for '" + id + "@" + installed.version()
                    + "' have not been granted (or changed since the last grant)";
            log.record(id, "ERROR", message);
            throw new PluginException(id, message, null);
        }
        PluginLoader.LoadedPlugin loadedPlugin;
        PluginDescriptor descriptor = descriptorOf(installed.manifest());
        try {
            loadedPlugin = PluginLoader.load(installed.dir(), installed.manifest());
        } catch (RuntimeException e) {
            log.record(id, "ERROR", "Load failed: " + e.getMessage());
            throw e;
        }
        try {
            manager.register(loadedPlugin.plugin(), descriptor);
        } catch (RuntimeException e) {
            loadedPlugin.close();
            log.record(id, "ERROR", "Register failed: " + e.getMessage());
            throw e;
        }
        loaded.put(id, loadedPlugin);
        log.record(id, "INFO", "Loaded " + installed.version());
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
        try {
            manager.startAll();
        } catch (RuntimeException e) {
            log.record("plugin.host", "ERROR", "startAll failed: " + e.getMessage());
            throw e;
        }
        for (String id : loaded.keySet()) {
            log.record(id, "INFO", "Started");
        }
    }

    public void stopAll() {
        try {
            manager.stopAll();
        } catch (RuntimeException e) {
            log.record("plugin.host", "ERROR", "stopAll failed: " + e.getMessage());
            throw e;
        }
        for (String id : loaded.keySet()) {
            log.record(id, "INFO", "Stopped");
        }
    }

    public void unload(String id) {
        try {
            if (loaded.containsKey(id) && manager.stateOf(id) == PluginState.STARTED) {
                manager.stop(id);
            }
            PluginLoader.LoadedPlugin plugin = loaded.remove(id);
            if (plugin != null) {
                plugin.close();
                log.record(id, "INFO", "Unloaded");
            }
        } catch (RuntimeException e) {
            log.record(id, "ERROR", "Unload failed: " + e.getMessage());
            throw e;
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
