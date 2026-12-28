package io.mcai.version;

import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;

/** Declarative version description used by the launcher, adapters and support matrix. */
public record VersionDescriptor(String id, String adapterId, String family, VersionRole role,
                                SupportLevel supportLevel, String loader, int javaMajor, String assetsIndex,
                                Map<String, String> features, List<VersionEvidence> evidence,
                                List<CapabilityDeclaration> capabilities, List<Degradation> degradations,
                                String unsupportedReason) {
    public VersionDescriptor {
        requireText(id, "id");
        requireText(adapterId, "adapterId");
        requireText(family, "family");
        if (role == null) throw new IllegalArgumentException("role required");
        if (supportLevel == null) throw new IllegalArgumentException("supportLevel required");
        requireText(loader, "loader");
        if (javaMajor <= 0) throw new IllegalArgumentException("javaMajor must be positive");
        requireText(assetsIndex, "assetsIndex");
        features = features == null ? Map.of() : Map.copyOf(features);
        evidence = evidence == null ? List.of() : List.copyOf(evidence);
        capabilities = capabilities == null ? List.of() : List.copyOf(capabilities);
        degradations = degradations == null ? List.of() : List.copyOf(degradations);
        Set<CapabilityId> seen = new HashSet<>();
        for (CapabilityDeclaration capability : capabilities) {
            if (capability == null) throw new IllegalArgumentException("null capability declaration");
            if (!seen.add(capability.capability())) {
                throw new IllegalArgumentException("duplicate capability declaration: " + capability.capability());
            }
        }
        if (supportLevel == SupportLevel.SUPPORTED) {
            boolean realEvidence = evidence.stream().anyMatch(e -> e.kind() == EvidenceKind.REAL_CLIENT
                    || e.kind() == EvidenceKind.CI_PIPELINE);
            if (!realEvidence) {
                throw new IllegalArgumentException("SUPPORTED version " + id + " requires real client evidence");
            }
            if (unsupportedReason != null && !unsupportedReason.isBlank()) {
                throw new IllegalArgumentException("SUPPORTED version must not carry an unsupported reason");
            }
        }
        if (supportLevel == SupportLevel.UNSUPPORTED && (unsupportedReason == null || unsupportedReason.isBlank())) {
            throw new IllegalArgumentException("UNSUPPORTED version requires a reason");
        }
        if (supportLevel == SupportLevel.UNSUPPORTED && role != VersionRole.UNSUPPORTED) {
            throw new IllegalArgumentException("UNSUPPORTED support level must use UNSUPPORTED role");
        }
        unsupportedReason = unsupportedReason == null ? "" : unsupportedReason.strip();
    }

    public boolean supported() { return supportLevel == SupportLevel.SUPPORTED; }
    public boolean realEvidence() { return evidence.stream().anyMatch(VersionEvidence::real); }

    private static void requireText(String value, String field) {
        if (value == null || value.isBlank()) throw new IllegalArgumentException(field + " required");
    }
}
