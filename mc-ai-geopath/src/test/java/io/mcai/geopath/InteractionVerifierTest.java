package io.mcai.geopath;

import io.geopath3d.interaction.InteractionStand;
import io.geopath3d.interaction.Verification;
import io.geopath3d.interaction.VerifyMethod;
import io.geopath3d.math.Vector3;
import org.junit.jupiter.api.Test;

import java.util.List;
import java.util.Map;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertTrue;

class InteractionVerifierTest {
    @Test
    void choosesNearestStandWithinReach() {
        InteractionStand near = new InteractionStand(new Vector3(1, 64, 0), 0f, 0f, 2.0, 0.1, 0.1);
        InteractionStand far = new InteractionStand(new Vector3(5, 64, 0), 0f, 0f, 4.4, 0.1, 0.1);
        InteractionStand tooFar = new InteractionStand(new Vector3(9, 64, 0), 0f, 0f, 6.0, 0.1, 0.1);
        assertEquals(near, InteractionVerifier.chooseStand(List.of(far, near, tooFar), 4.5));
        assertNull(InteractionVerifier.chooseStand(List.of(tooFar), 4.5));
        assertNull(InteractionVerifier.chooseStand(List.of(), 4.5));
    }

    @Test
    void verifiesBlockAndScreenAndItemDeltaAndEntity() {
        Verification block = new Verification(new io.geopath3d.api.BlockPos(1, 64, 2), "minecraft:stone", 40,
                VerifyMethod.BLOCK_CHANGED, "", "");
        assertTrue(InteractionVerifier.blockChanged(block, "minecraft:stone"));
        assertFalse(InteractionVerifier.blockChanged(block, "minecraft:air"));

        Verification screen = new Verification(new io.geopath3d.api.BlockPos(1, 64, 2), "", 40,
                VerifyMethod.SCREEN_OPENED, "", "ChestScreen");
        assertTrue(InteractionVerifier.screenOpened(screen, "net.minecraft.client.gui.screens.inventory.ChestScreen"));
        assertFalse(InteractionVerifier.screenOpened(screen, "net.minecraft.client.gui.screens.inventory.InventoryScreen"));

        Verification item = new Verification(new io.geopath3d.api.BlockPos(1, 64, 2), "", 40,
                VerifyMethod.ITEM_DELTA, "minecraft:stone:-1", "");
        assertTrue(InteractionVerifier.itemDelta(item, Map.of("minecraft:stone", -1)));
        assertFalse(InteractionVerifier.itemDelta(item, Map.of("minecraft:stone", 0)));

        Verification entity = new Verification(null, "sheared=true", 40,
                VerifyMethod.ENTITY_INTERACTED, "", "");
        assertTrue(InteractionVerifier.entityInteracted(entity, "sheared=true"));
        assertFalse(InteractionVerifier.entityInteracted(entity, "sheared=false"));
    }
}
