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
    private final PluginIsolationConfig isolation;
    private final Map<String, PluginLoader.LoadedPlugin> loaded = new LinkedHashMap<>();
    private final Map<String, PluginHostProcess> isolated = new LinkedHashMap<>();
    private final Set<String> startedIsolated = new LinkedHashSet<>();

    public PluginHost(PluginStore store, PluginManager manager) {
        this(store, manager, new PluginLog(), null);
    }

    public PluginHost(PluginStore store, PluginManager manager, PluginLog log) {
        this(store, manager, log, null);
    }

    public PluginHost(PluginStore store, PluginManager manager, PluginLog log, PluginIsolationConfig isolation) {
        this.store = store;
        this.manager = manager;
        this.log = log;
        this.isolation = isolation;
    }

    public PluginLog log() {
        return log;
    }

    public PluginIsolationConfig isolation() {
        return isolation;
    }

    /** Loads an installed plugin into the kernel after checking its permission grant. */
    public PluginDescriptor load(String id) throws IOException {
        if (loaded.containsKey(id) || isolated.containsKey(id)) {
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
        PluginDescriptor descriptor = descriptorOf(installed.manifest());
        if (isolation != null && isolation.isolated().test(id)) {
            try {
                PluginRpcBroker broker = new PluginRpcBroker(id, installed.manifest().permissions(),
                        log, isolation.backend());
                PluginHostProcess child = PluginHostProcess.start(installed,
                        isolation.apiJar().toString(),
                        isolation.bootstrapJar() == null ? null : isolation.bootstrapJar().toString(),
                        isolation.heapMb(), isolation.readyMs(), broker);
                isolated.put(id, child);
                log.record(id, "INFO", "Loaded isolated host " + installed.version());
                return descriptor;
            } catch (IOException | InterruptedException e) {
                if (e instanceof InterruptedException) {
                    Thread.currentThread().interrupt();
                }
                log.record(id, "ERROR", "Isolated load failed: " + e.getMessage());
                throw new PluginException(id, "Failed to start isolated host for '" + id + "': "
                        + e.getMessage(), e);
            }
        }
        PluginLoader.LoadedPlugin loadedPlugin;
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
        for (Map.Entry<String, PluginHostProcess> entry : isolated.entrySet()) {
            try {
                entry.getValue().send("START");
                startedIsolated.add(entry.getKey());
                log.record(entry.getKey(), "INFO", "Started isolated host");
            } catch (IOException e) {
                log.record(entry.getKey(), "ERROR", "Isolated start failed: " + e.getMessage());
                throw new PluginException(entry.getKey(), "Failed to start isolated plugin: " + e.getMessage(), e);
            }
        }
    }

    /** Starts one loaded plugin (isolated or in-process) without affecting other plugins on failure. */
    public void start(String id) {
        PluginHostProcess child = isolated.get(id);
        if (child != null) {
            if (startedIsolated.contains(id)) {
                return;
            }
            try {
                child.send("START");
                startedIsolated.add(id);
                log.record(id, "INFO", "Started isolated host");
            } catch (IOException e) {
                log.record(id, "ERROR", "Isolated start failed: " + e.getMessage());
                throw new PluginException(id, "Failed to start isolated plugin: " + e.getMessage(), e);
            }
            return;
        }
        manager.start(id);
        log.record(id, "INFO", "Started");
    }

    public void stopAll() {
        for (Map.Entry<String, PluginHostProcess> entry : isolated.entrySet()) {
            try {
                if (entry.getValue().alive()) {
                    entry.getValue().send("STOP");
                }
                startedIsolated.remove(entry.getKey());
                log.record(entry.getKey(), "INFO", "Stopped isolated host");
            } catch (IOException e) {
                log.record(entry.getKey(), "ERROR", "Isolated stop failed: " + e.getMessage());
            }
        }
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
            PluginHostProcess child = isolated.remove(id);
            if (child != null) {
                startedIsolated.remove(id);
                child.close();
                log.record(id, "INFO", "Unloaded isolated host");
            }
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
        return loaded.containsKey(id) || isolated.containsKey(id);
    }

    /** Kernel state of a loaded plugin; NOT_LOADED when it is not loaded. */
    public String stateOf(String id) {
        PluginHostProcess child = isolated.get(id);
        if (child != null) {
            if (!child.alive()) {
                return PluginState.FAILED.name();
            }
            return startedIsolated.contains(id) ? PluginState.STARTED.name() : "LOADED";
        }
        return loaded.containsKey(id) ? manager.stateOf(id).name() : "NOT_LOADED";
    }

    @Override
    public void close() {
        for (String id : new LinkedHashSet<>(isolated.keySet())) {
            try {
                unload(id);
            } catch (RuntimeException ignored) {
                // keep releasing the remaining plugins
            }
        }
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
