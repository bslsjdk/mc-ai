package io.mcai.core.plugin;

import java.nio.file.Path;
import java.util.Objects;
import java.util.function.Predicate;

/**
 * Configuration for running selected plugins in an isolated host JVM instead of the mc-ai process.
 * Only {@code mc-ai-api} plus the plugin's own JARs (and the small PluginHostMain bootstrap) are
 * visible to the child. ClassLoader isolation alone is never treated as a security boundary.
 */
public record PluginIsolationConfig(
        Path apiJar,
        Path bootstrapJar,
        int heapMb,
        long readyMs,
        Predicate<String> isolated,
        PluginRpcBroker.Backend backend) {

    public PluginIsolationConfig {
        Objects.requireNonNull(apiJar, "apiJar is required");
        Objects.requireNonNull(isolated, "isolated predicate is required");
        if (heapMb < 32 || heapMb > 512) {
            throw new IllegalArgumentException("Plugin heap must be between 32 and 512 MB");
        }
        if (readyMs < 500) {
            throw new IllegalArgumentException("Plugin ready timeout must be at least 500ms");
        }
    }

    public static PluginIsolationConfig of(Path apiJar, Path bootstrapJar, int heapMb, Predicate<String> isolated) {
        return new PluginIsolationConfig(apiJar, bootstrapJar, heapMb, 10000, isolated, null);
    }

    public static PluginIsolationConfig of(Path apiJar, Path bootstrapJar, int heapMb, Predicate<String> isolated,
                                           PluginRpcBroker.Backend backend) {
        return new PluginIsolationConfig(apiJar, bootstrapJar, heapMb, 10000, isolated, backend);
    }
}
