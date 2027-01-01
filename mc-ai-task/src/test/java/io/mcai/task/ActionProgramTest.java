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
}
