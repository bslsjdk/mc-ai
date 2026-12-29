package io.mcai.bridge.protocol.unified;

import com.google.gson.JsonArray;
import com.google.gson.JsonObject;
import org.junit.jupiter.api.Test;

import java.util.List;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

class UnifiedApiTest {
    @Test
    void operationRequestRoundTrips() {
        JsonObject args = new JsonObject();
        args.addProperty("x", 1);
        args.addProperty("y", 2);
        args.addProperty("z", 3);
        OperationRequest request = new OperationRequest("req-1", UnifiedOperations.BLOCK_BREAK, args, 120);
        JsonObject json = request.toJson();
        assertEquals("operation_request", json.get("type").getAsString());
        OperationRequest parsed = OperationRequest.from(json);
        assertEquals(request, parsed);
        assertEquals(3, parsed.arguments().get("z").getAsInt());
    }

    @Test
    void operationResultRequiresRealVerification() {
        JsonObject observation = new JsonObject();
        observation.addProperty("blockChanged", true);
        OperationResult verified = new OperationResult("req-1", UnifiedOperations.BLOCK_BREAK,
                ExecutionState.VERIFIED, true, "block changed", null, observation, 42);
        OperationResult parsed = OperationResult.from(verified.toJson());
        assertEquals(ExecutionState.VERIFIED, parsed.state());
        assertTrue(parsed.verified());
        assertEquals(42, parsed.tick());
        assertThrows(IllegalArgumentException.class, () -> new OperationResult("req", "block.break",
                ExecutionState.VERIFIED, false, "claimed", null, new JsonObject(), 1));
        ApiError error = new ApiError("NOT_IMPLEMENTED", "missing", false, ErrorReason.NOT_IMPLEMENTED);
        assertThrows(IllegalArgumentException.class, () -> new OperationResult("req", "block.break",
                ExecutionState.FAILED, false, "failed", null, new JsonObject(), 1));
        OperationResult failed = new OperationResult("req", "block.break", ExecutionState.FAILED, false,
                "failed", error, new JsonObject(), 1);
        assertEquals(ErrorReason.NOT_IMPLEMENTED, OperationResult.from(failed.toJson()).error().reason());
        OperationResult unsupported = new OperationResult("req", "crafting", ExecutionState.UNSUPPORTED, false,
                "missing", error, new JsonObject(), 1);
        assertFalse(unsupported.verified());
    }

    @Test
    void actionResultRoundTripsAndValidatesEvidence() {
        JsonObject delta = new JsonObject();
        delta.addProperty("beforeBlockId", "stone");
        delta.addProperty("afterBlockId", "air");
        ActionResult completed = new ActionResult("a-1", UnifiedOperations.ACTION_BREAK,
                ActionStatus.COMPLETED, 7, "block changed", "", delta);
        JsonObject json = completed.toJson();
        assertEquals("action_result", json.get("type").getAsString());
        ActionResult parsed = ActionResult.from(json);
        assertEquals(ActionStatus.COMPLETED, parsed.status());
        assertEquals(7, parsed.ticks());
        assertEquals("air", parsed.stateDelta().get("afterBlockId").getAsString());
        assertThrows(IllegalArgumentException.class, () -> new ActionResult("a-1", "action_break",
                ActionStatus.FAILED, 3, "timeout", "", new JsonObject()));
        assertThrows(IllegalArgumentException.class, () -> new ActionResult("a-1", "action_break",
                ActionStatus.REJECTED, 0, "unsupported", "", new JsonObject()));
        assertThrows(IllegalArgumentException.class, () -> new ActionResult("a-1", "action_break",
                ActionStatus.COMPLETED, 1, "", "", new JsonObject()));
        ActionResult rejected = new ActionResult("a-2", UnifiedOperations.CLICK_CONTAINER_SLOT,
                ActionStatus.REJECTED, 0, "missing capability", "UNSUPPORTED", new JsonObject());
        assertEquals("UNSUPPORTED", ActionResult.from(rejected.toJson()).errorCode());
    }

    @Test
    void capabilitySnapshotRoundTripsMissingReasons() {
        ApiError missing = new ApiError("NOT_IMPLEMENTED", "crafting not implemented", false,
                ErrorReason.NOT_IMPLEMENTED);
        CapabilitySnapshot snapshot = new CapabilitySnapshot("26.3", "mcai.vanilla.26.3", "vanilla", List.of(
                new CapabilityInfo(UnifiedOperations.PLAYER_STATE, "AVAILABLE", "real client state", List.of(), null),
                new CapabilityInfo(UnifiedOperations.CRAFTING, "UNAVAILABLE", "not yet", List.of(), missing)));
        CapabilitySnapshot parsed = CapabilitySnapshot.from(snapshot.toJson());
        assertEquals(2, parsed.capabilities().size());
        assertEquals(ErrorReason.NOT_IMPLEMENTED, parsed.capabilities().get(1).error().reason());
        assertThrows(IllegalArgumentException.class, () -> new CapabilityInfo(UnifiedOperations.CRAFTING,
                "UNAVAILABLE", "no reason", List.of(), null));
    }
    @Test
    void optionalExperienceAndSlotComponentsAreAdditive() {
        JsonObject state = new JsonObject();
        state.addProperty("experienceLevel", 5);
        state.addProperty("experienceProgress", 0.5f);
        state.addProperty("totalExperience", 123);
        state.addProperty("foodLevel", 18);
        PlayerExperience experience = PlayerExperience.from(state);
        assertEquals(5, experience.experienceLevel());
        assertEquals(0.5f, experience.experienceProgress());
        assertEquals(123, experience.totalExperience());
        assertEquals(18, experience.foodLevel());
        assertNull(PlayerExperience.from(new JsonObject()));
        JsonObject components = new JsonObject();
        JsonObject enchants = new JsonObject();
        enchants.addProperty("sharpness", 3);
        components.add("enchantments", enchants);
        components.addProperty("damage", 12);
        components.addProperty("maxDamage", 1561);
        components.addProperty("customName", "Blade");
        SlotComponents parsed = SlotComponents.from(components);
        assertEquals(3, parsed.enchantments().get("sharpness"));
        assertEquals(12, parsed.damage());
        assertEquals("Blade", parsed.customName());
        JsonObject slot = new JsonObject();
        slot.add("components", components);
        assertEquals("Blade", SlotComponents.fromSlot(slot).customName());
        assertNull(SlotComponents.fromSlot(new JsonObject()));
    }

    @Test
    void optionalVitalsEnchantOptionsAndPlannedCommands() {
        JsonObject state = new JsonObject();
        state.addProperty("health", 14.5f);
        state.addProperty("maxHealth", 20.0f);
        state.addProperty("foodLevel", 17);
        state.addProperty("saturation", 2.5f);
        state.addProperty("airSupply", 250);
        JsonArray effects = new JsonArray();
        JsonObject effect = new JsonObject();
        effect.addProperty("effect", "speed");
        effect.addProperty("amplifier", 1);
        effect.addProperty("duration", 200);
        effects.add(effect);
        state.add("effects", effects);
        PlayerVitals vitals = PlayerVitals.from(state);
        assertEquals(14.5f, vitals.health());
        assertEquals(17, vitals.foodLevel());
        assertEquals(1, vitals.effects().size());
        assertEquals("speed", vitals.effects().get(0).effect());
        assertNull(PlayerVitals.from(new JsonObject()));

        JsonObject snapshot = new JsonObject();
        JsonArray options = new JsonArray();
        JsonObject option = new JsonObject();
        option.addProperty("slot", 0);
        option.addProperty("levelCost", 5);
        option.addProperty("enchantmentId", "sharpness");
        option.addProperty("level", 2);
        options.add(option);
        snapshot.add("enchantOptions", options);
        var parsed = EnchantOption.listFrom(snapshot);
        assertEquals(1, parsed.size());
        assertEquals(5, parsed.get(0).levelCost());
        assertEquals("sharpness", parsed.get(0).enchantmentId());
        assertTrue(UnifiedOperations.CLICK_MENU_BUTTON.equals("click_menu_button"));
        assertTrue(UnifiedOperations.ANVIL_RENAME.equals("anvil_rename"));
    }

}
