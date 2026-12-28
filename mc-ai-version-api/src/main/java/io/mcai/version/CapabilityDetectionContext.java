package io.mcai.version;

import java.util.Map;

/** Environment facts supplied to a version adapter's capability detector. */
public record CapabilityDetectionContext(String versionId, String loader, boolean clientAvailable,
                                         boolean headless, Map<String, String> environment) {
    public CapabilityDetectionContext {
        if (versionId == null || versionId.isBlank()) throw new IllegalArgumentException("versionId required");
        if (loader == null || loader.isBlank()) throw new IllegalArgumentException("loader required");
        environment = environment == null ? Map.of() : Map.copyOf(environment);
    }

    public String environment(String key) { return environment.get(key); }
}
