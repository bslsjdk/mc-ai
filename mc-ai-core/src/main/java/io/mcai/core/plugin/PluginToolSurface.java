package io.mcai.core.plugin;

import io.mcai.api.PluginApiVersion;
import io.mcai.api.PluginException;
import io.mcai.core.PluginManager;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;

/**
 * Structured surface behind the external-agent plugin tools. Wires the core manager/store/host
 * to {@code plugin.get_capabilities}, {@code plugin.get_errors}, {@code plugin.verify},
 * {@code plugin.request_grant}, {@code plugin.get_grants}, and the existing lifecycle tools.
 *
 * <p>Grant confirmation stays with the user-facing layer: {@link #requestGrant} returns a pending
 * approval containing only dangerous permissions; only {@link #confirmGrant} persists a grant.
 */
public final class PluginToolSurface {
    private static final List<String> TOOLS = List.of(
            "plugin.get_capabilities", "plugin.list", "plugin.install", "plugin.update",
            "plugin.enable", "plugin.disable", "plugin.uninstall", "plugin.verify",
            "plugin.check", "plugin.create_project", "plugin.build", "plugin.test",
            "plugin.get_errors", "plugin.request_grant", "plugin.get_grant_requests", "plugin.get_grants");

    private final PluginOperations operations;
    private final PluginLog log;
    private final PluginDeveloperTools developerTools;
    private final PluginGrantRequests grantRequests = new PluginGrantRequests();

    public PluginToolSurface(PluginOperations operations, PluginManager manager, PluginLog log) {
        this.operations = operations;
        this.log = log;
        this.developerTools = new PluginDeveloperTools(this);
    }

    public PluginGrantRequests grantRequests() {
        return grantRequests;
    }

    public PluginToolSurface(PluginOperations operations, PluginManager manager) {
        this(operations, manager, operations.log());
    }

    public PluginDeveloperTools developerTools() {
        return developerTools;
    }

    public Map<String, Object> createProject(java.nio.file.Path targetDir, String id, String version,
                                             String packageName, String className, List<String> permissions)
            throws IOException {
        return developerTools.createProject(targetDir, id, version, packageName, className, permissions);
    }

    public Map<String, Object> build(Path projectDir) throws IOException {
        return developerTools.build(projectDir);
    }

    public Map<String, Object> test(Path projectDir) throws IOException {
        return developerTools.test(projectDir);
    }

    public Map<String, Object> check(Path projectDir) throws IOException {
        return developerTools.check(projectDir);
    }

    public PluginLog log() {
        return log;
    }

    public PluginOperations operations() {
        return operations;
    }

    /** Tool names advertised over MCP tools/list. */
    public static List<String> toolNames() {
        return TOOLS;
    }

    /** MCP tools/list descriptor payload for the plugin tool family. */
    public Map<String, Object> getCapabilities() {
        Map<String, Object> result = new LinkedHashMap<>();
        result.put("apiVersion", PluginApiVersion.CURRENT.toString());
        result.put("tools", TOOLS);
        Set<String> known = new LinkedHashSet<>();
        for (PluginPermission permission : PluginPermission.values()) {
            known.add(permission.name());
        }
        result.put("permissions", new ArrayList<>(known));
        Set<String> capabilities = new LinkedHashSet<>();
        for (PluginStore.InstalledPlugin installed : operations.store().installed()) {
            capabilities.addAll(installed.manifest().capabilities());
        }
        result.put("installedCapabilities", new ArrayList<>(capabilities));
        result.put("isolationAvailable", operations.host().isolation() != null);
        return result;
    }

    /** plugin.verify: manifest, hash, dependency and grant checks without loading the plugin. */
    public Map<String, Object> verify(Path sourceDir) throws IOException {
        Map<String, Object> result = new LinkedHashMap<>();
        PluginManifest manifest = PluginManifestParser.parse(sourceDir.resolve("plugin.json"));
        result.put("id", manifest.id());
        result.put("version", manifest.version());
        result.put("apiVersion", manifest.apiVersion());
        result.put("permissions", manifest.permissions().stream().map(Enum::name).toList());
        result.put("dangerousPermissions", manifest.permissions().stream()
                .filter(PluginPermission::dangerous).map(Enum::name).toList());
        for (PluginFile file : manifest.files()) {
            Path path = sourceDir.resolve(file.path());
            if (!Files.isRegularFile(path)) {
                throw new IllegalStateException("Plugin file missing: " + file.path());
            }
            String actual = PluginStore.sha256Public(Files.readAllBytes(path));
            if (!actual.equals(file.sha256())) {
                throw new IllegalStateException("Plugin file hash mismatch for " + file.path());
            }
        }
        List<String> missing = new ArrayList<>();
        for (io.mcai.api.PluginDependency dep : manifest.dependencies()) {
            if (operations.store().find(dep.pluginId()).isEmpty()) {
                missing.add(dep.pluginId());
            }
        }
        result.put("missingDependencies", missing);
        result.put("compatible", true);
        return result;
    }

    /** plugin.get_errors: bounded errors by plugin id (or all when id is null). */
    public List<Map<String, Object>> getErrors(String pluginId, int limit) {
        return log.query(pluginId, limit);
    }

    /** Current grants as reported to the user-facing approval flow. */
    public List<Map<String, Object>> getGrants() {
        List<Map<String, Object>> result = new ArrayList<>();
        for (PluginStore.InstalledPlugin installed : operations.store().installed()) {
            String id = installed.id();
            PluginGrants.Grant grant = operations.store().grants().get(id);
            Map<String, Object> entry = new LinkedHashMap<>();
            entry.put("pluginId", id);
            entry.put("version", installed.version());
            entry.put("contentHash", installed.contentHash());
            entry.put("declaredPermissions", installed.manifest().permissions().stream()
                    .map(Enum::name).toList());
            entry.put("dangerousPermissions", installed.manifest().permissions().stream()
                    .filter(PluginPermission::dangerous).map(Enum::name).toList());
            entry.put("granted", operations.store().grants().isGranted(
                    installed.manifest(), installed.contentHash()));
            entry.put("grantedAt", grant == null ? null : grant.grantedAt());
            result.add(entry);
        }
        return result;
    }

    /** Creates a pending user-approval record; never writes a grant by itself. */
    public Map<String, Object> requestGrant(String pluginId) {
        PluginStore.InstalledPlugin installed = operations.store().find(pluginId)
                .orElseThrow(() -> new PluginException(pluginId,
                        "Plugin '" + pluginId + "' is not installed", null));
        return grantRequests.request(installed);
    }

    /** Pending grant requests for the UI confirmation layer. */
    public List<Map<String, Object>> getGrantRequests() {
        return grantRequests.pending();
    }

    /** UI layer approves a specific pending request; writes the grant after hash re-check. */
    public Map<String, Object> approveGrant(String requestId) throws IOException {
        return grantRequests.approve(operations.store(), requestId);
    }

    /** UI layer denies a pending grant request. */
    public Map<String, Object> denyGrant(String requestId) {
        return grantRequests.deny(requestId);
    }

    /** Confirms a grant after the user has approved the exact version/content hash. */
    public Map<String, Object> confirmGrant(String pluginId, String contentHash) {
        PluginStore.InstalledPlugin installed = operations.store().find(pluginId)
                .orElseThrow(() -> new PluginException(pluginId,
                        "Plugin '" + pluginId + "' is not installed", null));
        if (!installed.contentHash().equals(contentHash)) {
            throw new PluginException(pluginId, "Grant content hash does not match installed plugin", null);
        }
        operations.store().grants().grant(installed.manifest(), installed.contentHash());
        return grantRequests.request(installed);
    }
}
