package io.mcai.version;

import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/** Built-in descriptor matrix for the versions mc-ai currently claims. */
public final class BuiltinVersionMatrix {
    public static final String MODERN_VANILLA_FAMILY = "vanilla-modern-arguments";

    private BuiltinVersionMatrix() {
    }

    /** 1.21.1 regression baseline with existing real-client evidence. */
    public static VersionDescriptor baseline1211() {
        Map<CapabilityId, CapabilityDeclaration> capabilities = new LinkedHashMap<>();
        for (CapabilityId capability : List.of(CapabilityId.PLAYER_STATE, CapabilityId.WORLD_BLOCKS,
                CapabilityId.ENTITIES, CapabilityId.MOVEMENT, CapabilityId.LOOK, CapabilityId.INVENTORY,
                CapabilityId.CONTAINER, CapabilityId.ITEM_USE, CapabilityId.ENTITY_ATTACK,
                CapabilityId.EXECUTION_RESULTS, CapabilityId.CAPABILITY_DISCOVERY,
                CapabilityId.CLIENT_WORLD_JOIN)) {
            capabilities.put(capability, available(capability, "mcai.vanilla.1.21.1",
                    "existing 1.21.1 real-client bridge/geopath probes (PR #120-#127, run 52352301733)"));
        }
        return new VersionDescriptor("1.21.1", "mcai.vanilla.1.21.1", "vanilla-modern-arguments",
                VersionRole.REGRESSION_BASELINE, SupportLevel.SUPPORTED, "vanilla", 21, "17",
                Map.of("argumentsFormat", "arguments", "quickPlaySingleplayer", "true"),
                List.of(new VersionEvidence(EvidenceKind.REAL_CLIENT,
                        "run 52352301733 / job 161923669386 (plus PR #120-#127)",
                        "vanilla launcher + bridge + geopath real-client probes on 1.21.1")),
                List.copyOf(capabilities.values()), List.of(), "");
    }

    /** 26.3 primary target: supported only after real-client CI evidence is attached. */
    public static VersionDescriptor target263(VersionEvidence evidence) {
        Map<CapabilityId, CapabilityDeclaration> capabilities = new LinkedHashMap<>();
        List<VersionEvidence> evidenceList = evidence == null ? List.of() : List.of(evidence);
        for (CapabilityId capability : List.of(CapabilityId.PLAYER_STATE, CapabilityId.WORLD_BLOCKS,
                CapabilityId.ENTITIES, CapabilityId.MOVEMENT, CapabilityId.LOOK, CapabilityId.INVENTORY,
                CapabilityId.CONTAINER, CapabilityId.ITEM_USE, CapabilityId.ENTITY_ATTACK,
                CapabilityId.EXECUTION_RESULTS, CapabilityId.CAPABILITY_DISCOVERY)) {
            // Real-client 26.3 launcher/world entry evidence does not yet verify these gameplay
            // operations; keep them NOT_VERIFIED until matching 26.3 probes pass.
            capabilities.put(capability, new CapabilityDeclaration(capability,
                    CapabilityAvailability.UNAVAILABLE, "mcai.vanilla.26.3",
                    evidence == null ? "26.3 launcher/client support awaiting real-client CI evidence"
                            : "26.3 gameplay capability not yet verified by a real-client probe",
                    List.of(), evidenceList, new CapabilityError("NOT_VERIFIED",
                    "26.3 capability not yet verified by a real-client probe", false,
                    MissingReason.NOT_VERIFIED)));
        }
        capabilities.put(CapabilityId.CLIENT_WORLD_JOIN, new CapabilityDeclaration(
                CapabilityId.CLIENT_WORLD_JOIN,
                evidence == null ? CapabilityAvailability.EXPERIMENTAL : CapabilityAvailability.AVAILABLE,
                "mcai.vanilla.26.3",
                evidence == null ? "26.3 launcher/client support awaiting real-client CI evidence"
                        : "26.3 vanilla launcher installs and enters a singleplayer world under real client CI",
                List.of(new Degradation(CapabilityId.CLIENT_WORLD_JOIN, "sdl-offscreen-software-egl",
                        "Xvfb+GLX lacks the sRGB visual requested by 26.3 renderpearl; SDL offscreen + Mesa EGL software context is used in CI",
                        "window is offscreen/software rendered; client logic and world join stay vanilla")),
                evidenceList,
                evidence == null ? new CapabilityError("NOT_VERIFIED",
                        "26.3 has no real-client CI evidence yet", false, MissingReason.NOT_VERIFIED) : null));
        return new VersionDescriptor("26.3", "mcai.vanilla.26.3", "vanilla-modern-arguments",
                VersionRole.PRIMARY_TARGET, evidence == null ? SupportLevel.EXPERIMENTAL : SupportLevel.SUPPORTED,
                "vanilla", 25, "34",
                Map.of("argumentsFormat", "arguments", "quickPlaySingleplayer", "true"),
                evidenceList, List.copyOf(capabilities.values()),
                List.of(new Degradation(CapabilityId.PLAYER_STATE, "xvfb-mesa-software-gl",
                        "CI has no hardware GPU; real client runs under Xvfb + Mesa llvmpipe",
                        "rendering is software and slow; gameplay/logic remains vanilla")), "");
    }

    public static List<VersionDescriptor> defaults() {
        return List.of(baseline1211(), target263(null));
    }

    private static CapabilityDeclaration available(CapabilityId id, String adapter, String detail) {
        return new CapabilityDeclaration(id, CapabilityAvailability.AVAILABLE, adapter, detail,
                List.of(), List.of(new VersionEvidence(EvidenceKind.REAL_CLIENT,
                "run 52352301733 / job 161923669386", "existing real-client 1.21.1 evidence")), null);
    }
}
