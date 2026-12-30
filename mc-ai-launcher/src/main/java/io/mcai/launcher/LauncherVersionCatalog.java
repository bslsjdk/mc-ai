package io.mcai.launcher;

import io.mcai.version.CapabilityAvailability;
import io.mcai.version.CapabilityDeclaration;
import io.mcai.version.CapabilityDetectionContext;
import io.mcai.version.CapabilityError;
import io.mcai.version.CapabilityId;
import io.mcai.version.CapabilityReport;
import io.mcai.version.Degradation;
import io.mcai.version.EvidenceKind;
import io.mcai.version.MissingReason;
import io.mcai.version.VersionAdapter;
import io.mcai.version.VersionAdapterRegistry;
import io.mcai.version.VersionDescriptor;
import io.mcai.version.VersionEvidence;
import io.mcai.version.BuiltinVersionMatrix;

import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Optional;

/**
 * Launcher-side version support matrix. New versions are added by registering one descriptor +
 * adapter here; core install/launch code only reads descriptors and capabilities.
 */
public final class LauncherVersionCatalog {
    /** Real-client evidence is attached only after the matching CI run has passed. */
    private static final VersionEvidence TARGET_263_EVIDENCE = new VersionEvidence(EvidenceKind.REAL_CLIENT,
            "run 52367346480 / job 161974787848 (launcher world entry)",
            "26.3 vanilla launcher installs and enters singleplayer world under Xvfb + SDL offscreen (Mesa EGL software)");
    private static final VersionEvidence TARGET_263_STATE_EVIDENCE = new VersionEvidence(EvidenceKind.REAL_CLIENT,
            "run 52385359944 / job 162036891705 (agent state probe)",
            "26.3 real client Minecraft.tick hook + bridge agent + GeoPath3D WorldStateSource state probe passed");
    private static final VersionEvidence TARGET_263_PLACE_EVIDENCE = new VersionEvidence(EvidenceKind.REAL_CLIENT,
            "run 52476687818 / job 162341650941 (place/ops/enchant/anvil/survival/fishing probe)",
            "26.3 real client place/ops/crafting/furnace/farm/breed/redstone/survival/fishing/enchant/anvil passed; entity.attack verified by entity probe job 162841249718; P2 opt-in (boat/minecart power/fishbite/villager/mount/grindstone/stonecutter/loom) verified job 163005700984; 1.21.1 opt-in not run; gated defaults remain");
    private static final VersionEvidence TARGET_2641_LAUNCHER_EVIDENCE = new VersionEvidence(EvidenceKind.REAL_CLIENT,
            "run 52476687818 / job 162341650171 (launcher 26.4.1 world entry)",
            "26.4.1 vanilla launcher minimal/full assets install + world join under sdl-offscreen");
    private static final VersionEvidence TARGET_2641_STATE_EVIDENCE = new VersionEvidence(EvidenceKind.REAL_CLIENT,
            "run 52476687818 / job 162341650940 (state probe)",
            "26.4.1 real client Minecraft.tick hook + bridge agent + GeoPath3D WorldStateSource state probe passed");
    private static final VersionEvidence TARGET_2641_PLACE_EVIDENCE = new VersionEvidence(EvidenceKind.REAL_CLIENT,
            "run 52476687818 / job 162341651002 (place/ops/enchant/anvil probe)",
            "26.4.1 real client place/ops/crafting/furnace/farm/breed/redstone/survival/fishing/enchant/anvil passed; entity.attack verified by entity probe job 162841249813; P2 opt-in (boat/minecart power/fishbite/villager/mount/grindstone/stonecutter/loom) verified job 163005700942; 1.21.1 opt-in not run; gated defaults remain");

    private final VersionAdapterRegistry registry = new VersionAdapterRegistry();
    private final List<String> warnings = new ArrayList<>();

    public LauncherVersionCatalog() {
        register(BuiltinVersionMatrix.baseline1211());
        register(BuiltinVersionMatrix.target263(TARGET_263_EVIDENCE, TARGET_263_STATE_EVIDENCE, TARGET_263_PLACE_EVIDENCE));
        register(BuiltinVersionMatrix.target2641(TARGET_2641_LAUNCHER_EVIDENCE,
                TARGET_2641_STATE_EVIDENCE, TARGET_2641_PLACE_EVIDENCE));
    }

    private void register(VersionDescriptor descriptor) {
        registry.register(new DescriptorAdapter(descriptor));
        if (!descriptor.supported()) {
            warnings.add("SUPPORT_WARNING " + descriptor.id() + " is " + descriptor.supportLevel()
                    + ": " + (descriptor.unsupportedReason().isEmpty()
                    ? "real-client evidence is not attached yet" : descriptor.unsupportedReason()));
        }
    }

    public List<String> warnings() {
        return List.copyOf(warnings);
    }

    public Optional<VersionDescriptor> descriptor(String versionId) {
        return registry.descriptor(versionId);
    }

    public CapabilityReport detectCapabilities(VersionDescriptor descriptor, boolean headless,
                                               boolean clientAvailable) {
        return new DescriptorAdapter(descriptor).detectCapabilities(new CapabilityDetectionContext(
                descriptor.id(), descriptor.loader(), clientAvailable, headless, Map.of()));
    }

    public List<VersionDescriptor> descriptors() {
        return registry.descriptors();
    }

    private static final class DescriptorAdapter implements VersionAdapter {
        private final VersionDescriptor descriptor;

        private DescriptorAdapter(VersionDescriptor descriptor) {
            this.descriptor = descriptor;
        }

        @Override public String adapterId() { return descriptor.adapterId(); }

        @Override public VersionDescriptor descriptor() { return descriptor; }

        @Override public CapabilityReport detectCapabilities(CapabilityDetectionContext context) {
            Map<CapabilityId, CapabilityDeclaration> detected = new LinkedHashMap<>();
            for (CapabilityDeclaration declaration : descriptor.capabilities()) {
                List<Degradation> descriptorDegradations = new ArrayList<>(declaration.degradations());
                for (Degradation degradation : descriptor.degradations()) {
                    if (degradation.capability().equals(declaration.capability())) {
                        descriptorDegradations.add(degradation);
                    }
                }
                CapabilityDeclaration current = declaration;
                if (!descriptorDegradations.isEmpty()) {
                    current = new CapabilityDeclaration(declaration.capability(), declaration.availability(),
                            declaration.declaredBy(), declaration.detail(), descriptorDegradations,
                            declaration.evidence(), declaration.error());
                }
                if (!context.clientAvailable() && declaration.availability() == CapabilityAvailability.AVAILABLE) {
                    current = new CapabilityDeclaration(declaration.capability(),
                            CapabilityAvailability.UNAVAILABLE, declaration.declaredBy(),
                            declaration.detail() + " (client not available in this environment)",
                            declaration.degradations(), declaration.evidence(),
                            new CapabilityError("ENVIRONMENT_MISSING", "client is not available",
                                    false, MissingReason.ENVIRONMENT_MISSING));
                }
                if (context.headless() && current.availability() == CapabilityAvailability.AVAILABLE
                        && current.degradations().isEmpty()) {
                    List<Degradation> degradations = new ArrayList<>(current.degradations());
                    degradations.add(new Degradation(current.capability(), "headless-default",
                            "default no-render mode; version-specific render init may be skipped or degraded",
                            "game logic is preserved; visual output is unavailable"));
                    current = new CapabilityDeclaration(current.capability(), current.availability(),
                            current.declaredBy(), current.detail(), degradations, current.evidence(),
                            current.error());
                }
                detected.put(current.capability(), current);
            }
            return new CapabilityReport(descriptor.id(), descriptor.adapterId(), detected);
        }
    }
}
