package io.mcai.task;

import com.google.gson.JsonArray;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import org.junit.jupiter.api.Test;

import java.util.ArrayList;
import java.util.List;

import static org.junit.jupiter.api.Assertions.*;

class ActionRuntimeTest {
    private final List<JsonObject> sent = new ArrayList<>();
    private final ActionRuntime rt = new ActionRuntime(sent::add);

    private static JsonObject js(String s) { return JsonParser.parseString(s).getAsJsonObject(); }
    private static JsonObject params(String s) { return js(s); }
    private JsonObject last(String type) {
        for (int i = sent.size() - 1; i >= 0; i--) if (type.equals(sent.get(i).get("type").getAsString())) return sent.get(i);
        return null;
    }
    private void result(String requestId, String status, String error) {
        JsonObject m = new JsonObject();
        m.addProperty("type", "action_result"); m.addProperty("requestId", requestId);
        m.addProperty("status", status); if (error != null) m.addProperty("errorCode", error);
        rt.onMessage(m, System.currentTimeMillis());
    }

    @Test
    void selectSlotVerifiedAndMismatch() {
        ActionRuntime.Action a = rt.start("t1", 0, "select_slot", params("{\"slot\":2}"), 1000, 0);
        JsonObject cmd = last("select_slot");
        assertNotNull(cmd); assertEquals("task-t1-a-1", cmd.get("requestId").getAsString());
        result(cmd.get("requestId").getAsString(), "COMPLETED", null);
        JsonObject inv = new JsonObject();
        inv.addProperty("type", "inventory_snapshot");
        inv.addProperty("requestId", last("request_inventory").get("requestId").getAsString());
        inv.addProperty("selectedSlot", 2);
        inv.add("slots", new JsonArray());
        rt.onMessage(inv, 1);
        assertTrue(a.terminal());
        assertEquals(ActionRuntime.State.COMPLETED, a.state);
        assertEquals("VERIFIED", a.verificationState);
    }

    @Test
    void breakMismatchAndBlockDeltaShapeMapping() {
        ActionRuntime.Action a = rt.start("t1", 0, "break_block", params("{\"position\":{\"x\":0,\"y\":0,\"z\":0},\"face\":\"UP\"}"), 1000, 0);
        String rid = last("action_break").get("requestId").getAsString();
        result(rid, "COMPLETED", null);
        JsonObject req = last("request_blocks");
        JsonObject shape = new JsonObject();
        shape.addProperty("type", "shape_entry"); shape.addProperty("stateId", 7); shape.addProperty("blockId", "minecraft:stone");
        rt.onMessage(shape, 1);
        JsonObject snap = new JsonObject();
        snap.addProperty("type", "blocks_snapshot"); snap.addProperty("requestId", req.get("requestId").getAsString());
        snap.addProperty("minX", -1); snap.addProperty("minY", -1); snap.addProperty("minZ", -1);
        snap.addProperty("sizeX", 3); snap.addProperty("sizeY", 3); snap.addProperty("sizeZ", 3);
        JsonArray states = new JsonArray(); for (int i = 0; i < 27; i++) states.add(0);
        states.set(13, new com.google.gson.JsonPrimitive(7));
        snap.add("states", states);
        rt.onMessage(snap, 2);
        assertTrue(a.terminal());
        assertEquals(ActionRuntime.State.FAILED, a.state);
        assertEquals("MISMATCH", a.verificationState);
        assertEquals("ACTION_MISMATCH", a.errorCode);
    }

    @Test
    void useItemPreAndPostInventoryVerifiedAndUnverified() {
        ActionRuntime.Action a = rt.start("t1", 0, "use_item", params("{\"item\":\"minecraft:bread\",\"hand\":\"main\",\"holdTicks\":1}"), 1000, 0);
        JsonObject pre = last("request_inventory");
        JsonObject before = new JsonObject();
        before.addProperty("type", "inventory_snapshot"); before.addProperty("requestId", pre.get("requestId").getAsString());
        before.addProperty("selectedSlot", 0);
        JsonArray bs = new JsonArray(); JsonObject slot = new JsonObject();
        slot.addProperty("slot", 0); slot.addProperty("itemId", "minecraft:bread"); slot.addProperty("count", 2); bs.add(slot);
        before.add("slots", bs);
        rt.onMessage(before, 1);
        JsonObject cmd = last("action_use");
        assertNotNull(cmd);
        result(cmd.get("requestId").getAsString(), "COMPLETED", null);
        JsonObject pst = new JsonObject(); pst.addProperty("type", "player_state");
        for (int i = 0; i < 3; i++) rt.onMessage(pst, 2 + i);
        JsonObject post = last("request_inventory");
        JsonObject after = new JsonObject();
        after.addProperty("type", "inventory_snapshot"); after.addProperty("requestId", post.get("requestId").getAsString());
        after.addProperty("selectedSlot", 0);
        JsonArray as = new JsonArray(); JsonObject slot2 = new JsonObject();
        slot2.addProperty("slot", 0); slot2.addProperty("itemId", "minecraft:bread"); slot2.addProperty("count", 1); as.add(slot2);
        after.add("slots", as);
        rt.onMessage(after, 2);
        assertEquals(ActionRuntime.State.COMPLETED, a.state);
        assertEquals("VERIFIED", a.verificationState);
        // unchanged inventory -> UNVERIFIED failure unless allowUnverified
        ActionRuntime rt2 = new ActionRuntime(sent::add);
        ActionRuntime.Action b = rt2.start("t2", 0, "use_item", params("{\"item\":\"minecraft:bread\"}"), 1000, 0);
        for (String type : List.of("pre")) {
            JsonObject req = sent.get(sent.size() - 1);
            JsonObject inv = new JsonObject();
            inv.addProperty("type", "inventory_snapshot"); inv.addProperty("requestId", req.get("requestId").getAsString());
            inv.addProperty("selectedSlot", 0);
            JsonArray s2 = new JsonArray(); JsonObject e = new JsonObject();
            e.addProperty("slot", 0); e.addProperty("itemId", "minecraft:bread"); e.addProperty("count", 2); s2.add(e);
            inv.add("slots", s2);
            rt2.onMessage(inv, 1);
        }
        JsonObject cmd2 = last("action_use");
        JsonObject r2 = new JsonObject();
        r2.addProperty("type", "action_result"); r2.addProperty("requestId", cmd2.get("requestId").getAsString()); r2.addProperty("status", "COMPLETED");
        rt2.onMessage(r2, 2);
        JsonObject pst2 = new JsonObject(); pst2.addProperty("type", "player_state");
        for (int i = 0; i < 3; i++) rt2.onMessage(pst2, 2 + i);
        JsonObject post2 = last("request_inventory");
        JsonObject inv2 = new JsonObject();
        inv2.addProperty("type", "inventory_snapshot"); inv2.addProperty("requestId", post2.get("requestId").getAsString());
        inv2.addProperty("selectedSlot", 0);
        JsonArray s3 = new JsonArray(); JsonObject e2 = new JsonObject();
        e2.addProperty("slot", 0); e2.addProperty("itemId", "minecraft:bread"); e2.addProperty("count", 2); s3.add(e2);
        inv2.add("slots", s3);
        rt2.onMessage(inv2, 3);
        assertEquals(ActionRuntime.State.RUNNING, b.state); // bounded retry after first stale inventory
        for (int attempt = 2; attempt <= 5; attempt++) {
            JsonObject tickMsg = new JsonObject(); tickMsg.addProperty("type", "player_state");
            rt2.onMessage(tickMsg, 10 + attempt * 10);
            rt2.onMessage(tickMsg, 11 + attempt * 10);
            JsonObject req = last("request_inventory");
            JsonObject invR = new JsonObject();
            invR.addProperty("type", "inventory_snapshot"); invR.addProperty("requestId", req.get("requestId").getAsString());
            invR.addProperty("selectedSlot", 0);
            JsonArray sR = new JsonArray(); JsonObject eR = new JsonObject();
            eR.addProperty("slot", 0); eR.addProperty("itemId", "minecraft:bread"); eR.addProperty("count", 2); sR.add(eR);
            invR.add("slots", sR);
            rt2.onMessage(invR, 12 + attempt * 10);
        }
        assertEquals(ActionRuntime.State.FAILED, b.state);
        assertEquals("ACTION_UNVERIFIED", b.errorCode);
    }

    @Test
    void timeoutCancelUnknownLateAndQueueBounds() {
        ActionRuntime.Action a = rt.start("t1", 0, "select_slot", params("{\"slot\":0}"), 100, 0);
        rt.tick(150);
        assertEquals(ActionRuntime.State.TIMEOUT, a.state);
        assertEquals("ACTION_TIMEOUT", a.errorCode);
        assertNotNull(last("action_cancel"));
        // late/unknown result ignored
        JsonObject late = new JsonObject();
        late.addProperty("type", "action_result"); late.addProperty("requestId", "task-t1-a-1"); late.addProperty("status", "COMPLETED");
        rt.onMessage(late, 200);
        assertEquals(ActionRuntime.State.TIMEOUT, a.state);
        JsonObject unknown = new JsonObject();
        unknown.addProperty("type", "action_result"); unknown.addProperty("requestId", "nope"); unknown.addProperty("status", "FAILED");
        rt.onMessage(unknown, 201);
        assertTrue(rt.ignoredResults() >= 1);
        // cancel task
        ActionRuntime.Action b = rt.start("t2", 1, "place_block", params("{\"position\":{\"x\":1,\"y\":0,\"z\":0},\"block\":\"minecraft:cobblestone\"}"), 1000, 300);
        rt.cancelTask("t2", 310);
        assertEquals(ActionRuntime.State.CANCELLED, b.state);
        assertEquals("ACTION_CANCELLED", b.errorCode);
    }

    @Test
    void agentCancelReceiptMapsToCancelledState() {
        ActionRuntime.Action a = rt.start("t1", 0, "break_block", params("{\"position\":{\"x\":0,\"y\":0,\"z\":0}}"), 1000, 0);
        String rid = last("action_break").get("requestId").getAsString();
        JsonObject cancelResult = new JsonObject();
        cancelResult.addProperty("type", "action_result"); cancelResult.addProperty("requestId", rid);
        cancelResult.addProperty("status", "FAILED"); cancelResult.addProperty("errorCode", "CANCELLED"); cancelResult.addProperty("reason", "cancelled by action_cancel");
        rt.onMessage(cancelResult, 5);
        assertEquals(ActionRuntime.State.CANCELLED, a.state);
        assertEquals("CANCELLED", a.errorCode);
        assertEquals("NOT_APPLICABLE", a.verificationState);
    }
}
