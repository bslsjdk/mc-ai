package io.mcai.version;

import java.util.List;

/** Capability declaration for one version/loader adapter. */
public record CapabilityDeclaration(CapabilityId capability, CapabilityAvailability availability,
                                    String declaredBy, String detail, List<Degradation> degradations,
                                    List<VersionEvidence> evidence, CapabilityError error) {
    public CapabilityDeclaration {
        if (capability == null) throw new IllegalArgumentException("capability required");
        if (availability == null) throw new IllegalArgumentException("availability required");
        if (declaredBy == null || declaredBy.isBlank()) throw new IllegalArgumentException("declaredBy required");
        if (detail == null) detail = "";
        degradations = degradations == null ? List.of() : List.copyOf(degradations);
        evidence = evidence == null ? List.of() : List.copyOf(evidence);
        if (availability == CapabilityAvailability.AVAILABLE && error != null) {
            throw new IllegalArgumentException("AVAILABLE capability must not carry an error");
        }
        if (availability != CapabilityAvailability.AVAILABLE && error == null) {
            throw new IllegalArgumentException(availability + " capability requires an error/missing reason");
        }
        if (availability == CapabilityAvailability.AVAILABLE && evidence.stream().noneMatch(VersionEvidence::real)) {
            if (!evidence.isEmpty()) {
                throw new IllegalArgumentException("AVAILABLE capability needs real evidence; simulated-only is not enough");
            }
        }
    }
}
