package io.mcai.version;

import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Optional;

/** Registry resolving a game version id to its declared adapter and descriptor. */
public final class VersionAdapterRegistry {
    private final Map<String, VersionAdapter> byVersion = new LinkedHashMap<>();
    private final Map<String, VersionAdapter> byId = new LinkedHashMap<>();

    public VersionAdapterRegistry register(VersionAdapter adapter) {
        if (adapter == null) throw new IllegalArgumentException("adapter required");
        String adapterId = adapter.adapterId();
        VersionDescriptor descriptor = adapter.descriptor();
        if (adapterId == null || adapterId.isBlank()) throw new IllegalArgumentException("adapterId required");
        if (descriptor == null) throw new IllegalArgumentException("descriptor required");
        if (!adapterId.equals(descriptor.adapterId())) {
            throw new IllegalArgumentException("adapterId mismatch: " + adapterId + " != " + descriptor.adapterId());
        }
        if (byId.containsKey(adapterId)) throw new IllegalArgumentException("duplicate adapter id: " + adapterId);
        if (byVersion.containsKey(descriptor.id())) {
            throw new IllegalArgumentException("duplicate version adapter: " + descriptor.id());
        }
        byId.put(adapterId, adapter);
        byVersion.put(descriptor.id(), adapter);
        return this;
    }

    public Optional<VersionAdapter> find(String versionId) {
        return Optional.ofNullable(versionId == null ? null : byVersion.get(versionId));
    }

    public Optional<VersionDescriptor> descriptor(String versionId) {
        return find(versionId).map(VersionAdapter::descriptor);
    }

    public Optional<CapabilityReport> detectCapabilities(String versionId, CapabilityDetectionContext context) {
        return find(versionId).map(adapter -> adapter.detectCapabilities(context));
    }

    public List<VersionDescriptor> descriptors() {
        List<VersionDescriptor> result = new ArrayList<>();
        for (VersionAdapter adapter : byVersion.values()) result.add(adapter.descriptor());
        return List.copyOf(result);
    }
}
