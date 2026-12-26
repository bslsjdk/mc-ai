package io.mcai.api;

import java.util.HashSet;
import java.util.List;
import java.util.Set;

/** Immutable metadata declared by a plugin at registration time. */
public record PluginDescriptor(
        String id,
        String version,
        PluginApiVersion apiVersion,
        List<PluginDependency> dependencies,
        List<PluginDependency> optionalDependencies,
        Set<PluginCapability> capabilities) {

    public PluginDescriptor {
        PluginValidation.requirePluginId(id, "id");
        PluginValidation.requireVersion(version);
        if (apiVersion == null) {
            throw new IllegalArgumentException("apiVersion must not be null");
        }
        dependencies = copyDependencies(dependencies, "dependencies");
        optionalDependencies = copyDependencies(optionalDependencies, "optionalDependencies");
        capabilities = copyCapabilities(capabilities);
        Set<String> declared = new HashSet<>();
        for (PluginDependency dependency : dependencies) {
            if (!declared.add(dependency.pluginId())) {
                throw new IllegalArgumentException("Duplicate dependency '" + dependency.pluginId() + "'");
            }
        }
        for (PluginDependency dependency : optionalDependencies) {
            if (!declared.add(dependency.pluginId())) {
                throw new IllegalArgumentException("Duplicate dependency '" + dependency.pluginId() + "'");
            }
        }
    }

    public PluginDescriptor(String id, String version, PluginApiVersion apiVersion,
                            List<PluginDependency> dependencies,
                            List<PluginDependency> optionalDependencies) {
        this(id, version, apiVersion, dependencies, optionalDependencies, Set.of());
    }

    public PluginDescriptor(String id, String version, PluginApiVersion apiVersion) {
        this(id, version, apiVersion, List.of(), List.of(), Set.of());
    }

    private static List<PluginDependency> copyDependencies(List<PluginDependency> source, String field) {
        if (source == null) {
            throw new IllegalArgumentException(field + " must not be null");
        }
        for (PluginDependency dependency : source) {
            if (dependency == null) {
                throw new IllegalArgumentException(field + " must not contain null entries");
            }
        }
        return List.copyOf(source);
    }

    private static Set<PluginCapability> copyCapabilities(Set<PluginCapability> source) {
        if (source == null) {
            throw new IllegalArgumentException("capabilities must not be null");
        }
        for (PluginCapability capability : source) {
            if (capability == null) {
                throw new IllegalArgumentException("capabilities must not contain null entries");
            }
        }
        return Set.copyOf(source);
    }
}
