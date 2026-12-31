package io.mcai.task;

import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import org.junit.jupiter.api.Test;

import static org.junit.jupiter.api.Assertions.*;

class TaskProgramParserTest {
    private final TaskProgramParser parser = new TaskProgramParser();

    private JsonObject js(String s) {
        return JsonParser.parseString(s).getAsJsonObject();
    }

    @Test
    void parsesAllNodesAndConditions() {
        String json = """
            {"root":{"type":"SEQUENCE","steps":[
              {"type":"MOVE","mode":"SPRINT","target":{"type":"WORLD_POSITION","x":1.5,"y":-60,"z":2.5}},
              {"type":"MOVE","mode":"SNEAK","target":{"type":"BLOCK_CENTER","x":1,"y":-60,"z":2}},
              {"type":"WAIT","ticks":2},
              {"type":"LOOK_AT","yaw":90,"pitch":0},
              {"type":"CONDITIONAL","condition":{"type":"AND","conditions":[
                 {"type":"TICK_AT_LEAST","tick":1},{"type":"ON_GROUND"},
                 {"type":"OR","conditions":[{"type":"BLOCK_AT","x":1,"y":-61,"z":2,"expected":"minecraft:grass_block"},
                    {"type":"DISTANCE_TO","x":2,"y":-60,"z":2,"maxDistance":3}]},
                 {"type":"NOT","condition":{"type":"ITERATION_AT_LEAST","count":5}},
                 {"type":"VARIABLE_EQUALS","name":"a","value":"b"},
                 {"type":"ENTITY_NEAR","entityId":3,"maxDistance":4},
                 {"type":"VELOCITY_BELOW","maxSpeed":0.1},
                 {"type":"POSITION_IN_REGION","minX":0,"minY":-61,"minZ":0,"maxX":4,"maxY":-59,"maxZ":4}
              ]},"then":{"type":"LOOP","maxIterations":2,"body":{"type":"WAIT","ticks":1}},
                 "else":{"type":"NESTED_LOOP","maxOuterIterations":2,"maxInnerIterations":2,"body":{"type":"STOP"}}},
              {"type":"RETRY","maxAttempts":2,"body":{"type":"WAIT","ticks":1}},
              {"type":"FALLBACK","alternatives":[{"type":"SUBROUTINE","name":"s"},{"type":"STOP"}]}
            ]},"subroutines":{"s":{"type":"WAIT","ticks":1}}}
            """;
        var compiled = parser.parse(js(json));
        assertNotNull(compiled.root());
        assertTrue(compiled.nodeCount() > 5);
    }

    @Test
    void rejectsUnsupportedNodeAndCondition() {
        TaskException e1 = assertThrows(TaskException.class,
                () -> parser.parse(js("{\"root\":{\"type\":\"MINE\",\"block\":\"stone\"}}")));
        assertEquals(TaskErrorCode.UNSUPPORTED_NODE, e1.code());
        assertNotNull(parser.parse(js("{\"root\":{\"type\":\"WAIT\",\"ticks\":1},\"subroutines\":{}}")));
    }

    @Test
    void rejectsUnsupportedConditionAndBadProgram() {
        TaskException e = assertThrows(TaskException.class, () -> parser.parse(js(
                "{\"root\":{\"type\":\"LOOP\",\"maxIterations\":2,\"until\":{\"type\":\"MAGIC\"},\"body\":{\"type\":\"WAIT\",\"ticks\":1}}}")));
        assertEquals(TaskErrorCode.UNSUPPORTED_CONDITION, e.code());
        TaskException bad = assertThrows(TaskException.class, () -> parser.parse(js("{}")));
        assertEquals(TaskErrorCode.INVALID_ARGUMENT, bad.code());
        TaskException tiny = assertThrows(TaskException.class, () -> parser.parse(js(
                "{\"root\":{\"type\":\"WAIT\",\"ticks\":99999999}}")));
        assertEquals(TaskErrorCode.PROGRAM_INVALID, tiny.code());
    }

    @Test
    void rejectsDepthAndNodeOverflow() {
        String deep = "{\"type\":\"WAIT\",\"ticks\":1}";
        for (int i = 0; i < 70; i++) deep = "{\"type\":\"SEQUENCE\",\"steps\":[" + deep + "]}";
        final String deepJson = "{\"root\":" + deep + "}";
        TaskException d = assertThrows(TaskException.class, () -> parser.parse(js(deepJson)));
        assertEquals(TaskErrorCode.PROGRAM_INVALID, d.code());
        StringBuilder many = new StringBuilder();
        for (int i = 0; i < 600; i++) { if (i > 0) many.append(','); many.append("{\"type\":\"WAIT\",\"ticks\":1}"); }
        TaskException n = assertThrows(TaskException.class,
                () -> parser.parse(js("{\"root\":{\"type\":\"SEQUENCE\",\"steps\":[" + many + "]}}")));
        assertEquals(TaskErrorCode.PROGRAM_INVALID, n.code());
    }
}
