package io.mcai.version;

import org.junit.jupiter.api.Test;

import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

class VersionApiTest {
    @Test
    void supportedRequiresRealEvidence() {
        assertThrows(IllegalArgumentException.class, () -> new VersionDescriptor("x", "a", "f",
                VersionRole.PRIMARY_TARGET, SupportLevel.SUPPORTED, "vanilla", 25, "1",
                Map.of(), List.of(), List.of(), List.of(), ""));
        assertThrows(IllegalArgumentException.class, () -> new VersionDescriptor("x", "a", "f",
                VersionRole.PRIMARY_TARGET, SupportLevel.SUPPORTED, "vanilla", 25, "1",
                Map.of(), List.of(new VersionEvidence(EvidenceKind.SIMULATED, "unit", "mock")),
                List.of(), List.of(), ""));
        VersionDescriptor ok = BuiltinVersionMatrix.baseline1211();
        assertTrue(ok.supported());
        assertTrue(ok.realEvidence());
    }

    @Test
    void unsupportedRequiresReasonAndRole() {
        assertThrows(IllegalArgumentException.class, () -> new VersionDescriptor("x", "a", "f",
                VersionRole.UNSUPPORTED, SupportLevel.UNSUPPORTED, "vanilla", 25, "1",
                Map.of(), List.of(), List.of(), List.of(), ""));
        VersionDescriptor unsupported = new VersionDescriptor("x", "a", "f", VersionRole.UNSUPPORTED,
                SupportLevel.UNSUPPORTED, "vanilla", 25, "1", Map.of(), List.of(), List.of(), List.of(),
                "old versions are out of scope");
        assertFalse(unsupported.supported());
        assertEquals("old versions are out of scope", unsupported.unsupportedReason());
    }

    @Test
    void registryDetectsCapabilitiesAndRejectsDuplicates() {
        VersionEvidence evidence = new VersionEvidence(EvidenceKind.REAL_CLIENT,
                "run 1 / job 2", "26.3 launcher real client world test");
        VersionEvidence stateEvidence = new VersionEvidence(EvidenceKind.REAL_CLIENT,
                "run 2 / job 3", "26.3 agent state probe");
        VersionDescriptor descriptor = BuiltinVersionMatrix.target263(evidence, stateEvidence);
        assertEquals(SupportLevel.SUPPORTED, descriptor.supportLevel());
        assertTrue(descriptor.realEvidence());
        VersionAdapter adapter = new VersionAdapter() {
            @Override public String adapterId() { return descriptor.adapterId(); }
            @Override public VersionDescriptor descriptor() { return descriptor; }
            @Override public CapabilityReport detectCapabilities(CapabilityDetectionContext context) {
                Map<CapabilityId, CapabilityDeclaration> declarations = new LinkedHashMap<>();
                declarations.put(CapabilityId.PLAYER_STATE, new CapabilityDeclaration(CapabilityId.PLAYER_STATE,
                        CapabilityAvailability.AVAILABLE, adapterId(), "real client state",
                        List.of(), List.of(evidence), null));
                declarations.put(CapabilityId.BLOCK_BREAK, new CapabilityDeclaration(CapabilityId.BLOCK_BREAK,
                        CapabilityAvailability.NOT_IMPLEMENTED, adapterId(), "not implemented yet",
                        List.of(), List.of(), new CapabilityError("NOT_IMPLEMENTED",
                        "block break not implemented for this version", false, MissingReason.NOT_IMPLEMENTED)));
                return new CapabilityReport(descriptor.id(), adapterId(), declarations);
            }
        };
        VersionAdapterRegistry registry = new VersionAdapterRegistry().register(adapter);
        assertTrue(registry.descriptor("26.3").isPresent());
        CapabilityReport report = registry.detectCapabilities("26.3",
                new CapabilityDetectionContext("26.3", "vanilla", true, true, Map.of())).orElseThrow();
        assertTrue(report.callable(CapabilityId.PLAYER_STATE));
        assertFalse(report.callable(CapabilityId.BLOCK_BREAK));
        assertEquals(MissingReason.NOT_IMPLEMENTED,
                report.missingReason(CapabilityId.BLOCK_BREAK).orElseThrow().reason());
        assertThrows(IllegalArgumentException.class, () -> registry.register(adapter));
    }

    @Test
    void capabilityExecutionVerificationStates() {
        CapabilityExecution verified = new CapabilityExecution("r1", CapabilityId.BLOCK_PLACE, "place",
                OperationState.VERIFIED, true, "block changed", null);
        assertEquals(OperationState.VERIFIED, verified.state());
        assertThrows(IllegalArgumentException.class, () -> new CapabilityExecution("r1",
                CapabilityId.BLOCK_PLACE, "place", OperationState.VERIFIED, false, "no verification", null));
        CapabilityError error = new CapabilityError("NOT_IMPLEMENTED", "missing", false,
                MissingReason.NOT_IMPLEMENTED);
        CapabilityExecution failed = new CapabilityExecution("r2", CapabilityId.CRAFTING, "craft",
                OperationState.FAILED, false, "slot unchanged", error);
        assertNotNull(failed.error());
        assertThrows(IllegalArgumentException.class, () -> new CapabilityExecution("r3",
                CapabilityId.CRAFTING, "craft", OperationState.FAILED, false, "failed", null));
    }

    @Test
    void capabilityReportMergesDegradationsAndMissing() {
        VersionDescriptor descriptor = BuiltinVersionMatrix.target263(null, null);
        assertEquals(SupportLevel.EXPERIMENTAL, descriptor.supportLevel());
        VersionEvidence evidence = new VersionEvidence(EvidenceKind.REAL_CLIENT, "run", "real");
        CapabilityReport report = new CapabilityReport("26.3", descriptor.adapterId(), Map.of(
                CapabilityId.PLAYER_STATE, new CapabilityDeclaration(CapabilityId.PLAYER_STATE,
                        CapabilityAvailability.AVAILABLE, descriptor.adapterId(), "state",
                        List.of(new Degradation(CapabilityId.PLAYER_STATE, "render-skip",
                                "no GPU", "hidden window")), List.of(evidence), null),
                CapabilityId.CRAFTING, new CapabilityDeclaration(CapabilityId.CRAFTING,
                        CapabilityAvailability.UNAVAILABLE, descriptor.adapterId(), "not yet",
                        List.of(), List.of(), new CapabilityError("NOT_IMPLEMENTED", "crafting missing",
                        false, MissingReason.NOT_IMPLEMENTED))));
        assertEquals(1, report.degradations().size());
        assertEquals(1, report.missing().size());
        assertEquals(MissingReason.NOT_IMPLEMENTED, report.missingReason(CapabilityId.CRAFTING).orElseThrow().reason());
        assertEquals(MissingReason.NOT_IMPLEMENTED,
                report.missingReason(CapabilityId.HOTBAR_EQUIP).orElseThrow().reason());
    }
}
