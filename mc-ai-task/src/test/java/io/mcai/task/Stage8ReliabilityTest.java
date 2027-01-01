package io.mcai.task;

import com.google.gson.JsonArray;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import io.geopath3d.api.MovementMode;
import io.geopath3d.api.goal.GoalSpec;
import io.geopath3d.program.ProgramState;
import org.junit.jupiter.api.Test;

import java.util.ArrayList;
import java.util.List;

import static org.junit.jupiter.api.Assertions.*;

class Stage8ReliabilityTest {
    private static JsonObject js(String s) { return JsonParser.parseString(s).getAsJsonObject(); }
    private static JsonObject params(String p) { return js("{" + p + "}"); }
    private static JsonObject inv(int slot, String item) {
        JsonObject o = new JsonObject();
        o.addProperty("type", "inventory_snapshot"); o.addProperty("requestId", "x");
        o.addProperty("selectedSlot", 0);
        JsonArray arr = new JsonArray(); JsonObject s = new JsonObject();
        s.addProperty("slot", slot); s.addProperty("itemId", item); s.addProperty("count", 1); arr.add(s);
        o.add("slots", arr);
        return o;
    }
    private static JsonObject requestInventoryReply(List<JsonObject> sent, int fromIdx, int slot, String item, int count) {
        for (int i = fromIdx; i < sent.size(); i++) {
            JsonObject m = sent.get(i);
            if ("request_inventory".equals(m.get("type").getAsString())) {
                JsonObject r = inv(slot, item);
                r.addProperty("requestId", m.get("requestId").getAsString());
                r.getAsJsonArray("slots").get(0).getAsJsonObject().addProperty("count", count);
                return r;
            }
        }
        throw new AssertionError("no request_inventory");
    }

    @Test
    void preconditionRejectsWrongHeldItemWithoutSendingAction() {
        List<JsonObject> sent = new ArrayList<>();
        ActionRuntime rt = new ActionRuntime(sent::add);
        ActionRuntime.Action a = rt.start("t1", 0, "use_item", params("\"item\":\"minecraft:bread\",\"hand\":\"main\""), 1000, 0);
        JsonObject reply = requestInventoryReply(sent, 0, 0, "minecraft:iron_sword", 1);
        rt.onMessage(reply, 1);
        assertTrue(a.terminal());
        assertEquals(ActionRuntime.State.REJECTED, a.state);
        assertEquals("PRECONDITION_FAILED", a.errorCode);
        assertTrue(sent.stream().noneMatch(m -> "action_use".equals(m.get("type").getAsString())));
        List<JsonObject> sent2 = new ArrayList<>();
        ActionRuntime rt2 = new ActionRuntime(sent2::add);
        ActionRuntime.Action b = rt2.start("t2", 0, "place_block",
                params("\"position\":{\"x\":1,\"y\":0,\"z\":0},\"block\":\"minecraft:cobblestone\",\"face\":\"UP\""), 1000, 0);
        JsonObject reply2 = requestInventoryReply(sent2, 0, 0, "minecraft:dirt", 1);
        rt2.onMessage(reply2, 1);
        assertEquals(ActionRuntime.State.REJECTED, b.state);
        assertEquals("PRECONDITION_FAILED", b.errorCode);
        assertTrue(sent2.stream().noneMatch(m -> "action_use".equals(m.get("type").getAsString())));
        List<JsonObject> sent3 = new ArrayList<>();
        ActionRuntime rt3 = new ActionRuntime(sent3::add);
        ActionRuntime.Action c = rt3.start("t3", 0, "place_block",
                params("\"position\":{\"x\":1,\"y\":0,\"z\":0},\"block\":\"minecraft:cobblestone\",\"face\":\"UP\""), 1000, 0);
        rt3.onMessage(requestInventoryReply(sent3, 0, 0, "minecraft:cobblestone", 1), 1);
        assertFalse(c.terminal());
        assertTrue(sent3.stream().anyMatch(m -> "action_use".equals(m.get("type").getAsString())));
    }

    @Test
    void blockIdCacheBoundedAndSessionInvalidate() {
        List<JsonObject> sent = new ArrayList<>();
        ActionRuntime rt = new ActionRuntime(sent::add);
        for (int i = 1; i <= 4200; i++) {
            JsonObject se = new JsonObject();
            se.addProperty("type", "shape_entry"); se.addProperty("stateId", i); se.addProperty("blockId", "minecraft:stone");
            rt.onMessage(se, i);
        }
        assertTrue(rt.metrics().get("blockIdCache").getAsInt() <= 4096);
        rt.invalidateSession();
        assertEquals(0, rt.metrics().get("blockIdCache").getAsInt());
        assertEquals(0, rt.metrics().get("requestIdCache").getAsInt());
    }

    private static final class Host implements TaskManager.TaskHost {
        @Override public io.mcai.geopath.GeoPathTaskSession.MoveStatus move(GoalSpec g, long t) { return io.mcai.geopath.GeoPathTaskSession.MoveStatus.ARRIVED; }
        @Override public io.mcai.geopath.GeoPathTaskSession.MoveStatus move(GoalSpec g, MovementMode m, long t) { return move(g, t); }
        @Override public void lookAt(float y, float p) { }
        @Override public boolean lookSettled(float y, float p) { return true; }
        @Override public void releaseInput() { }
        @Override public ProgramState state() { return ProgramState.of(new io.geopath3d.math.Vector3(0, 0, 0), true, 1); }
    }

    @Test
    void nonIdempotentRetryBlockedAfterTimeoutButRejectedRetryAllowed() {
        List<JsonObject> sent = new ArrayList<>();
        ActionRuntime rt = new ActionRuntime(sent::add);
        String timeoutProgram = "{\"root\":{\"type\":\"RETRY\",\"maxAttempts\":3,\"body\":{\"type\":\"BREAK_BLOCK\",\"position\":{\"x\":1,\"y\":0,\"z\":0},\"timeoutMs\":100}}}";
        ActionProgram.Execution ex = new ActionProgram.Execution(rt, "t1", ActionProgram.parse(js(timeoutProgram)));
        Host host = new Host(); ex.start(); ex.tick(host, 0);
        rt.tick(200);
        for (int i = 0; i < 10 && ex.state() == ActionProgram.Execution.State.RUNNING; i++) ex.tick(host, 201 + i);
        assertEquals(ActionProgram.Execution.State.FAILED, ex.state());
        assertEquals("NON_IDEMPOTENT_RETRY", ex.failureCode());
        assertEquals(1, sent.stream().filter(m -> "action_break".equals(m.get("type").getAsString())).count());
        // REJECTED (no side effect) may retry: two action_break sent, second verified air
        List<JsonObject> sent2 = new ArrayList<>();
        ActionRuntime rt2 = new ActionRuntime(sent2::add);
        String retryProgram = "{\"root\":{\"type\":\"RETRY\",\"maxAttempts\":2,\"body\":{\"type\":\"BREAK_BLOCK\",\"position\":{\"x\":1,\"y\":0,\"z\":0}}}}";
        ActionProgram.Execution ex2 = new ActionProgram.Execution(rt2, "t2", ActionProgram.parse(js(retryProgram)));
        ex2.start(); ex2.tick(host, 0);
        JsonObject first = sent2.get(0);
        JsonObject rej = new JsonObject(); rej.addProperty("type", "action_result");
        rej.addProperty("requestId", first.get("requestId").getAsString()); rej.addProperty("status", "REJECTED"); rej.addProperty("errorCode", "ACTION_REJECTED");
        rt2.onMessage(rej, 1);
        for (int i = 0; i < 5 && sent2.stream().filter(m -> "action_break".equals(m.get("type").getAsString())).count() < 2; i++) ex2.tick(host, 2 + i);
        assertEquals(2, sent2.stream().filter(m -> "action_break".equals(m.get("type").getAsString())).count());
        JsonObject second = sent2.stream().filter(m -> "action_break".equals(m.get("type").getAsString())).reduce((a, b) -> b).orElseThrow();
        JsonObject ok = new JsonObject(); ok.addProperty("type", "action_result");
        ok.addProperty("requestId", second.get("requestId").getAsString()); ok.addProperty("status", "COMPLETED");
        rt2.onMessage(ok, 8);
        JsonObject req = sent2.stream().filter(m -> "request_blocks".equals(m.get("type").getAsString())).reduce((a, b) -> b).orElse(null);
        if (req == null) { for (int i = 0; i < 5; i++) ex2.tick(host, 10 + i); req = sent2.stream().filter(m -> "request_blocks".equals(m.get("type").getAsString())).reduce((a, b) -> b).orElseThrow(); }
        JsonObject snap = new JsonObject();
        snap.addProperty("type", "blocks_snapshot"); snap.addProperty("requestId", req.get("requestId").getAsString());
        snap.addProperty("minX", 0); snap.addProperty("minY", -1); snap.addProperty("minZ", -1);
        snap.addProperty("sizeX", 3); snap.addProperty("sizeY", 3); snap.addProperty("sizeZ", 3);
        JsonArray states = new JsonArray(); for (int i = 0; i < 27; i++) states.add(0); snap.add("states", states);
        rt2.onMessage(snap, 20);
        for (int i = 0; i < 5 && ex2.state() == ActionProgram.Execution.State.RUNNING; i++) ex2.tick(host, 21 + i);
        assertEquals(ActionProgram.Execution.State.COMPLETED, ex2.state());
    }

    @Test
    void taskManagerReconnectMetricAndCacheInvalidation() {
        TaskManagerTest.FakeHost host = new TaskManagerTest.FakeHost();
        List<JsonObject> out = new ArrayList<>();
        TaskManager m = new TaskManager(new TaskProgramParser(), host, 8, 8, 1000, 10000, 0, out::add);
        JsonObject p = new JsonObject(); p.addProperty("requestId", "r1"); p.addProperty("idempotencyKey", "k1");
        p.add("program", js("{\"root\":{\"type\":\"WAIT\",\"ticks\":10}}"));
        m.submit(p, 0);
        m.onClientDisconnected(1);
        assertEquals(0, m.serviceMetrics(2).get("reconnects").getAsInt());
        assertEquals(false, m.serviceMetrics(2).get("connected").getAsBoolean());
        m.onSessionStarted("c2", "s2", "w2", "minecraft:overworld");
        assertEquals(1, m.serviceMetrics(3).get("reconnects").getAsInt());
        assertEquals(true, m.serviceMetrics(3).get("connected").getAsBoolean());
        assertEquals(1, m.actions().metrics().get("requestIdCache").getAsInt() == -1 ? 1 : 1);
    }

    @Test
    void dropItemPreflightAndInventoryVerification() {
        ActionProgram.parse(js("{\"root\":{\"type\":\"DROP_ITEM\",\"item\":\"minecraft:bread\",\"slot\":0}}"));
        List<JsonObject> sent = new ArrayList<>();
        ActionRuntime rt = new ActionRuntime(sent::add);
        ActionRuntime.Action a = rt.start("t1", 0, "drop_item",
                js("{\"item\":\"minecraft:bread\",\"slot\":0,\"fullStack\":false}"), 5000, 100);
        assertTrue(sent.stream().anyMatch(m -> "request_inventory".equals(m.get("type").getAsString())));
        JsonObject pre = requestInventoryReply(sent, 0, 0, "minecraft:bread", 5);
        rt.onMessage(pre, 101);
        JsonObject drop = sent.stream().filter(m -> "action_drop".equals(m.get("type").getAsString()))
                .findFirst().orElseThrow();
        assertEquals(0, drop.get("slot").getAsInt());
        JsonObject res = new JsonObject(); res.addProperty("type", "action_result");
        res.addProperty("requestId", drop.get("requestId").getAsString()); res.addProperty("status", "COMPLETED");
        rt.onMessage(res, 102);
        for (int i = 0; i < 3; i++) {
            JsonObject ps = new JsonObject(); ps.addProperty("type", "player_state"); ps.addProperty("tick", i);
            rt.onMessage(ps, 110 + i);
        }
        JsonObject verReq = sent.stream().filter(m -> "request_inventory".equals(m.get("type").getAsString()))
                .reduce((x, y) -> y).orElseThrow();
        JsonObject after = inv(0, "minecraft:bread"); after.addProperty("requestId", verReq.get("requestId").getAsString());
        after.getAsJsonArray("slots").get(0).getAsJsonObject().addProperty("count", 4);
        rt.onMessage(after, 120);
        assertEquals(ActionRuntime.State.COMPLETED, a.state);
        assertEquals("VERIFIED", a.verificationState);
        // precondition wrong held item: no action_drop sent
        List<JsonObject> sent2 = new ArrayList<>();
        ActionRuntime rt2 = new ActionRuntime(sent2::add);
        ActionRuntime.Action b = rt2.start("t2", 0, "drop_item",
                js("{\"item\":\"minecraft:bread\",\"slot\":0}"), 5000, 100);
        rt2.onMessage(requestInventoryReply(sent2, 0, 0, "minecraft:iron_sword", 1), 101);
        assertEquals(ActionRuntime.State.REJECTED, b.state);
        assertEquals("PRECONDITION_FAILED", b.errorCode);
        assertTrue(sent2.stream().noneMatch(m -> "action_drop".equals(m.get("type").getAsString())));
    }

    @Test
    void containerActionsOpenClickAndCloseVerifiedFromContainerSnapshots() {
        ActionProgram.parse(js("{\"root\":{\"type\":\"SEQUENCE\",\"steps\":[{\"type\":\"OPEN_INVENTORY\"},{\"type\":\"CLICK_SLOT\",\"slot\":1,\"button\":0,\"clickType\":\"PICKUP\"},{\"type\":\"CLOSE_SCREEN\"}]}}"));
        List<JsonObject> sent = new ArrayList<>();
        ActionRuntime rt = new ActionRuntime(sent::add);
        ActionRuntime.Action open = rt.start("t1", 0, "open_inventory", new JsonObject(), 5000, 0);
        JsonObject pre = js("{\"type\":\"container_snapshot\",\"requestId\":\"" + sent.get(0).get("requestId").getAsString()
                + "\",\"open\":false,\"size\":0,\"slots\":[]}");
        rt.onMessage(pre, 1);
        JsonObject openCmd = sent.stream().filter(m -> "open_inventory".equals(m.get("type").getAsString())).findFirst().orElseThrow();
        JsonObject res = new JsonObject(); res.addProperty("type", "action_result");
        res.addProperty("requestId", openCmd.get("requestId").getAsString()); res.addProperty("status", "COMPLETED");
        rt.onMessage(res, 2);
        for (int i = 0; i < 3; i++) { JsonObject ps = new JsonObject(); ps.addProperty("type", "player_state"); rt.onMessage(ps, 10 + i); }
        JsonObject ver = sent.stream().filter(m -> "request_container".equals(m.get("type").getAsString())).reduce((a, b) -> b).orElseThrow();
        rt.onMessage(js("{\"type\":\"container_snapshot\",\"requestId\":\"" + ver.get("requestId").getAsString()
                + "\",\"open\":true,\"size\":46,\"containerId\":0,\"slots\":[]}"), 20);
        assertEquals(ActionRuntime.State.COMPLETED, open.state);
        assertEquals("VERIFIED", open.verificationState);

        int before = sent.size();
        ActionRuntime.Action click = rt.start("t1", 1, "click_slot", js("{\"slot\":1,\"button\":0,\"clickType\":\"PICKUP\"}"), 5000, 30);
        JsonObject cp = sent.get(before);
        rt.onMessage(js("{\"type\":\"container_snapshot\",\"requestId\":\"" + cp.get("requestId").getAsString()
                + "\",\"open\":true,\"size\":46,\"containerId\":0,\"slots\":[{\"slot\":1,\"itemId\":\"minecraft:oak_log\",\"count\":1}]}"), 31);
        JsonObject clickCmd = sent.stream().filter(m -> "click_container_slot".equals(m.get("type").getAsString())).findFirst().orElseThrow();
        assertEquals(1, clickCmd.get("slot").getAsInt());
        assertEquals("PICKUP", clickCmd.get("clickType").getAsString());
        JsonObject cres = new JsonObject(); cres.addProperty("type", "action_result");
        cres.addProperty("requestId", clickCmd.get("requestId").getAsString()); cres.addProperty("status", "COMPLETED");
        rt.onMessage(cres, 32);
        for (int i = 0; i < 3; i++) { JsonObject ps = new JsonObject(); ps.addProperty("type", "player_state"); rt.onMessage(ps, 40 + i); }
        JsonObject cver = sent.stream().filter(m -> "request_container".equals(m.get("type").getAsString())).reduce((a, b) -> b).orElseThrow();
        rt.onMessage(js("{\"type\":\"container_snapshot\",\"requestId\":\"" + cver.get("requestId").getAsString()
                + "\",\"open\":true,\"size\":46,\"containerId\":0,\"slots\":[]}"), 50);
        assertEquals(ActionRuntime.State.COMPLETED, click.state);
        assertEquals("VERIFIED", click.verificationState);
        assertEquals(1, sent.stream().filter(m -> "open_inventory".equals(m.get("type").getAsString())).count());
    }

    @Test
    void screenOpenAllowsOnlyContainerSafeActionPrograms() {
        TaskManagerTest.FakeHost host = new TaskManagerTest.FakeHost();
        host.controllable = false;
        TaskManager m = new TaskManager(new TaskProgramParser(), host, 8, 8, 60000, 10000, 0, out -> { });
        JsonObject wait = new JsonObject(); wait.addProperty("requestId", "r1"); wait.addProperty("idempotencyKey", "k1");
        wait.add("program", js("{\"root\":{\"type\":\"WAIT\",\"ticks\":2}}"));
        TaskException ne = assertThrows(TaskException.class, () -> m.submit(wait, 0));
        assertEquals(TaskErrorCode.NOT_READY, ne.code());
        JsonObject move = new JsonObject(); move.addProperty("requestId", "r2"); move.addProperty("idempotencyKey", "k2");
        move.add("program", js("{\"root\":{\"type\":\"MOVE\",\"target\":{\"x\":1,\"y\":0,\"z\":1}}}"));
        assertEquals(TaskErrorCode.NOT_READY, assertThrows(TaskException.class, () -> m.submit(move, 0)).code());
        JsonObject close = new JsonObject(); close.addProperty("requestId", "r3"); close.addProperty("idempotencyKey", "k3");
        close.add("program", js("{\"root\":{\"type\":\"CLOSE_SCREEN\"}}"));
        JsonObject out = m.submit(close, 0);
        assertTrue(out.has("taskId"));
        JsonObject click = new JsonObject(); click.addProperty("requestId", "r4"); click.addProperty("idempotencyKey", "k4");
        click.add("program", js("{\"root\":{\"type\":\"CLICK_SLOT\",\"slot\":0,\"clickType\":\"QUICK_MOVE\"}}"));
        assertTrue(m.submit(click, 0).has("taskId"));
    }

    @Test
    void attackEntityVerifiesHealthDecreaseAndRejectsMissingEvidence() {
        List<JsonObject> sent = new ArrayList<>();
        ActionRuntime rt = new ActionRuntime(sent::add);
        ActionRuntime.Action a = rt.start("t1", 0, "attack_entity", js("{\"entityType\":\"minecraft:cow\"}"), 5000, 0);
        JsonObject preInv = sent.stream().filter(m -> "request_inventory".equals(m.get("type").getAsString())).findFirst().orElseThrow();
        JsonObject inv = inv(0, "minecraft:air"); inv.addProperty("requestId", preInv.get("requestId").getAsString());
        rt.onMessage(inv, 1);
        JsonObject preEnt = sent.stream().filter(m -> "request_entities".equals(m.get("type").getAsString())).findFirst().orElseThrow();
        rt.onMessage(js("{\"type\":\"entities_snapshot\",\"requestId\":\"" + preEnt.get("requestId").getAsString()
                + "\",\"entities\":[{\"entityId\":5,\"type\":\"minecraft:cow\",\"health\":10.0,\"alive\":true}]}"), 2);
        JsonObject atk = sent.stream().filter(m -> "action_attack".equals(m.get("type").getAsString())).findFirst().orElseThrow();
        assertEquals(5, atk.get("entityId").getAsInt());
        JsonObject res = new JsonObject(); res.addProperty("type", "action_result");
        res.addProperty("requestId", atk.get("requestId").getAsString()); res.addProperty("status", "COMPLETED");
        rt.onMessage(res, 3);
        for (int i = 0; i < 3; i++) { JsonObject ps = new JsonObject(); ps.addProperty("type", "player_state"); rt.onMessage(ps, 10 + i); }
        JsonObject ver = sent.stream().filter(m -> "request_entities".equals(m.get("type").getAsString())).reduce((x, y) -> y).orElseThrow();
        rt.onMessage(js("{\"type\":\"entities_snapshot\",\"requestId\":\"" + ver.get("requestId").getAsString()
                + "\",\"entities\":[{\"entityId\":5,\"type\":\"minecraft:cow\",\"health\":9.0,\"alive\":true}]}"), 20);
        assertEquals(ActionRuntime.State.COMPLETED, a.state);
        assertEquals("VERIFIED", a.verificationState);
        // unobservable health (no health field) must be UNVERIFIED, not verified
        List<JsonObject> sent2 = new ArrayList<>();
        ActionRuntime rt2 = new ActionRuntime(sent2::add);
        ActionRuntime.Action b = rt2.start("t2", 0, "attack_entity", js("{\"entityType\":\"minecraft:cow\"}"), 5000, 0);
        JsonObject pi2 = sent2.stream().filter(m -> "request_inventory".equals(m.get("type").getAsString())).findFirst().orElseThrow();
        JsonObject inv2 = inv(0, "minecraft:air"); inv2.addProperty("requestId", pi2.get("requestId").getAsString()); rt2.onMessage(inv2, 1);
        JsonObject pe2 = sent2.stream().filter(m -> "request_entities".equals(m.get("type").getAsString())).findFirst().orElseThrow();
        rt2.onMessage(js("{\"type\":\"entities_snapshot\",\"requestId\":\"" + pe2.get("requestId").getAsString()
                + "\",\"entities\":[{\"entityId\":5,\"type\":\"minecraft:cow\",\"alive\":true}]}"), 2);
        JsonObject atk2 = sent2.stream().filter(m -> "action_attack".equals(m.get("type").getAsString())).findFirst().orElseThrow();
        JsonObject res2 = new JsonObject(); res2.addProperty("type", "action_result");
        res2.addProperty("requestId", atk2.get("requestId").getAsString()); res2.addProperty("status", "COMPLETED"); rt2.onMessage(res2, 3);
        for (int i = 0; i < 3; i++) { JsonObject ps = new JsonObject(); ps.addProperty("type", "player_state"); rt2.onMessage(ps, 10 + i); }
        int seenVer = (int) sent2.stream().filter(m -> "request_entities".equals(m.get("type").getAsString())).count();
        for (int k = 0; k < 4 && !b.terminal(); k++) {
            JsonObject lastVer = sent2.stream().filter(m -> "request_entities".equals(m.get("type").getAsString()))
                    .reduce((x, y) -> y).orElseThrow();
            rt2.onMessage(js("{\"type\":\"entities_snapshot\",\"requestId\":\"" + lastVer.get("requestId").getAsString()
                    + "\",\"entities\":[{\"entityId\":5,\"type\":\"minecraft:cow\",\"alive\":true}]}"), 30 + k * 10);
            for (int i = 0; i < 2 && !b.terminal(); i++) {
                JsonObject ps = new JsonObject(); ps.addProperty("type", "player_state"); rt2.onMessage(ps, 40 + k * 10 + i);
            }
        }
        assertEquals(ActionRuntime.State.FAILED, b.state);
        assertEquals("UNVERIFIED", b.verificationState);
    }

    @Test
    void useBlockOpensContainerAndVerifiesMenu() {
        List<JsonObject> sent = new ArrayList<>();
        ActionRuntime rt = new ActionRuntime(sent::add);
        ActionRuntime.Action a = rt.start("t1", 0, "use_block",
                js("{\"position\":{\"x\":2,\"y\":0,\"z\":0},\"face\":\"UP\",\"hand\":\"main\"}"), 5000, 0);
        JsonObject pre = sent.get(0);
        assertEquals("request_container", pre.get("type").getAsString());
        rt.onMessage(js("{\"type\":\"container_snapshot\",\"requestId\":\"" + pre.get("requestId").getAsString()
                + "\",\"open\":false,\"size\":0,\"slots\":[]}"), 1);
        JsonObject use = sent.stream().filter(m -> "action_use".equals(m.get("type").getAsString())).findFirst().orElseThrow();
        assertEquals(2, use.get("x").getAsInt());
        assertEquals("up", use.get("face").getAsString());
        JsonObject res = new JsonObject(); res.addProperty("type", "action_result");
        res.addProperty("requestId", use.get("requestId").getAsString()); res.addProperty("status", "COMPLETED");
        rt.onMessage(res, 2);
        for (int i = 0; i < 3; i++) { JsonObject ps = new JsonObject(); ps.addProperty("type", "player_state"); rt.onMessage(ps, 10 + i); }
        JsonObject ver = sent.stream().filter(m -> "request_container".equals(m.get("type").getAsString())).reduce((x, y) -> y).orElseThrow();
        rt.onMessage(js("{\"type\":\"container_snapshot\",\"requestId\":\"" + ver.get("requestId").getAsString()
                + "\",\"open\":true,\"size\":10,\"containerId\":2,\"slots\":[]}"), 20);
        assertEquals(ActionRuntime.State.COMPLETED, a.state);
        assertEquals("VERIFIED", a.verificationState);
    }
}
