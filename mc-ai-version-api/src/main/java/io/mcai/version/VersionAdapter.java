package io.mcai.version;

/**
 * Pure-Java adapter contract for one game version (or a version family implementation that
 * emits per-version descriptors). Game/loader specific code lives in separate adapter modules;
 * the core only depends on this SPI.
 */
public interface VersionAdapter {
    String adapterId();

    VersionDescriptor descriptor();

    default boolean supports(String versionId) {
        return descriptor().id().equals(versionId);
    }

    /** Dynamic capability detection for the current loader/client environment. */
    CapabilityReport detectCapabilities(CapabilityDetectionContext context);
}
