package io.mcai.version;

import java.util.ArrayList;
import java.util.Collections;
import java.util.EnumMap;
import java.util.List;
import java.util.Map;
import java.util.Optional;
import java.util.TreeMap;

/** Snapshot of all capability declarations detected for one version/loader environment. */
public final class CapabilityReport {
    private final String versionId;
    private final String adapterId;
    private final Map<CapabilityId, CapabilityDeclaration> declarations;
    private final List<Degradation> degradations;

    public CapabilityReport(String versionId, String adapterId,
                            Map<CapabilityId, CapabilityDeclaration> declarations) {
        if (versionId == null || versionId.isBlank()) throw new IllegalArgumentException("versionId required");
        if (adapterId == null || adapterId.isBlank()) throw new IllegalArgumentException("adapterId required");
        if (declarations == null) throw new IllegalArgumentException("declarations required");
        this.versionId = versionId;
        this.adapterId = adapterId;
        this.declarations = Map.copyOf(new TreeMap<>(declarations));
        List<Degradation> all = new ArrayList<>();
        for (CapabilityDeclaration declaration : this.declarations.values()) {
            all.addAll(declaration.degradations());
        }
        this.degradations = List.copyOf(all);
    }

    public String versionId() { return versionId; }
    public String adapterId() { return adapterId; }
    public Map<CapabilityId, CapabilityDeclaration> declarations() { return declarations; }
    public List<Degradation> degradations() { return degradations; }

    public Optional<CapabilityDeclaration> declaration(CapabilityId id) {
        return Optional.ofNullable(id == null ? null : declarations.get(id));
    }

    /** AVAILABLE and EXPERIMENTAL are callable; EXPERIMENTAL is still reported as such. */
    public boolean callable(CapabilityId id) {
        CapabilityDeclaration d = declarations.get(id);
        return d != null && (d.availability() == CapabilityAvailability.AVAILABLE
                || d.availability() == CapabilityAvailability.EXPERIMENTAL);
    }

    public Optional<CapabilityError> missingReason(CapabilityId id) {
        CapabilityDeclaration d = declarations.get(id);
        if (d == null) {
            return Optional.of(new CapabilityError("CAPABILITY_NOT_DECLARED",
                    "capability " + id + " is not declared for " + versionId, false,
                    MissingReason.NOT_IMPLEMENTED));
        }
        return Optional.ofNullable(d.error());
    }

    public List<CapabilityDeclaration> missing() {
        List<CapabilityDeclaration> result = new ArrayList<>();
        for (CapabilityDeclaration d : declarations.values()) {
            if (!callable(d.capability())) result.add(d);
        }
        return Collections.unmodifiableList(result);
    }

    /** Reports this capability as experimental/unavailable while preserving existing declarations. */
    public CapabilityReport withDeclaration(CapabilityDeclaration declaration) {
        Map<CapabilityId, CapabilityDeclaration> merged = new TreeMap<>(declarations);
        merged.put(declaration.capability(), declaration);
        return new CapabilityReport(versionId, adapterId, merged);
    }
}
