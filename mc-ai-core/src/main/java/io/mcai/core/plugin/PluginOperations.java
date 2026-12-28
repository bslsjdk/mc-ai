package io.mcai.core.plugin;

import io.mcai.core.PluginManager;

import java.io.IOException;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/**
 * Structured operations behind the external-agent plugin tools
 * ({@code plugin.list / plugin.install / plugin.update / plugin.enable / plugin.disable /
 * plugin.uninstall}). External agents may request operations; dangerous permission grants and
 * enabling still require a user-confirmed grant record written by the UI layer via
 * {@link PluginGrants#grant}.
 */
public final class PluginOperations {
    private final PluginStore store;
    private final PluginHost host;

    public PluginOperations(PluginStore store, PluginHost host) {
        this.store = store;
        this.host = host;
    }

    public PluginLog log() {
        return host.log();
    }

    public PluginStore store() {
        return store;
    }

    public PluginHost host() {
        return host;
    }

    /** plugin.list: installed plugins with id, version, enabled, granted, loaded, state. */
    public List<Map<String, Object>> list() {
        List<Map<String, Object>> result = new ArrayList<>();
        for (PluginStore.InstalledPlugin installed : store.installed()) {
            Map<String, Object> entry = new LinkedHashMap<>();
            entry.put("id", installed.id());
            entry.put("version", installed.version());
            entry.put("enabled", store.isEnabled(installed.id()));
            entry.put("granted", store.grants().isGranted(installed.manifest(), installed.contentHash()));
            entry.put("loaded", host.isLoaded(installed.id()));
            entry.put("permissions", installed.manifest().permissions().stream().map(Enum::name).toList());
            entry.put("state", host.isLoaded(installed.id())
                    ? managerState(installed.id()) : "NOT_LOADED");
            result.add(entry);
        }
        return result;
    }

    /** plugin.install: verify, stage and register; enabling still requires a grant. */
    public Map<String, Object> install(Path sourceDir) throws IOException {
        PluginStore.InstalledPlugin installed = store.install(sourceDir);
        return summary(installed);
    }

    /** plugin.update: replace an installed plugin with a strictly newer version. */
    public Map<String, Object> update(Path sourceDir) throws IOException {
        PluginStore.InstalledPlugin installed = store.update(sourceDir);
        return summary(installed);
    }

    /** plugin.enable: loads (grant required) and starts via the kernel. */
    public void enable(String id) throws IOException {
        store.enable(id);
        if (!host.isLoaded(id)) {
            host.load(id);
        }
        host.startAll();
    }

    /** plugin.disable: stops, unloads and clears the enabled flag; files and grant record stay. */
    public void disable(String id) throws IOException {
        host.unload(id);
        store.disable(id);
    }

    /** plugin.uninstall: refuses while other installed plugins depend on it. */
    public void uninstall(String id) throws IOException {
        host.unload(id);
        store.uninstall(id);
    }

    private String managerState(String id) {
        try {
            return host().stateOf(id);
        } catch (RuntimeException e) {
            return "NOT_LOADED";
        }
    }

    private static Map<String, Object> summary(PluginStore.InstalledPlugin installed) {
        Map<String, Object> entry = new LinkedHashMap<>();
        entry.put("id", installed.id());
        entry.put("version", installed.version());
        entry.put("contentHash", installed.contentHash());
        entry.put("permissions", installed.manifest().permissions().stream().map(Enum::name).toList());
        return entry;
    }
}
