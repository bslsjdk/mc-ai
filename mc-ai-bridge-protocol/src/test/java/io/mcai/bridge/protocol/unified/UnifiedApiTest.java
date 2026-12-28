package io.mcai.bridge.protocol.unified;

import com.google.gson.JsonObject;
import org.junit.jupiter.api.Test;

import java.util.List;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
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
}
