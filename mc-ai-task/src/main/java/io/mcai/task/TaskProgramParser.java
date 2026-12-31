package io.mcai.task;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import io.geopath3d.api.Capabilities;
import io.geopath3d.api.GeoPath3D;
import io.geopath3d.api.MovementMode;
import io.geopath3d.api.goal.GoalSpec;
import io.geopath3d.geometry.AABB;
import io.geopath3d.math.Vector3;
import io.geopath3d.program.Condition;
import io.geopath3d.program.ProgramCompiler;
import io.geopath3d.program.ProgramNode;

import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/** JSON AST -> GeoPath3D compiled program. Rejects unknown/unsupported nodes and conditions. */
public final class TaskProgramParser {
    public static final int MAX_NODES = 512;
    public static final int MAX_DEPTH = 64;
    public static final int MAX_SUBROUTINES = 32;

    private int nodes;
    private int subroutineCount;

    public ProgramCompiler.CompiledProgram parse(JsonObject program) {
        if (program == null) throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "program required");
        nodes = 0;
        subroutineCount = 0;
        JsonElement rootElement = program.has("root") ? program.get("root")
                : program.has("type") ? program : null;
        if (rootElement == null || !rootElement.isJsonObject()) {
            throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "program.root object required");
        }
        ProgramNode root = parseNode(rootElement.getAsJsonObject(), 0);
        Map<String, ProgramNode> subs = new LinkedHashMap<>();
        if (program.has("subroutines")) {
            JsonElement se = program.get("subroutines");
            if (!se.isJsonObject()) throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "program.subroutines must be an object");
            for (Map.Entry<String, JsonElement> entry : se.getAsJsonObject().entrySet()) {
                if (entry.getKey().isBlank()) throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "subroutine name empty");
                if (++subroutineCount > MAX_SUBROUTINES) {
                    throw new TaskException(TaskErrorCode.PROGRAM_INVALID, "too many subroutines", "max=" + MAX_SUBROUTINES);
                }
                if (!entry.getValue().isJsonObject()) {
                    throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "subroutine must be object: " + entry.getKey());
                }
                subs.put(entry.getKey(), parseNode(entry.getValue().getAsJsonObject(), 0));
            }
        }
        Capabilities caps = new GeoPath3D().capabilities();
        ProgramCompiler.CompileResult result = ProgramCompiler.compile(root, subs, caps, caps.limits());
        if (!result.ok()) {
            throw new TaskException(TaskErrorCode.PROGRAM_INVALID, "program compile failed",
                    String.join("; ", result.errors()));
        }
        return result.requireProgram();
    }

    private ProgramNode parseNode(JsonObject o, int depth) {
        if (depth > MAX_DEPTH) throw new TaskException(TaskErrorCode.PROGRAM_INVALID, "program depth exceeded", "max=" + MAX_DEPTH);
        if (++nodes > MAX_NODES) throw new TaskException(TaskErrorCode.PROGRAM_INVALID, "program node limit exceeded", "max=" + MAX_NODES);
        String type = str(o, "type").toUpperCase(java.util.Locale.ROOT);
        return switch (type) {
            case "SEQUENCE" -> new ProgramNode.Sequence(nodes(o, "steps", depth));
            case "MOVE" -> new ProgramNode.Move(parseMode(str(o, "mode")), parseGoal(obj(o, "target")));
            case "WAIT" -> new ProgramNode.Wait(intVal(o, "ticks"));
            case "LOOK_AT" -> new ProgramNode.LookAt((float) dblVal(o, "yaw"), (float) dblVal(o, "pitch"));
            case "LOOP" -> new ProgramNode.Loop(intVal(o, "maxIterations"),
                    o.has("until") && !o.get("until").isJsonNull() ? parseCondition(obj(o, "until"), depth + 1) : null,
                    parseNode(obj(o, "body"), depth + 1));
            case "NESTED_LOOP" -> new ProgramNode.NestedLoop(intVal(o, "maxOuterIterations"), intVal(o, "maxInnerIterations"),
                    o.has("until") && !o.get("until").isJsonNull() ? parseCondition(obj(o, "until"), depth + 1) : null,
                    parseNode(obj(o, "body"), depth + 1));
            case "CONDITIONAL" -> new ProgramNode.Conditional(parseCondition(obj(o, "condition"), depth + 1),
                    parseNode(obj(o, "then"), depth + 1),
                    o.has("else") && !o.get("else").isJsonNull() ? parseNode(obj(o, "else"), depth + 1) : null);
            case "RETRY" -> new ProgramNode.Retry(intVal(o, "maxAttempts"), parseNode(obj(o, "body"), depth + 1));
            case "FALLBACK" -> new ProgramNode.Fallback(nodes(o, "alternatives", depth));
            case "SUBROUTINE", "SUBTASK" -> new ProgramNode.Subtask(str(o, "name"), params(o));
            case "STOP" -> new ProgramNode.Stop();
            default -> throw new TaskException(TaskErrorCode.UNSUPPORTED_NODE, "unsupported program node: " + type, type);
        };
    }

    private Condition parseCondition(JsonObject o, int depth) {
        if (depth > MAX_DEPTH) throw new TaskException(TaskErrorCode.PROGRAM_INVALID, "condition depth exceeded", "max=" + MAX_DEPTH);
        String type = str(o, "type").toUpperCase(java.util.Locale.ROOT);
        return switch (type) {
            case "ON_GROUND" -> new Condition.OnGround();
            case "TICK_AT_LEAST" -> new Condition.TickAtLeast(longVal(o, "tick"));
            case "BLOCK_AT" -> new Condition.BlockAt(
                    new io.geopath3d.api.BlockPos(intVal(o, "x"), intVal(o, "y"), intVal(o, "z")),
                    str(o, "expected"));
            case "DISTANCE_TO" -> new Condition.DistanceTo(
                    new Vector3(dblVal(o, "x"), dblVal(o, "y"), dblVal(o, "z")), dblVal(o, "maxDistance"));
            case "POSITION_IN_REGION" -> new Condition.PositionInRegion(AABB.of(
                    dblVal(o, "minX"), dblVal(o, "minY"), dblVal(o, "minZ"),
                    dblVal(o, "maxX"), dblVal(o, "maxY"), dblVal(o, "maxZ")));
            case "AND", "OR" -> {
                List<Condition> cs = new ArrayList<>();
                for (JsonElement e : arr(o, "conditions")) {
                    if (!e.isJsonObject()) throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "condition must be object");
                    cs.add(parseCondition(e.getAsJsonObject(), depth + 1));
                }
                yield "AND".equals(type) ? new Condition.And(cs) : new Condition.Or(cs);
            }
            case "NOT" -> new Condition.Not(parseCondition(obj(o, "condition"), depth + 1));
            case "ITERATION_AT_LEAST" -> new Condition.IterationAtLeast(intVal(o, "count"));
            case "VARIABLE_EQUALS" -> new Condition.VariableEquals(str(o, "name"), str(o, "value"));
            case "ENTITY_NEAR" -> new Condition.EntityNear(longVal(o, "entityId"), dblVal(o, "maxDistance"));
            case "VELOCITY_BELOW" -> new Condition.VelocityBelow(dblVal(o, "maxSpeed"));
            default -> throw new TaskException(TaskErrorCode.UNSUPPORTED_CONDITION, "unsupported condition: " + type, type);
        };
    }

    private GoalSpec parseGoal(JsonObject o) {
        String type = str(o, "type").toUpperCase(java.util.Locale.ROOT);
        return switch (type) {
            case "WORLD_POSITION" -> new GoalSpec.WorldPosition(
                    new Vector3(dblVal(o, "x"), dblVal(o, "y"), dblVal(o, "z")));
            case "BLOCK_CENTER" -> new GoalSpec.BlockCenter(intVal(o, "x"), intVal(o, "y"), intVal(o, "z"));
            default -> throw new TaskException(TaskErrorCode.UNSUPPORTED_NODE, "unsupported goal target: " + type, type);
        };
    }

    private static MovementMode parseMode(String raw) {
        return switch (raw == null || raw.isBlank() ? "WALK" : raw.toUpperCase(java.util.Locale.ROOT)) {
            case "WALK" -> MovementMode.WALK;
            case "SPRINT" -> MovementMode.SPRINT;
            case "SNEAK" -> MovementMode.SNEAK;
            default -> throw new TaskException(TaskErrorCode.UNSUPPORTED_NODE, "unsupported move mode: " + raw, raw);
        };
    }

    private List<ProgramNode> nodes(JsonObject o, String key, int depth) {
        List<ProgramNode> out = new ArrayList<>();
        for (JsonElement e : arr(o, key)) {
            if (!e.isJsonObject()) throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "node must be object");
            out.add(parseNode(e.getAsJsonObject(), depth + 1));
        }
        return out;
    }

    private static Map<String, String> params(JsonObject o) {
        Map<String, String> out = new LinkedHashMap<>();
        if (o.has("params") && o.get("params").isJsonObject()) {
            for (Map.Entry<String, JsonElement> e : o.getAsJsonObject("params").entrySet()) {
                out.put(e.getKey(), e.getValue().isJsonPrimitive() ? e.getValue().getAsString() : e.getValue().toString());
            }
        }
        return out;
    }

    private static JsonObject obj(JsonObject o, String key) {
        if (!o.has(key) || !o.get(key).isJsonObject()) {
            throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "missing object field: " + key);
        }
        return o.getAsJsonObject(key);
    }

    private static JsonArray arr(JsonObject o, String key) {
        if (!o.has(key) || !o.get(key).isJsonArray()) {
            throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "missing array field: " + key);
        }
        return o.getAsJsonArray(key);
    }

    private static String str(JsonObject o, String key) {
        if (!o.has(key) || !o.get(key).isJsonPrimitive()) {
            throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "missing string field: " + key);
        }
        return o.get(key).getAsString();
    }

    private static int intVal(JsonObject o, String key) {
        if (!o.has(key) || !o.get(key).isJsonPrimitive()) {
            throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "missing int field: " + key);
        }
        return o.get(key).getAsInt();
    }

    private static long longVal(JsonObject o, String key) {
        if (!o.has(key) || !o.get(key).isJsonPrimitive()) {
            throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "missing long field: " + key);
        }
        return o.get(key).getAsLong();
    }

    private static double dblVal(JsonObject o, String key) {
        if (!o.has(key) || !o.get(key).isJsonPrimitive()) {
            throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "missing number field: " + key);
        }
        return o.get(key).getAsDouble();
    }
}
