package io.mcai.version;

import java.util.ArrayList;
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
                CapabilityId.CLIENT_WORLD_JOIN, CapabilityId.FISHING_BITE, CapabilityId.VEHICLE_MOUNT,
                CapabilityId.GRINDSTONE, CapabilityId.STONECUTTER, CapabilityId.LOOM,
                CapabilityId.SMITHING, CapabilityId.CARTOGRAPHY, CapabilityId.BEACON,
                CapabilityId.BREWING, CapabilityId.POTION_EFFECT, CapabilityId.CROSSBOW,
                CapabilityId.TRIDENT, CapabilityId.ELYTRA, CapabilityId.BED,
                CapabilityId.VILLAGER_TRADES, CapabilityId.TRADE_SELECT)) {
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

    /** 26.3 primary target: SUPPORTED only when launcher + agent state probe evidence are attached. */
    public static VersionDescriptor target263(VersionEvidence launcherEvidence,
                                              VersionEvidence stateEvidence) {
        return target263(launcherEvidence, stateEvidence, null);
    }

    /** 26.3 primary target: place/ops evidence verifies the gameplay capability subset; boat/enchant/anvil remain unverified. */
    public static VersionDescriptor target263(VersionEvidence launcherEvidence,
                                              VersionEvidence stateEvidence,
                                              VersionEvidence placeEvidence) {
        Map<CapabilityId, CapabilityDeclaration> capabilities = new LinkedHashMap<>();
        List<VersionEvidence> evidenceList = new ArrayList<>();
        if (launcherEvidence != null) evidenceList.add(launcherEvidence);
        if (stateEvidence != null) evidenceList.add(stateEvidence);
        if (placeEvidence != null) evidenceList.add(placeEvidence);
        boolean stateVerified = stateEvidence != null;
        boolean placeVerified = placeEvidence != null;
        boolean supported = launcherEvidence != null && stateEvidence != null;
        List<CapabilityId> stateCaps = List.of(CapabilityId.PLAYER_STATE, CapabilityId.WORLD_BLOCKS);
        List<CapabilityId> placeCaps = List.of(CapabilityId.WORLD_BLOCKS, CapabilityId.ENTITIES,
                CapabilityId.MOVEMENT, CapabilityId.LOOK, CapabilityId.INVENTORY,
                CapabilityId.HOTBAR_EQUIP, CapabilityId.INVENTORY_MOVE, CapabilityId.INVENTORY_EQUIP,
                CapabilityId.BLOCK_BREAK, CapabilityId.BLOCK_PLACE, CapabilityId.ITEM_USE,
                CapabilityId.ITEM_DROP, CapabilityId.ITEM_PICKUP, CapabilityId.CONTAINER,
                CapabilityId.CRAFTING, CapabilityId.ENTITY_INTERACT, CapabilityId.EXECUTION_RESULTS,
                CapabilityId.CAPABILITY_DISCOVERY, CapabilityId.PLAYER_STATE, CapabilityId.PLAYER_SURVIVAL,
                CapabilityId.FISHING, CapabilityId.ENCHANTING, CapabilityId.ANVIL,
                CapabilityId.BOW, CapabilityId.GOLDEN_APPLE, CapabilityId.PLAYER_EXPERIENCE,
                CapabilityId.PLAYER_RESPAWN, CapabilityId.SHIELD, CapabilityId.GAME_MODE,
                CapabilityId.ENTITY_ATTACK, CapabilityId.FISHING_BITE, CapabilityId.VEHICLE_MOUNT,
                CapabilityId.GRINDSTONE, CapabilityId.STONECUTTER, CapabilityId.LOOM,
                CapabilityId.VILLAGER_TRADES, CapabilityId.TRADE_SELECT, CapabilityId.SMITHING,
                CapabilityId.CARTOGRAPHY, CapabilityId.BEACON, CapabilityId.BREWING,
                CapabilityId.POTION_EFFECT, CapabilityId.CROSSBOW, CapabilityId.TRIDENT,
                CapabilityId.ELYTRA, CapabilityId.BED);
        for (CapabilityId capability : List.of(CapabilityId.PLAYER_STATE, CapabilityId.WORLD_BLOCKS,
                CapabilityId.ENTITIES, CapabilityId.CAPABILITY_DISCOVERY, CapabilityId.EXECUTION_RESULTS,
                CapabilityId.MOVEMENT, CapabilityId.LOOK, CapabilityId.INVENTORY,
                CapabilityId.HOTBAR_EQUIP, CapabilityId.INVENTORY_MOVE, CapabilityId.INVENTORY_EQUIP,
                CapabilityId.BLOCK_BREAK, CapabilityId.BLOCK_PLACE, CapabilityId.ITEM_USE,
                CapabilityId.ITEM_DROP, CapabilityId.ITEM_PICKUP, CapabilityId.CONTAINER,
                CapabilityId.CRAFTING, CapabilityId.ENTITY_INTERACT, CapabilityId.ENTITY_ATTACK,
                CapabilityId.PLAYER_SURVIVAL, CapabilityId.FISHING, CapabilityId.ENCHANTING,
                CapabilityId.ANVIL, CapabilityId.BOW, CapabilityId.GOLDEN_APPLE,
                CapabilityId.PLAYER_EXPERIENCE, CapabilityId.PLAYER_RESPAWN, CapabilityId.SHIELD,
                CapabilityId.GAME_MODE, CapabilityId.FISHING_BITE, CapabilityId.VEHICLE_MOUNT,
                CapabilityId.GRINDSTONE, CapabilityId.STONECUTTER, CapabilityId.LOOM,
                CapabilityId.VILLAGER_TRADES, CapabilityId.TRADE_SELECT, CapabilityId.SMITHING,
                CapabilityId.CARTOGRAPHY, CapabilityId.BEACON, CapabilityId.BREWING,
                CapabilityId.POTION_EFFECT, CapabilityId.CROSSBOW, CapabilityId.TRIDENT,
                CapabilityId.ELYTRA, CapabilityId.BED)) {
            boolean verified = (stateVerified && stateCaps.contains(capability))
                    || (placeVerified && placeCaps.contains(capability));
            if (verified) {
                capabilities.put(capability, new CapabilityDeclaration(capability,
                        CapabilityAvailability.AVAILABLE, "mcai.vanilla.26.3",
                        "26.3 real-client agent state probe verified " + capability.id(),
                        List.of(), evidenceList, null));
            } else {
                capabilities.put(capability, new CapabilityDeclaration(capability,
                        CapabilityAvailability.UNAVAILABLE, "mcai.vanilla.26.3",
                        "26.3 capability not yet verified by a real-client probe",
                        List.of(), evidenceList, new CapabilityError("NOT_VERIFIED",
                        "26.3 capability not yet verified by a real-client probe", false,
                        MissingReason.NOT_VERIFIED)));
            }
        }
        capabilities.put(CapabilityId.CLIENT_WORLD_JOIN, new CapabilityDeclaration(
                CapabilityId.CLIENT_WORLD_JOIN,
                launcherEvidence == null ? CapabilityAvailability.EXPERIMENTAL : CapabilityAvailability.AVAILABLE,
                "mcai.vanilla.26.3",
                launcherEvidence == null ? "26.3 launcher/client support awaiting real-client CI evidence"
                        : "26.3 vanilla launcher installs and enters a singleplayer world under real client CI",
                List.of(new Degradation(CapabilityId.CLIENT_WORLD_JOIN, "sdl-offscreen-software-egl",
                        "Xvfb+GLX lacks the sRGB visual requested by 26.3 renderpearl; SDL offscreen + Mesa EGL software context is used in CI",
                        "window is offscreen/software rendered; client logic and world join stay vanilla")),
                evidenceList,
                launcherEvidence == null ? new CapabilityError("NOT_VERIFIED",
                        "26.3 has no real-client CI evidence yet", false, MissingReason.NOT_VERIFIED) : null));
        return new VersionDescriptor("26.3", "mcai.vanilla.26.3", "vanilla-modern-arguments",
                VersionRole.PRIMARY_TARGET, supported ? SupportLevel.SUPPORTED : SupportLevel.EXPERIMENTAL,
                "vanilla", 25, "34",
                Map.of("argumentsFormat", "arguments", "quickPlaySingleplayer", "true"),
                evidenceList, List.copyOf(capabilities.values()),
                List.of(new Degradation(CapabilityId.CLIENT_WORLD_JOIN, "sdl-offscreen-software-egl",
                        "CI has no hardware GPU and 26.3 renderpearl GLX sRGB visual fails under Xvfb/Mesa; SDL offscreen EGL is used",
                        "software rendering; gameplay/logic remains vanilla")), "");
    }

    /** 26.4.1 next release (EXPERIMENTAL role; evidence-gated capabilities mirror 26.3). */
    public static VersionDescriptor target2641(VersionEvidence launcherEvidence,
                                              VersionEvidence stateEvidence,
                                              VersionEvidence placeEvidence) {
        Map<CapabilityId, CapabilityDeclaration> capabilities = new LinkedHashMap<>();
        List<VersionEvidence> evidenceList = new ArrayList<>();
        if (launcherEvidence != null) evidenceList.add(launcherEvidence);
        if (stateEvidence != null) evidenceList.add(stateEvidence);
        if (placeEvidence != null) evidenceList.add(placeEvidence);
        boolean observed = launcherEvidence != null || stateEvidence != null || placeEvidence != null;
        List<CapabilityId> stateCaps = List.of(CapabilityId.PLAYER_STATE, CapabilityId.WORLD_BLOCKS);
        List<CapabilityId> placeCaps = List.of(CapabilityId.WORLD_BLOCKS, CapabilityId.ENTITIES,
                CapabilityId.MOVEMENT, CapabilityId.LOOK, CapabilityId.INVENTORY,
                CapabilityId.HOTBAR_EQUIP, CapabilityId.INVENTORY_MOVE, CapabilityId.INVENTORY_EQUIP,
                CapabilityId.BLOCK_BREAK, CapabilityId.BLOCK_PLACE, CapabilityId.ITEM_USE,
                CapabilityId.ITEM_DROP, CapabilityId.ITEM_PICKUP, CapabilityId.CONTAINER,
                CapabilityId.CRAFTING, CapabilityId.ENTITY_INTERACT, CapabilityId.EXECUTION_RESULTS,
                CapabilityId.CAPABILITY_DISCOVERY, CapabilityId.PLAYER_STATE, CapabilityId.PLAYER_SURVIVAL,
                CapabilityId.FISHING, CapabilityId.ENCHANTING, CapabilityId.ANVIL,
                CapabilityId.BOW, CapabilityId.GOLDEN_APPLE, CapabilityId.PLAYER_EXPERIENCE,
                CapabilityId.PLAYER_RESPAWN, CapabilityId.SHIELD, CapabilityId.GAME_MODE,
                CapabilityId.ENTITY_ATTACK, CapabilityId.FISHING_BITE, CapabilityId.VEHICLE_MOUNT,
                CapabilityId.GRINDSTONE, CapabilityId.STONECUTTER, CapabilityId.LOOM,
                CapabilityId.VILLAGER_TRADES, CapabilityId.TRADE_SELECT, CapabilityId.SMITHING,
                CapabilityId.CARTOGRAPHY, CapabilityId.BEACON, CapabilityId.BREWING,
                CapabilityId.POTION_EFFECT, CapabilityId.CROSSBOW, CapabilityId.TRIDENT,
                CapabilityId.ELYTRA, CapabilityId.BED);
        for (CapabilityId capability : List.of(CapabilityId.PLAYER_STATE, CapabilityId.WORLD_BLOCKS,
                CapabilityId.ENTITIES, CapabilityId.CAPABILITY_DISCOVERY, CapabilityId.EXECUTION_RESULTS,
                CapabilityId.MOVEMENT, CapabilityId.LOOK, CapabilityId.INVENTORY,
                CapabilityId.HOTBAR_EQUIP, CapabilityId.INVENTORY_MOVE, CapabilityId.INVENTORY_EQUIP,
                CapabilityId.BLOCK_BREAK, CapabilityId.BLOCK_PLACE, CapabilityId.ITEM_USE,
                CapabilityId.ITEM_DROP, CapabilityId.ITEM_PICKUP, CapabilityId.CONTAINER,
                CapabilityId.CRAFTING, CapabilityId.ENTITY_INTERACT, CapabilityId.ENTITY_ATTACK,
                CapabilityId.PLAYER_SURVIVAL, CapabilityId.FISHING, CapabilityId.ENCHANTING,
                CapabilityId.ANVIL, CapabilityId.BOW, CapabilityId.GOLDEN_APPLE,
                CapabilityId.PLAYER_EXPERIENCE, CapabilityId.PLAYER_RESPAWN, CapabilityId.SHIELD,
                CapabilityId.GAME_MODE, CapabilityId.FISHING_BITE, CapabilityId.VEHICLE_MOUNT,
                CapabilityId.GRINDSTONE, CapabilityId.STONECUTTER, CapabilityId.LOOM,
                CapabilityId.VILLAGER_TRADES, CapabilityId.TRADE_SELECT, CapabilityId.SMITHING,
                CapabilityId.CARTOGRAPHY, CapabilityId.BEACON, CapabilityId.BREWING,
                CapabilityId.POTION_EFFECT, CapabilityId.CROSSBOW, CapabilityId.TRIDENT,
                CapabilityId.ELYTRA, CapabilityId.BED)) {
            boolean verified = (stateEvidence != null && stateCaps.contains(capability))
                    || (placeEvidence != null && placeCaps.contains(capability));
            if (verified) {
                capabilities.put(capability, new CapabilityDeclaration(capability,
                        CapabilityAvailability.AVAILABLE, "mcai.vanilla.26.4.1",
                        "26.4.1 real-client probe verified " + capability.id(),
                        List.of(), evidenceList, null));
            } else {
                capabilities.put(capability, new CapabilityDeclaration(capability,
                        CapabilityAvailability.UNAVAILABLE, "mcai.vanilla.26.4.1",
                        "26.4.1 capability awaiting real-client CI evidence",
                        List.of(), evidenceList, new CapabilityError("NOT_VERIFIED",
                        "26.4.1 capability awaiting real-client CI evidence", false,
                        MissingReason.NOT_VERIFIED)));
            }
        }
        capabilities.put(CapabilityId.CLIENT_WORLD_JOIN, new CapabilityDeclaration(
                CapabilityId.CLIENT_WORLD_JOIN,
                observed && launcherEvidence != null ? CapabilityAvailability.AVAILABLE
                        : CapabilityAvailability.EXPERIMENTAL,
                "mcai.vanilla.26.4.1",
                launcherEvidence == null ? "26.4.1 launcher/client support awaiting real-client CI evidence"
                        : "26.4.1 vanilla launcher installs and enters a singleplayer world under real client CI",
                List.of(new Degradation(CapabilityId.CLIENT_WORLD_JOIN, "sdl-offscreen-software-egl",
                        "CI has no hardware GPU; SDL offscreen + Mesa EGL software context is used for renderpearl",
                        "window is offscreen/software rendered; client logic and world join stay vanilla")),
                evidenceList,
                launcherEvidence == null ? new CapabilityError("NOT_VERIFIED",
                        "26.4.1 has no real-client CI evidence yet", false, MissingReason.NOT_VERIFIED) : null));
        return new VersionDescriptor("26.4.1", "mcai.vanilla.26.4.1", "vanilla-modern-arguments",
                VersionRole.EXPERIMENTAL, launcherEvidence != null && stateEvidence != null
                        ? SupportLevel.SUPPORTED : SupportLevel.EXPERIMENTAL,
                "vanilla", 25, "36",
                Map.of("argumentsFormat", "arguments", "quickPlaySingleplayer", "true"),
                evidenceList, List.copyOf(capabilities.values()),
                List.of(new Degradation(CapabilityId.CLIENT_WORLD_JOIN, "sdl-offscreen-software-egl",
                        "CI has no hardware GPU; renderpearl GLX sRGB visual fails under Xvfb/Mesa; SDL offscreen EGL is used",
                        "software rendering; gameplay/logic remains vanilla")), "");
    }

    public static List<VersionDescriptor> defaults() {
        return List.of(baseline1211(), target263(null, null), target2641(null, null, null));
    }

    private static CapabilityDeclaration available(CapabilityId id, String adapter, String detail) {
        return new CapabilityDeclaration(id, CapabilityAvailability.AVAILABLE, adapter, detail,
                List.of(), List.of(new VersionEvidence(EvidenceKind.REAL_CLIENT,
                "run 52352301733 / job 161923669386", "existing real-client 1.21.1 evidence")), null);
    }
}
