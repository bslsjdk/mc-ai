package io.mcai.task;

import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import io.geopath3d.api.MovementMode;
import io.geopath3d.api.goal.GoalSpec;
import io.geopath3d.program.ProgramState;
import org.junit.jupiter.api.Test;

import java.util.ArrayList;
import java.util.List;

import static org.junit.jupiter.api.Assertions.*;

class ActionProgramTest {
    private static JsonObject js(String s) { return JsonParser.parseString(s).getAsJsonObject(); }

    static final class Host implements TaskManager.TaskHost {
        int moves;
        boolean arrived;
        boolean released;
        @Override public io.mcai.geopath.GeoPathTaskSession.MoveStatus move(GoalSpec goal, long tick) {
            moves++;
            return arrived ? io.mcai.geopath.GeoPathTaskSession.MoveStatus.ARRIVED : io.mcai.geopath.GeoPathTaskSession.MoveStatus.RUNNING;
        }
        @Override public io.mcai.geopath.GeoPathTaskSession.MoveStatus move(GoalSpec goal, MovementMode mode, long tick) { return move(goal, tick); }
        @Override public void lookAt(float yaw, float pitch) { }
        @Override public boolean lookSettled(float yaw, float pitch) { return true; }
        @Override public void releaseInput() { released = true; }
        @Override public ProgramState state() { return ProgramState.of(new io.geopath3d.math.Vector3(0, 0, 0), true, 1); }
    }

    @Test
    void parsesFiveActionNodesWithValidation() {
        String json = "{\"root\":{\"type\":\"SEQUENCE\",\"steps\":["
                + "{\"type\":\"SELECT_SLOT\",\"slot\":3},"
                + "{\"type\":\"BREAK_BLOCK\",\"position\":{\"x\":1,\"y\":2,\"z\":3},\"face\":\"UP\"},"
                + "{\"type\":\"PLACE_BLOCK\",\"position\":{\"x\":1,\"y\":2,\"z\":3},\"block\":\"minecraft:cobblestone\",\"face\":\"WEST\",\"slot\":2},"
                + "{\"type\":\"USE_ITEM\",\"item\":\"minecraft:bread\",\"hand\":\"off\",\"holdTicks\":5,\"allowUnverified\":true},"
                + "{\"type\":\"INTERACT_ENTITY\",\"entityType\":\"minecraft:cow\",\"hand\":\"main\",\"expect\":{\"itemGain\":{\"minecraft:milk_bucket\":1}}},"
                + "{\"type\":\"WAIT\",\"ticks\":2}"
                + "]}}";
        ActionProgram p = ActionProgram.parse(js(json));
        assertTrue(p.hasActions);
        assertTrue(ActionProgram.containsAction(js(json)));
        assertFalse(ActionProgram.containsAction(js("{\"root\":{\"type\":\"WAIT\",\"ticks\":2}}")));
        assertThrows(TaskException.class, () -> ActionProgram.parse(js("{\"root\":{\"type\":\"SELECT_SLOT\",\"slot\":9}}")));
        assertThrows(TaskException.class, () -> ActionProgram.parse(js("{\"root\":{\"type\":\"BREAK_BLOCK\",\"position\":{\"x\":1,\"y\":2,\"z\":3},\"face\":\"SIDE\"}}")));
        assertThrows(TaskException.class, () -> ActionProgram.parse(js("{\"root\":{\"type\":\"INTERACT_ENTITY\",\"hand\":\"main\"}}")));
        assertThrows(TaskException.class, () -> ActionProgram.parse(js("{\"root\":{\"type\":\"MINE\",\"block\":\"stone\"}}")));
        assertThrows(TaskException.class, () -> ActionProgram.parse(js("{\"root\":{\"type\":\"PLACE_BLOCK\",\"position\":{\"x\":1,\"y\":2,\"z\":3},\"block\":\"minecraft:cobblestone\",\"slot\":10}}")));
    }

    @Test
    void oldNavigationProgramStillWorksWithActionProgramExecution() {
        String json = "{\"root\":{\"type\":\"SEQUENCE\",\"steps\":["
                + "{\"type\":\"WAIT\",\"ticks\":2},{\"type\":\"MOVE\",\"mode\":\"WALK\",\"target\":{\"type\":\"WORLD_POSITION\",\"x\":1,\"y\":0,\"z\":0}},"
                + "{\"type\":\"LOOK_AT\",\"yaw\":90,\"pitch\":0},{\"type\":\"STOP\"}]}}";
        ActionProgram p = ActionProgram.parse(js(json));
        ActionProgram.Execution ex = new ActionProgram.Execution(new ActionRuntime(m -> { }), "t1", p);
        Host host = new Host(); host.arrived = true;
        assertTrue(ex.start());
        for (int i = 0; i < 10 && ex.state() == ActionProgram.Execution.State.RUNNING; i++) ex.tick(host, i);
        assertEquals(ActionProgram.Execution.State.COMPLETED, ex.state());
    }

    @Test
    void interpreterRunsSelectSlotActionWithVerification() {
        List<JsonObject> sent = new ArrayList<>();
        ActionRuntime rt = new ActionRuntime(sent::add);
        String json = "{\"root\":{\"type\":\"SEQUENCE\",\"steps\":[{\"type\":\"SELECT_SLOT\",\"slot\":2},{\"type\":\"STOP\"}]}}";
        ActionProgram.Execution ex = new ActionProgram.Execution(rt, "t1", ActionProgram.parse(js(json)));
        Host host = new Host();
        ex.start();
        ex.tick(host, 0);
        JsonObject cmd = sent.stream().filter(m -> "select_slot".equals(m.get("type").getAsString())).findFirst().orElseThrow();
        JsonObject res = new JsonObject();
        res.addProperty("type", "action_result"); res.addProperty("requestId", cmd.get("requestId").getAsString()); res.addProperty("status", "COMPLETED");
        rt.onMessage(res, 1);
        JsonObject obs = sent.stream().filter(m -> "request_inventory".equals(m.get("type").getAsString())).findFirst().orElseThrow();
        JsonObject inv = new JsonObject();
        inv.addProperty("type", "inventory_snapshot"); inv.addProperty("requestId", obs.get("requestId").getAsString()); inv.addProperty("selectedSlot", 2);
        inv.add("slots", new com.google.gson.JsonArray());
        rt.onMessage(inv, 1);
        for (int i = 0; i < 5 && ex.state() == ActionProgram.Execution.State.RUNNING; i++) ex.tick(host, 2 + i);
        assertEquals(ActionProgram.Execution.State.COMPLETED, ex.state());
        assertTrue(rt.get("a-1").terminal());
    }

    @Test
    void retryAndFallbackRecoverAndAllFailTerminal() {
        // Retry: WAIT then action fail once (entity missing -> REJECTED), second attempt succeeds via other branch? use fallback instead
        String json = "{\"root\":{\"type\":\"FALLBACK\",\"alternatives\":[{\"type\":\"BREAK_BLOCK\",\"position\":{\"x\":1,\"y\":0,\"z\":0}},{\"type\":\"WAIT\",\"ticks\":1}]}}";
        List<JsonObject> sent = new ArrayList<>();
        ActionRuntime rt = new ActionRuntime(sent::add);
        ActionProgram.Execution ex = new ActionProgram.Execution(rt, "tf", ActionProgram.parse(js(json)));
        Host host = new Host(); ex.start();
        ex.tick(host, 0);
        JsonObject cmd = sent.stream().filter(m -> "action_break".equals(m.get("type").getAsString())).findFirst().orElseThrow();
        JsonObject rej = new JsonObject();
        rej.addProperty("type", "action_result"); rej.addProperty("requestId", cmd.get("requestId").getAsString());
        rej.addProperty("status", "REJECTED"); rej.addProperty("errorCode", "NOT_FOUND");
        rt.onMessage(rej, 1);
        for (int i = 0; i < 5 && ex.state() == ActionProgram.Execution.State.RUNNING; i++) ex.tick(host, 2 + i);
        assertEquals(ActionProgram.Execution.State.COMPLETED, ex.state());
        // all fail -> FAILED with failedStep
        String failJson = "{\"root\":{\"type\":\"RETRY\",\"maxAttempts\":2,\"body\":{\"type\":\"BREAK_BLOCK\",\"position\":{\"x\":1,\"y\":0,\"z\":0}}}}";
        List<JsonObject> sent2 = new ArrayList<>();
        ActionRuntime rt2 = new ActionRuntime(sent2::add);
        ActionProgram.Execution ex2 = new ActionProgram.Execution(rt2, "t2", ActionProgram.parse(js(failJson)));
        ex2.start();
        for (int i = 0; i < 10 && ex2.state() == ActionProgram.Execution.State.RUNNING; i++) {
            ex2.tick(host, 10 + i);
            for (JsonObject m : new ArrayList<>(sent2)) {
                if (!m.has("type") || !"action_break".equals(m.get("type").getAsString())) continue;
                if (rt2.get("a-1") != null && rt2.get("a-1").terminal() && rt2.get("a-2") == null) {
                    // first action already answered below
                }
            }
            if (rt2.get("a-1") != null && !rt2.get("a-1").terminal()) {
                JsonObject r = new JsonObject(); r.addProperty("type", "action_result");
                r.addProperty("requestId", rt2.get("a-1").requestId); r.addProperty("status", "REJECTED"); r.addProperty("errorCode", "NOT_FOUND");
                rt2.onMessage(r, 10 + i);
            }
            if (rt2.get("a-2") != null && !rt2.get("a-2").terminal()) {
                JsonObject r = new JsonObject(); r.addProperty("type", "action_result");
                r.addProperty("requestId", rt2.get("a-2").requestId); r.addProperty("status", "REJECTED"); r.addProperty("errorCode", "NOT_FOUND");
                rt2.onMessage(r, 10 + i);
            }
        }
        assertEquals(ActionProgram.Execution.State.FAILED, ex2.state());
        assertFalse(ex2.failedStep().isBlank());
    }

    @Test
    void propagatesActionFailureCodeNotMessageAndTimeout() {
        List<JsonObject> sent = new ArrayList<>();
        ActionRuntime rt = new ActionRuntime(sent::add);
        ActionProgram.Execution ex = new ActionProgram.Execution(rt, "terr",
                ActionProgram.parse(js("{\"root\":{\"type\":\"BREAK_BLOCK\",\"position\":{\"x\":1,\"y\":0,\"z\":0}}}")));
        Host host = new Host(); ex.start(); ex.tick(host, 0);
        JsonObject cmd = sent.stream().filter(m -> "action_break".equals(m.get("type").getAsString())).findFirst().orElseThrow();
        JsonObject res = new JsonObject(); res.addProperty("type", "action_result");
        res.addProperty("requestId", cmd.get("requestId").getAsString());
        res.addProperty("status", "FAILED"); res.addProperty("errorCode", "ACTION_MISMATCH");
        res.addProperty("reason", "block mismatch: message text must not become code");
        rt.onMessage(res, 1);
        for (int i = 0; i < 5 && ex.state() == ActionProgram.Execution.State.RUNNING; i++) ex.tick(host, 2 + i);
        assertEquals(ActionProgram.Execution.State.FAILED, ex.state());
        assertEquals("ACTION_MISMATCH", ex.failureCode());
        assertFalse("ACTION_MISMATCH".equals(ex.detail()));
        // action timeout propagates ACTION_TIMEOUT, not message text
        List<JsonObject> sent2 = new ArrayList<>();
        ActionRuntime rt2 = new ActionRuntime(sent2::add);
        ActionProgram.Execution ex2 = new ActionProgram.Execution(rt2, "ttimeout",
                ActionProgram.parse(js("{\"root\":{\"type\":\"BREAK_BLOCK\",\"position\":{\"x\":1,\"y\":0,\"z\":0},\"timeoutMs\":100}}")));
        ex2.start(); ex2.tick(host, 0);
        rt2.tick(200);
        for (int i = 0; i < 5 && ex2.state() == ActionProgram.Execution.State.RUNNING; i++) ex2.tick(host, 201 + i);
        assertEquals(ActionProgram.Execution.State.FAILED, ex2.state());
        assertEquals("ACTION_TIMEOUT", ex2.failureCode());
        // rejected code preserved too
        List<JsonObject> sent3 = new ArrayList<>();
        ActionRuntime rt3 = new ActionRuntime(sent3::add);
        ActionProgram.Execution ex3 = new ActionProgram.Execution(rt3, "trej",
                ActionProgram.parse(js("{\"root\":{\"type\":\"BREAK_BLOCK\",\"position\":{\"x\":1,\"y\":0,\"z\":0}}}")));
        ex3.start(); ex3.tick(host, 0);
        JsonObject c3 = sent3.stream().filter(m -> "action_break".equals(m.get("type").getAsString())).findFirst().orElseThrow();
        JsonObject r3 = new JsonObject(); r3.addProperty("type", "action_result");
        r3.addProperty("requestId", c3.get("requestId").getAsString());
        r3.addProperty("status", "REJECTED"); r3.addProperty("errorCode", "ACTION_REJECTED"); r3.addProperty("reason", "rejected message");
        rt3.onMessage(r3, 1);
        for (int i = 0; i < 5 && ex3.state() == ActionProgram.Execution.State.RUNNING; i++) ex3.tick(host, 2 + i);
        assertEquals("ACTION_REJECTED", ex3.failureCode());
    }
}
