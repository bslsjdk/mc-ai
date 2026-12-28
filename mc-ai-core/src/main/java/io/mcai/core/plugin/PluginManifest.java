package io.mcai.core.plugin;

import io.mcai.api.PluginApiVersion;
import io.mcai.api.PluginDependency;

import java.util.HashSet;
import java.util.List;
import java.util.Set;
import java.util.regex.Pattern;

/** Parsed and validated plugin.json manifest of an installable plugin. */
public record PluginManifest(
        String id,
        String version,
        String apiVersion,
        String entrypoint,
        Set<PluginPermission> permissions,
        Set<String> capabilities,
        List<PluginDependency> dependencies,
        List<PluginDependency> optionalDependencies,
        List<PluginFile> files) {

    private static final Pattern PLUGIN_ID = Pattern.compile("^[a-z][a-z0-9]*(?:[._-][a-z0-9]+)*$");
    private static final Pattern PLUGIN_VERSION = Pattern.compile("^\\d+\\.\\d+\\.\\d+(?:[-+][0-9A-Za-z.-]+)?$");
    private static final Pattern ENTRYPOINT = Pattern.compile("^[A-Za-z_$][A-Za-z0-9_$]*(\\.[A-Za-z_$][A-Za-z0-9_$]*)*$");

    public PluginManifest {
        if (id == null || id.isEmpty() || id.length() > 64 || !PLUGIN_ID.matcher(id).matches()) {
            throw new IllegalArgumentException("Invalid plugin id: " + id);
        }
        if (version == null || !PLUGIN_VERSION.matcher(version).matches()) {
            throw new IllegalArgumentException("Invalid plugin version: " + version);
        }
        PluginApiVersion required;
        try {
            required = PluginApiVersion.parse(apiVersion);
        } catch (IllegalArgumentException e) {
            throw new IllegalArgumentException("Invalid apiVersion: " + apiVersion, e);
        }
        if (!PluginApiVersion.CURRENT.isCompatibleWith(required)) {
            throw new IllegalArgumentException("Plugin requires API " + required + " but current API is "
                    + PluginApiVersion.CURRENT);
        }
        if (entrypoint == null || !ENTRYPOINT.matcher(entrypoint).matches()) {
            throw new IllegalArgumentException("Invalid entrypoint class name: " + entrypoint);
        }
        permissions = permissions == null ? Set.of() : Set.copyOf(permissions);
        capabilities = capabilities == null ? Set.of() : Set.copyOf(capabilities);
        dependencies = dependencies == null ? List.of() : List.copyOf(dependencies);
        optionalDependencies = optionalDependencies == null ? List.of() : List.copyOf(optionalDependencies);
        files = files == null ? List.of() : List.copyOf(files);
        if (files.isEmpty()) {
            throw new IllegalArgumentException("manifest must declare at least one file");
        }
        Set<String> seenDeps = new HashSet<>();
        for (PluginDependency dependency : dependencies) {
            if (dependency == null) {
                throw new IllegalArgumentException("dependencies must not contain null");
            }
            if (!seenDeps.add(dependency.pluginId())) {
                throw new IllegalArgumentException("Duplicate dependency: " + dependency.pluginId());
            }
        }
        for (PluginDependency dependency : optionalDependencies) {
            if (dependency == null) {
                throw new IllegalArgumentException("optionalDependencies must not contain null");
            }
            if (!seenDeps.add(dependency.pluginId())) {
                throw new IllegalArgumentException("Duplicate dependency: " + dependency.pluginId());
            }
        }
        Set<String> seenPaths = new HashSet<>();
        for (PluginFile file : files) {
            if (file == null) {
                throw new IllegalArgumentException("files must not contain null");
            }
            if (!seenPaths.add(file.path())) {
                throw new IllegalArgumentException("Duplicate file path: " + file.path());
            }
        }
    }
}
