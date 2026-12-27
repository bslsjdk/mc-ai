package io.mcai.geopath;

import io.geopath3d.interaction.InteractionStand;
import io.geopath3d.interaction.Verification;
import io.geopath3d.interaction.VerifyMethod;

import java.util.List;
import java.util.Map;

/**
 * Pure helpers for executing an {@code InteractionPlanner} result: pick the best stand and check
 * real game feedback against the structured {@link Verification}. Sending the operation is never
 * success; only a verified feedback value is.
 */
public final class InteractionVerifier {
    private InteractionVerifier() {
    }

    /** Stand with the smallest eye distance (ties keep planner order); null when none qualifies. */
    public static InteractionStand chooseStand(List<InteractionStand> stands, double maxEyeDistance) {
        if (stands == null || stands.isEmpty()) return null;
        InteractionStand best = null;
        for (InteractionStand stand : stands) {
            if (stand == null) continue;
            if (stand.eyeDistance() > maxEyeDistance) continue;
            if (best == null || stand.eyeDistance() < best.eyeDistance()) best = stand;
        }
        return best;
    }

    /** BLOCK_CHANGED: actual descriptor (e.g. "minecraft:stone") equals the expected one. */
    public static boolean blockChanged(Verification verification, String actualDescriptor) {
        return verification.verifyMethod() == VerifyMethod.BLOCK_CHANGED
                && actualDescriptor != null
                && !verification.expectedState().isEmpty()
                && verification.expectedState().equals(actualDescriptor);
    }

    /**
     * ITEM_DELTA: expected is "itemId:delta" (e.g. "minecraft:stone:-1"); actual is the inventory
     * diff computed from two inventory_snapshot readings.
     */
    public static boolean itemDelta(Verification verification, Map<String, Integer> diff) {
        if (verification.verifyMethod() != VerifyMethod.ITEM_DELTA || diff == null) return false;
        String spec = verification.expectedItemDelta();
        int sep = spec.lastIndexOf(':');
        if (sep <= 0 || sep == spec.length() - 1) return false;
        String item = spec.substring(0, sep);
        int expected;
        try {
            expected = Integer.parseInt(spec.substring(sep + 1).trim());
        } catch (NumberFormatException e) {
            return false;
        }
        Integer actual = diff.get(item);
        return actual != null && actual == expected;
    }

    /** SCREEN_OPENED: screen class equals expected, or its simple name ends with it. */
    public static boolean screenOpened(Verification verification, String screenClass) {
        if (verification.verifyMethod() != VerifyMethod.SCREEN_OPENED || screenClass == null) return false;
        String expected = verification.expectedScreen();
        if (expected.isEmpty()) return false;
        if (expected.equals(screenClass)) return true;
        String simple = screenClass.substring(screenClass.lastIndexOf('.') + 1);
        return simple.equals(expected) || screenClass.endsWith("." + expected);
    }

    /** ENTITY_INTERACTED: actual entity state descriptor equals expected. */
    public static boolean entityInteracted(Verification verification, String actualDescriptor) {
        return verification.verifyMethod() == VerifyMethod.ENTITY_INTERACTED
                && actualDescriptor != null
                && !verification.expectedState().isEmpty()
                && verification.expectedState().equals(actualDescriptor);
    }
}
