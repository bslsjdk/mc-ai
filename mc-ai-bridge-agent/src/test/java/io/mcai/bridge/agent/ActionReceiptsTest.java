package io.mcai.bridge.agent;

import com.google.gson.JsonObject;
import org.junit.jupiter.api.Test;

import static org.junit.jupiter.api.Assertions.*;

class ActionReceiptsTest {
    @Test
    void buildsTerminalResultWithReasonAndDelta() {
        JsonObject delta = new JsonObject();
        delta.addProperty("pos", "1,2,3");
        JsonObject r = ActionReceipts.result("req-1", "action_break", "REJECTED", -5,
                "target is air", "TARGET_AIR", delta);
        assertEquals("action_result", r.get("type").getAsString());
        assertEquals("req-1", r.get("requestId").getAsString());
        assertEquals("action_break", r.get("action").getAsString());
        assertEquals("REJECTED", r.get("status").getAsString());
        assertEquals(0, r.get("ticks").getAsInt());
        assertEquals("target is air", r.get("reason").getAsString());
        assertEquals("TARGET_AIR", r.get("errorCode").getAsString());
        assertEquals("1,2,3", r.getAsJsonObject("stateDelta").get("pos").getAsString());
        assertTrue(ActionReceipts.terminalStatus("REJECTED"));
        assertTrue(ActionReceipts.terminalStatus("CANCELLED"));
        assertFalse(ActionReceipts.terminalStatus("STARTED"));
    }

    @Test
    void emptyFieldsAreOmittedAndDeltaDefaultsEmpty() {
        JsonObject r = ActionReceipts.result("req-2", "action_interact", "FAILED", 3,
                "", "", null);
        assertFalse(r.has("reason"));
        assertFalse(r.has("errorCode"));
        assertTrue(r.getAsJsonObject("stateDelta").isEmpty());
        assertEquals(3, r.get("ticks").getAsInt());
        assertTrue(ActionReceipts.terminalStatus("FAILED"));
        assertTrue(ActionReceipts.terminalStatus("COMPLETED"));
    }

    @Test
    void selectSlotFailureReceiptCarriesTerminalError() {
        JsonObject r = ActionReceipts.result("req-slot", "select_slot", "FAILED", 0,
                "boom", "INTERNAL_ERROR", null);
        assertEquals("FAILED", r.get("status").getAsString());
        assertEquals("select_slot", r.get("action").getAsString());
        assertEquals("INTERNAL_ERROR", r.get("errorCode").getAsString());
        assertTrue(ActionReceipts.terminalStatus(r.get("status").getAsString()));
    }

    @Test
    void canonicalActionAndCancellableClassification() {
        assertEquals("action_break", ActionReceipts.canonicalAction("block.break"));
        assertEquals("action_break", ActionReceipts.canonicalAction("action_break"));
        assertEquals("action_use_hold", ActionReceipts.canonicalAction("item.use_hold"));
        assertEquals("action_use_hold", ActionReceipts.canonicalAction("action_use_hold"));
        assertTrue(ActionReceipts.cancellableAction("block.break"));
        assertTrue(ActionReceipts.cancellableAction("action_use_hold"));
        assertFalse(ActionReceipts.cancellableAction("action_use"));
        assertFalse(ActionReceipts.cancellableAction("action_interact"));
        assertFalse(ActionReceipts.cancellableAction(""));
    }
}
