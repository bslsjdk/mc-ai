package io.mcai.task;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import io.geopath3d.api.MovementMode;
import io.geopath3d.api.goal.GoalSpec;
import io.geopath3d.program.Condition;
import io.geopath3d.program.ConditionEvaluator;
import io.mcai.geopath.GeoPathTaskSession;

import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Deque;
import java.util.LinkedHashMap;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;

/** Mixed AST for navigation + action nodes (Stage 7). Pure navigation programs keep using GeoPathTaskSession. */
public final class ActionProgram {
    public static final int MAX_NODES = 512;
    public static final int MAX_DEPTH = 64;
    public static final long DEFAULT_ACTION_TIMEOUT_MS = 15_000L;

    public interface Node { }
    public record Seq(List<Node> steps) implements Node { }
    public record Move(MovementMode mode, GoalSpec goal) implements Node { }
    public record Wait(int ticks) implements Node { }
    public record LookAt(float yaw, float pitch) implements Node { }
    public record Loop(int maxIterations, Condition until, Node body) implements Node { }
    public record NestedLoop(int maxOuter, int maxInner, Condition until, Node body) implements Node { }
    public record Cond(Condition condition, Node then, Node otherwise) implements Node { }
    public record Retry(int maxAttempts, Node body) implements Node { }
    public record Fallback(List<Node> alts) implements Node { }
    public record Sub(String name) implements Node { }
    public record Stop() implements Node { }
    public record SelectSlot(int slot) implements Node { }
    public record BreakBlock(int x, int y, int z, String face, long timeoutMs) implements Node { }
    public record PlaceBlock(int x, int y, int z, String block, String face, Integer slot, long timeoutMs) implements Node { }
    public record UseItem(String item, String hand, int holdTicks, boolean allowUnverified, long timeoutMs) implements Node { }
    public record InteractEntity(Long entityId, String entityType, String hand, JsonObject expect,
                                 boolean allowUnverified, long timeoutMs) implements Node { }
    public record DropItem(String item, Integer slot, boolean fullStack, long timeoutMs) implements Node { }
    public record AttackEntity(Long entityId, String entityType, long timeoutMs) implements Node { }
    public record UseBlock(int x, int y, int z, String face, String hand, long timeoutMs) implements Node { }
    public record OpenInventory() implements Node { }
    public record CloseScreen() implements Node { }
    public record ClickSlot(int slot, int button, String clickType, long timeoutMs) implements Node { }
    public record MoveItem(int fromSlot, int toSlot, int button, long timeoutMs) implements Node { }
    public record EquipItem(int slot, int armorSlot, int button, long timeoutMs) implements Node { }

    private final Node root;
    private final Map<String, Node> subs;
    public final boolean hasActions;

    /** True when every action is a screen/container-safe operation (no Move/LookAt/unsafe action). */
    public boolean screenSafe() {
        boolean[] anyAction = {false};
        return scanScreenSafe(root, anyAction, subs, 0) && anyAction[0];
    }

    private static boolean scanScreenSafe(Node n, boolean[] anyAction, Map<String, Node> subs, int depth) {
        if (depth > 128) return false;
        if (n instanceof Seq s) {
            for (Node c : s.steps()) if (!scanScreenSafe(c, anyAction, subs, depth + 1)) return false;
            return true;
        }
        if (n instanceof Loop l) return scanScreenSafe(l.body(), anyAction, subs, depth + 1);
        if (n instanceof NestedLoop nl) return scanScreenSafe(nl.body(), anyAction, subs, depth + 1);
        if (n instanceof Cond c) {
            return scanScreenSafe(c.then(), anyAction, subs, depth + 1)
                    && (c.otherwise() == null || scanScreenSafe(c.otherwise(), anyAction, subs, depth + 1));
        }
        if (n instanceof Retry r) return scanScreenSafe(r.body(), anyAction, subs, depth + 1);
        if (n instanceof Fallback f) {
            for (Node c : f.alts()) if (!scanScreenSafe(c, anyAction, subs, depth + 1)) return false;
            return true;
        }
        if (n instanceof Sub sub) {
            Node body = subs.get(sub.name());
            return body != null && scanScreenSafe(body, anyAction, subs, depth + 1);
        }
        if (n instanceof OpenInventory || n instanceof CloseScreen || n instanceof ClickSlot
                || n instanceof MoveItem || n instanceof EquipItem) {
            anyAction[0] = true;
            return true;
        }
        if (n instanceof Wait || n instanceof Stop) return true;
        // Any other node (Move/LookAt/SelectSlot/Break/Place/Use/Interact/Drop or unknown) is not safe while a screen is open.
        return false;
    }

    private ActionProgram(Node root, Map<String, Node> subs, boolean hasActions) {
        this.root = root;
        this.subs = subs;
        this.hasActions = hasActions;
    }

    public Node root() { return root; }
    public Map<String, Node> subs() { return subs; }

    public static boolean containsAction(JsonObject program) {
        return program != null && program.toString().contains("\"type\"") && scanActions(program);
    }

    private static boolean scanActions(JsonElement e) {
        if (e.isJsonObject()) {
            JsonObject o = e.getAsJsonObject();
            if (o.has("type") && o.get("type").isJsonPrimitive()) {
                String t = o.get("type").getAsString();
                if (isActionType(t)) return true;
            }
            for (Map.Entry<String, JsonElement> en : o.entrySet()) {
                if (scanActions(en.getValue())) return true;
            }
        } else if (e.isJsonArray()) {
            for (JsonElement c : e.getAsJsonArray()) if (scanActions(c)) return true;
        }
        return false;
    }

    private static boolean isActionType(String raw) {
        return switch (raw.toUpperCase(java.util.Locale.ROOT)) {
            case "SELECT_SLOT", "BREAK_BLOCK", "PLACE_BLOCK", "USE_ITEM", "INTERACT_ENTITY", "DROP_ITEM",
                 "OPEN_INVENTORY", "CLOSE_SCREEN", "CLICK_SLOT", "MOVE_ITEM", "EQUIP_ITEM", "ATTACK_ENTITY",
                 "USE_BLOCK" -> true;
            default -> false;
        };
    }

    public static ActionProgram parse(JsonObject program) {
        if (program == null) throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "program required");
        JsonElement rootEl = program.has("root") ? program.get("root") : (program.has("type") ? program : null);
        if (rootEl == null || !rootEl.isJsonObject()) {
            throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "program.root object required");
        }
        Parser p = new Parser();
        Node root = p.node(rootEl.getAsJsonObject(), 0);
        Map<String, Node> subs = new LinkedHashMap<>();
        if (program.has("subroutines")) {
            if (!program.get("subroutines").isJsonObject()) {
                throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "program.subroutines must be an object");
            }
            for (Map.Entry<String, JsonElement> en : program.getAsJsonObject("subroutines").entrySet()) {
                if (en.getKey().isBlank()) throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "subroutine name empty");
                if (subs.size() >= 32) throw new TaskException(TaskErrorCode.PROGRAM_INVALID, "too many subroutines");
                if (!en.getValue().isJsonObject()) throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "subroutine must be object");
                subs.put(en.getKey(), p.node(en.getValue().getAsJsonObject(), 0));
            }
        }
        return new ActionProgram(root, subs, p.actions);
    }

    private static final class Parser {
        int nodes;
        boolean actions;
        Node node(JsonObject o, int depth) {
            if (depth > MAX_DEPTH) throw new TaskException(TaskErrorCode.PROGRAM_INVALID, "program depth exceeded", "max=" + MAX_DEPTH);
            if (++nodes > MAX_NODES) throw new TaskException(TaskErrorCode.PROGRAM_INVALID, "program node limit exceeded", "max=" + MAX_NODES);
            String type = TaskProgramParser.str(o, "type").toUpperCase(java.util.Locale.ROOT);
            return switch (type) {
                case "SEQUENCE" -> new Seq(nodes(o, "steps", depth));
                case "MOVE" -> new Move(TaskProgramParser.parseMode(TaskProgramParser.str(o, "mode")),
                        TaskProgramParser.parseGoal(TaskProgramParser.obj(o, "target")));
                case "WAIT" -> new Wait(TaskProgramParser.intVal(o, "ticks"));
                case "LOOK_AT" -> new LookAt((float) TaskProgramParser.dblVal(o, "yaw"), (float) TaskProgramParser.dblVal(o, "pitch"));
                case "LOOP" -> new Loop(TaskProgramParser.intVal(o, "maxIterations"),
                        o.has("until") && !o.get("until").isJsonNull() ? TaskProgramParser.parseCondition(TaskProgramParser.obj(o, "until"), depth + 1) : null,
                        node(TaskProgramParser.obj(o, "body"), depth + 1));
                case "NESTED_LOOP" -> new NestedLoop(TaskProgramParser.intVal(o, "maxOuterIterations"),
                        TaskProgramParser.intVal(o, "maxInnerIterations"),
                        o.has("until") && !o.get("until").isJsonNull() ? TaskProgramParser.parseCondition(TaskProgramParser.obj(o, "until"), depth + 1) : null,
                        node(TaskProgramParser.obj(o, "body"), depth + 1));
                case "CONDITIONAL" -> new Cond(TaskProgramParser.parseCondition(TaskProgramParser.obj(o, "condition"), depth + 1),
                        node(TaskProgramParser.obj(o, "then"), depth + 1),
                        o.has("else") && !o.get("else").isJsonNull() ? node(TaskProgramParser.obj(o, "else"), depth + 1) : null);
                case "RETRY" -> new Retry(TaskProgramParser.intVal(o, "maxAttempts"), node(TaskProgramParser.obj(o, "body"), depth + 1));
                case "FALLBACK" -> new Fallback(nodes(o, "alternatives", depth));
                case "SUBROUTINE", "SUBTASK" -> new Sub(TaskProgramParser.str(o, "name"));
                case "STOP" -> new Stop();
                case "SELECT_SLOT" -> {
                    actions = true;
                    int slot = TaskProgramParser.intVal(o, "slot");
                    if (slot < 0 || slot > 8) throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "slot out of range 0..8", "slot=" + slot);
                    yield new SelectSlot(slot);
                }
                case "BREAK_BLOCK" -> {
                    actions = true;
                    JsonObject pos = TaskProgramParser.obj(o, "position");
                    String face = o.has("face") ? TaskProgramParser.str(o, "face").toUpperCase(java.util.Locale.ROOT) : "";
                    checkFace(face);
                    yield new BreakBlock(TaskProgramParser.intVal(pos, "x"), TaskProgramParser.intVal(pos, "y"),
                            TaskProgramParser.intVal(pos, "z"), face, optTimeout(o));
                }
                case "PLACE_BLOCK" -> {
                    actions = true;
                    JsonObject pos = TaskProgramParser.obj(o, "position");
                    String block = TaskProgramParser.str(o, "block");
                    if (block.isBlank()) throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "block required");
                    String face = o.has("face") ? TaskProgramParser.str(o, "face").toUpperCase(java.util.Locale.ROOT) : "UP";
                    checkFace(face);
                    Integer slot = null;
                    if (o.has("slot")) {
                        slot = TaskProgramParser.intVal(o, "slot");
                        if (slot < 0 || slot > 8) throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "slot out of range 0..8");
                    }
                    yield new PlaceBlock(TaskProgramParser.intVal(pos, "x"), TaskProgramParser.intVal(pos, "y"),
                            TaskProgramParser.intVal(pos, "z"), block, face, slot, optTimeout(o));
                }
                case "USE_ITEM" -> {
                    actions = true;
                    String item = TaskProgramParser.str(o, "item");
                    if (item.isBlank()) throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "item required");
                    String hand = hand(o);
                    int hold = o.has("holdTicks") ? TaskProgramParser.intVal(o, "holdTicks") : 1;
                    if (hold < 1 || hold > 200) throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "holdTicks out of range 1..200");
                    yield new UseItem(item, hand, hold, bool(o, "allowUnverified"), optTimeout(o));
                }
                case "DROP_ITEM" -> {
                    actions = true;
                    String item = TaskProgramParser.str(o, "item");
                    if (item.isBlank()) throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "item required");
                    Integer slot = null;
                    if (o.has("slot")) {
                        slot = TaskProgramParser.intVal(o, "slot");
                        if (slot < 0 || slot > 8) throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "slot out of range 0..8");
                    }
                    yield new DropItem(item, slot, bool(o, "fullStack"), optTimeout(o));
                }
                case "USE_BLOCK" -> {
                    actions = true;
                    JsonObject pos = TaskProgramParser.obj(o, "position");
                    String face = o.has("face") ? TaskProgramParser.str(o, "face").toUpperCase(java.util.Locale.ROOT) : "UP";
                    checkFace(face);
                    yield new UseBlock(TaskProgramParser.intVal(pos, "x"), TaskProgramParser.intVal(pos, "y"),
                            TaskProgramParser.intVal(pos, "z"), face, hand(o), optTimeout(o));
                }
                case "ATTACK_ENTITY" -> {
                    actions = true;
                    Long id = o.has("entityId") ? TaskProgramParser.longVal(o, "entityId") : null;
                    String etype = o.has("entityType") ? TaskProgramParser.str(o, "entityType") : "";
                    if (id == null && etype.isBlank()) throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "entityId or entityType required");
                    if (id != null && id < 0) throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "entityId must be >= 0");
                    yield new AttackEntity(id, etype, optTimeout(o));
                }
                case "OPEN_INVENTORY" -> { actions = true; yield new OpenInventory(); }
                case "CLOSE_SCREEN" -> { actions = true; yield new CloseScreen(); }
                case "CLICK_SLOT" -> {
                    actions = true;
                    int slot = TaskProgramParser.intVal(o, "slot");
                    if (slot < 0 || slot > 255) throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "slot out of range 0..255");
                    int button = o.has("button") ? TaskProgramParser.intVal(o, "button") : 0;
                    if (button < 0 || button > 8) throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "button out of range 0..8");
                    String clickType = o.has("clickType") ? TaskProgramParser.str(o, "clickType").toUpperCase(java.util.Locale.ROOT) : "PICKUP";
                    if (!List.of("PICKUP", "QUICK_MOVE", "SWAP", "THROW", "QUICK_CRAFT", "PICKUP_ALL", "CLONE").contains(clickType)) {
                        throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "unsupported clickType", clickType);
                    }
                    yield new ClickSlot(slot, button, clickType, optTimeout(o));
                }
                case "MOVE_ITEM" -> {
                    actions = true;
                    int from = TaskProgramParser.intVal(o, "fromSlot"), to = TaskProgramParser.intVal(o, "toSlot");
                    if (from < 0 || from > 255 || to < 0 || to > 255) throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "slot out of range 0..255");
                    int button = o.has("button") ? TaskProgramParser.intVal(o, "button") : 0;
                    if (button < 0 || button > 8) throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "button out of range 0..8");
                    yield new MoveItem(from, to, button, optTimeout(o));
                }
                case "EQUIP_ITEM" -> {
                    actions = true;
                    int slot = TaskProgramParser.intVal(o, "slot");
                    int armorSlot = TaskProgramParser.intVal(o, "armorSlot");
                    if (slot < 0 || slot > 255) throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "slot out of range 0..255");
                    if (armorSlot < 0 || armorSlot > 255) throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "armorSlot out of range 0..255");
                    int button = o.has("button") ? TaskProgramParser.intVal(o, "button") : 0;
                    if (button < 0 || button > 8) throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "button out of range 0..8");
                    yield new EquipItem(slot, armorSlot, button, optTimeout(o));
                }
                case "INTERACT_ENTITY" -> {
                    actions = true;
                    Long id = o.has("entityId") ? TaskProgramParser.longVal(o, "entityId") : null;
                    String etype = o.has("entityType") ? TaskProgramParser.str(o, "entityType") : "";
                    if (id == null && etype.isBlank()) throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "entityId or entityType required");
                    if (id != null && id < 0) throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "entityId must be >= 0");
                    String hand = hand(o);
                    JsonObject expect = null;
                    if (o.has("expect") && !o.get("expect").isJsonNull()) {
                        if (!o.get("expect").isJsonObject()) throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "expect must be object");
                        expect = o.getAsJsonObject("expect").deepCopy();
                        validateExpect(expect);
                    }
                    yield new InteractEntity(id, etype, hand, expect, bool(o, "allowUnverified"), optTimeout(o));
                }
                default -> throw new TaskException(TaskErrorCode.UNSUPPORTED_NODE, "unsupported program node: " + type, type);
            };
        }
        List<Node> nodes(JsonObject o, String key, int depth) {
            List<Node> out = new ArrayList<>();
            for (JsonElement e : TaskProgramParser.arr(o, key)) {
                if (!e.isJsonObject()) throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "node must be object");
                out.add(node(e.getAsJsonObject(), depth + 1));
            }
            return out;
        }
        static long optTimeout(JsonObject o) {
            long t = o.has("timeoutMs") ? TaskProgramParser.longVal(o, "timeoutMs") : DEFAULT_ACTION_TIMEOUT_MS;
            if (t < 1 || t > 600_000L) throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "timeoutMs out of range 1..600000");
            return t;
        }
        static boolean bool(JsonObject o, String key) {
            if (!o.has(key)) return false;
            if (!o.get(key).isJsonPrimitive() || !o.get(key).getAsJsonPrimitive().isBoolean()) {
                throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, key + " must be boolean");
            }
            return o.get(key).getAsBoolean();
        }
        static String hand(JsonObject o) {
            String hand = o.has("hand") ? TaskProgramParser.str(o, "hand") : "main";
            if (!"main".equals(hand) && !"off".equals(hand)) {
                throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "hand must be main or off", hand);
            }
            return hand;
        }
        static void checkFace(String face) {
            if (!face.isEmpty() && !List.of("UP", "DOWN", "NORTH", "SOUTH", "EAST", "WEST").contains(face)) {
                throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "invalid face", face);
            }
        }
        static void validateExpect(JsonObject expect) {
            for (String k : List.of("itemGain", "itemLoss")) {
                if (!expect.has(k)) continue;
                if (!expect.get(k).isJsonObject()) throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, k + " must be object");
                for (Map.Entry<String, JsonElement> e : expect.getAsJsonObject(k).entrySet()) {
                    if (!e.getValue().isJsonPrimitive() || !e.getValue().getAsJsonPrimitive().isNumber()) {
                        throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, k + " count must be number");
                    }
                    if (e.getValue().getAsInt() <= 0) throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, k + " count must be > 0");
                }
            }
        }
    }

    public static final class Execution {
        public enum State { CREATED, RUNNING, PAUSED, COMPLETED, FAILED, CANCELLED }
        private interface Frame { String path(); }
        private final class SeqF implements Frame {
            final List<Node> steps; int idx; final String base; final String path;
            SeqF(List<Node> steps, String base) { this.steps = steps; this.base = base; this.path = base; }
            public String path() { return path; }
        }
        private final class LoopF implements Frame {
            final int max; final Condition until; final Node body; int iter; final String path;
            LoopF(int max, Condition until, Node body, String base) { this.max = max; this.until = until; this.body = body; this.path = base + "/Loop[" + 0 + "]"; }
            public String path() { return path; }
        }
        private final class NestedF implements Frame {
            final int maxO, maxI; final Condition until; final Node body; int o, i; final String path;
            NestedF(int maxO, int maxI, Condition until, Node body, String base) { this.maxO = maxO; this.maxI = maxI; this.until = until; this.body = body; this.path = base + "/NestedLoop"; }
            public String path() { return path; }
        }
        private final class RetryF implements Frame {
            final int max; final Node body; int attempts; boolean inBody; final String path;
            RetryF(int max, Node body, String base) { this.max = max; this.body = body; this.path = base + "/Retry[1]"; }
            public String path() { return path; }
        }
        private final class FallbackF implements Frame {
            final List<Node> alts; int idx; final String path;
            FallbackF(List<Node> alts, String base) { this.alts = alts; this.path = base + "/Fallback[0]"; }
            public String path() { return path; }
        }
        private final class SubF implements Frame {
            final String name; final int depth; final String path;
            SubF(String name, int depth, String base) { this.name = name; this.depth = depth; this.path = base + "/Subroutine[" + name + "]"; }
            public String path() { return path; }
        }
        private final class PrimF implements Frame {
            final Node node; final String path;
            long waitLeft = -1; boolean started; int lookTicks; String actionId = ""; String selectActionId = "";
            PrimF(Node node, String path) { this.node = node; this.path = path; }
            public String path() { return path; }
        }

        private final ActionRuntime runtime;
        private final String taskId;
        private ActionProgram program;
        private final Map<String, Node> subs;
        private final Deque<Frame> stack = new ArrayDeque<>();
        private State state = State.CREATED;
        private String detail = "";
        private String failureCode = "";
        private String failedStep = "";
        private int version;
        private long stepsCompleted;
        private long currentStepTicks;
        private long totalTicks;
        private String currentStep = "";
        private String currentStepPath = "";
        private ActionRuntime.Action lastAction;
        private boolean hostReleased;
        private final Set<String> ambiguousSignatures = new LinkedHashSet<>();

        public Execution(ActionRuntime runtime, String taskId, ActionProgram program) {
            this.runtime = runtime;
            this.taskId = taskId;
            this.program = program;
            this.subs = program.subs();
            reset();
        }

        private void reset() {
            stack.clear();
            stack.push(new SeqF(List.of(program.root()), ""));
            stepsCompleted = 0;
            currentStepTicks = 0;
            currentStep = "";
            currentStepPath = "";
            hostReleased = false;
            ambiguousSignatures.clear();
        }

        public State state() { return state; }
        public String detail() { return detail; }
        public String failureCode() { return failureCode; }
        public String failedStep() { return failedStep; }
        public int version() { return version; }
        public long stepsCompleted() { return stepsCompleted; }
        public long currentStepTicks() { return currentStepTicks; }
        public int stackDepth() { return stack.size(); }
        public String currentStep() { return currentStep; }
        public String currentStepPath() { return currentStepPath; }
        public ActionRuntime.Action lastAction() { return lastAction; }

        public boolean start() {
            if (state != State.CREATED) return false;
            state = State.RUNNING;
            return true;
        }

        public boolean pause(GeoPathTaskSession.Host host) {
            if (state != State.RUNNING || runtime.hasInFlight(taskId)) return false;
            state = State.PAUSED;
            host.releaseInput();
            hostReleased = true;
            return true;
        }

        public boolean resume() {
            if (state != State.PAUSED) return false;
            state = State.RUNNING;
            return true;
        }

        public boolean cancel(GeoPathTaskSession.Host host) {
            if (state == State.COMPLETED || state == State.FAILED || state == State.CANCELLED) return false;
            state = State.CANCELLED;
            detail = "cancelled";
            stack.clear();
            runtime.cancelTask(taskId, System.currentTimeMillis());
            host.releaseInput();
            return true;
        }

        public boolean modify(ActionProgram modified, int expectedVersion, GeoPathTaskSession.Host host) {
            if (modified == null) return false;
            if (state == State.COMPLETED || state == State.FAILED || state == State.CANCELLED) return false;
            if (expectedVersion != version) return false;
            if (runtime.hasInFlight(taskId)) return false;
            boolean wasPaused = state == State.PAUSED;
            this.program = modified;
            this.version++;
            reset();
            state = wasPaused ? State.PAUSED : State.RUNNING;
            host.releaseInput();
            return true;
        }

        public Result tick(GeoPathTaskSession.Host host, long nowMs) {
            if (state == State.CREATED) state = State.RUNNING;
            if (state != State.RUNNING) {
                return new Result(state, detail, failureCode, failedStep, version);
            }
            totalTicks++;
            try {
                while (true) {
                    Frame top = stack.peek();
                    if (top == null) { state = State.COMPLETED; detail = "program complete"; currentStep = "COMPLETED"; return result(); }
                    if (top instanceof SeqF seq) {
                        if (seq.idx >= seq.steps.size()) { stack.pop(); continue; }
                        Node child = seq.steps.get(seq.idx++);
                        String childPath = seq.path.isEmpty() ? childLabel(child, 0) : seq.path + "/" + childLabel(child, seq.idx);
                        stack.push(new PrimF(child, childPath));
                        continue;
                    }
                    if (top instanceof LoopF loop) {
                        if (loop.until != null && ConditionEvaluator.evaluate(loop.until, host.state())) { stack.pop(); continue; }
                        if (loop.iter >= loop.max) { stack.pop(); continue; }
                        loop.iter++;
                        stack.push(new PrimF(loop.body, loop.path));
                        continue;
                    }
                    if (top instanceof NestedF n) {
                        if (n.until != null && ConditionEvaluator.evaluate(n.until, host.state())) { stack.pop(); continue; }
                        if (n.i < n.maxI) { n.i++; stack.push(new PrimF(n.body, n.path)); continue; }
                        n.i = 0; n.o++;
                        if (n.o >= n.maxO) { stack.pop(); continue; }
                        continue;
                    }
                    if (top instanceof RetryF r) {
                        if (r.attempts >= r.max) { stack.pop(); continue; }
                        r.attempts++;
                        r.inBody = true;
                        stack.push(new PrimF(r.body, r.path));
                        continue;
                    }
                    if (top instanceof FallbackF f) {
                        if (f.idx >= f.alts.size()) { stack.pop(); continue; }
                        Node alt = f.alts.get(f.idx++);
                        stack.push(new PrimF(alt, f.path));
                        continue;
                    }
                    if (top instanceof SubF s) {
                        stack.pop();
                        Node body = subs.get(s.name);
                        if (body == null) { fail("unknown subroutine: " + s.name, TaskErrorCode.PROGRAM_INVALID.name()); return result(); }
                        stack.push(new PrimF(body, s.path + "/" + childLabel(body, 0)));
                        continue;
                    }
                    PrimF prim = (PrimF) top;
                    currentStep = childLabel(prim.node, 0);
                    currentStepPath = prim.path;
                    if (prim.node instanceof Seq nested) {
                        stack.pop();
                        stack.push(new SeqF(nested.steps(), prim.path));
                        continue;
                    }
                    if (prim.node instanceof Loop loop2) {
                        stack.pop();
                        stack.push(new LoopF(loop2.maxIterations(), loop2.until(), loop2.body(), prim.path));
                        continue;
                    }
                    if (prim.node instanceof NestedLoop nl) {
                        stack.pop();
                        stack.push(new NestedF(nl.maxOuter(), nl.maxInner(), nl.until(), nl.body(), prim.path));
                        continue;
                    }
                    if (prim.node instanceof Cond c) {
                        stack.pop();
                        Node chosen = ConditionEvaluator.evaluate(c.condition(), host.state()) ? c.then() : c.otherwise();
                        if (chosen != null) stack.push(new PrimF(chosen, prim.path));
                        continue;
                    }
                    if (prim.node instanceof Retry r2) {
                        stack.pop();
                        stack.push(new RetryF(r2.maxAttempts(), r2.body(), prim.path));
                        continue;
                    }
                    if (prim.node instanceof Fallback f2) {
                        stack.pop();
                        stack.push(new FallbackF(f2.alts(), prim.path));
                        continue;
                    }
                    if (prim.node instanceof Sub s2) {
                        stack.pop();
                        stack.push(new SubF(s2.name(), 0, prim.path));
                        continue;
                    }
                    if (prim.node instanceof Stop) {
                        state = State.COMPLETED;
                        detail = "stop";
                        currentStep = "COMPLETED";
                        return result();
                    }
                    // primitive execution
                    StepOutcome out = step(prim, host, nowMs);
                    if (out == StepOutcome.WAIT) {
                        currentStepTicks++;
                        return result();
                    }
                    currentStepTicks = 0;
                    if (out == StepOutcome.FAIL) {
                        if (propagateFailure(prim.path)) continue;
                        return result();
                    }
                    // DONE
                    stack.pop();
                    stepsCompleted++;
                    // successful alternative/retry body pops enclosing Fallback/Retry frames
                    while (stack.peek() instanceof FallbackF || stack.peek() instanceof RetryF) {
                        stack.pop();
                    }
                }
            } catch (RuntimeException e) {
                detail = "executor error: " + e;
                failureCode = TaskErrorCode.EXECUTOR_ERROR.name();
                failedStep = currentStepPath;
                state = State.FAILED;
                return result();
            }
        }

        private enum StepOutcome { WAIT, DONE, FAIL }

        private StepOutcome step(PrimF prim, GeoPathTaskSession.Host host, long nowMs) {
            Node n = prim.node;
            if (n instanceof Wait w) {
                if (!prim.started) { prim.started = true; prim.waitLeft = w.ticks(); }
                if (prim.waitLeft <= 0) return StepOutcome.DONE;
                prim.waitLeft--;
                currentStep = childLabel(n, 0);
                return prim.waitLeft <= 0 ? StepOutcome.DONE : StepOutcome.WAIT;
            }
            if (n instanceof Move m) {
                GeoPathTaskSession.MoveStatus st = host.move(m.goal(), m.mode(), totalTicks);
                if (st == GeoPathTaskSession.MoveStatus.ARRIVED) return StepOutcome.DONE;
                if (st == GeoPathTaskSession.MoveStatus.FAILED) { fail("move failed", TaskErrorCode.ACTION_FAILED.name()); return StepOutcome.FAIL; }
                return StepOutcome.WAIT;
            }
            if (n instanceof LookAt l) {
                if (!prim.started) { prim.started = true; host.lookAt(l.yaw(), l.pitch()); }
                if (host.lookSettled(l.yaw(), l.pitch())) return StepOutcome.DONE;
                if (++prim.lookTicks > 60) { fail("look timeout", TaskErrorCode.ACTION_TIMEOUT.name()); return StepOutcome.FAIL; }
                return StepOutcome.WAIT;
            }
            if (n instanceof SelectSlot s) {
                return runAction(prim, "select_slot", json("slot", s.slot()), ActionProgram.DEFAULT_ACTION_TIMEOUT_MS, nowMs);
            }
            if (n instanceof BreakBlock b) {
                JsonObject p = new JsonObject();
                p.add("position", pos(b.x(), b.y(), b.z()));
                if (!b.face().isEmpty()) p.addProperty("face", b.face());
                return runAction(prim, "break_block", p, b.timeoutMs(), nowMs);
            }
            if (n instanceof PlaceBlock pb) {
                if (pb.slot() != null && prim.selectActionId.isEmpty()) {
                    StepOutcome sel = runAction(prim, "select_slot", json("slot", pb.slot()), pb.timeoutMs(), nowMs, true);
                    if (sel != StepOutcome.DONE) return sel;
                    prim.selectActionId = "done";
                }
                JsonObject p = new JsonObject();
                p.add("position", pos(pb.x(), pb.y(), pb.z()));
                p.addProperty("block", pb.block());
                p.addProperty("face", pb.face());
                return runAction(prim, "place_block", p, pb.timeoutMs(), nowMs);
            }
            if (n instanceof UseItem ui) {
                JsonObject p = new JsonObject();
                p.addProperty("item", ui.item());
                p.addProperty("hand", ui.hand());
                p.addProperty("holdTicks", ui.holdTicks());
                p.addProperty("allowUnverified", ui.allowUnverified());
                return runAction(prim, "use_item", p, ui.timeoutMs(), nowMs);
            }
            if (n instanceof UseBlock ub) {
                JsonObject p = new JsonObject();
                p.add("position", pos(ub.x(), ub.y(), ub.z()));
                p.addProperty("face", ub.face()); p.addProperty("hand", ub.hand());
                return runAction(prim, "use_block", p, ub.timeoutMs(), nowMs);
            }
            if (n instanceof AttackEntity ae) {
                JsonObject p = new JsonObject();
                if (ae.entityId() != null) p.addProperty("entityId", ae.entityId());
                else p.addProperty("entityType", ae.entityType());
                return runAction(prim, "attack_entity", p, ae.timeoutMs(), nowMs);
            }
            if (n instanceof OpenInventory) return runAction(prim, "open_inventory", new JsonObject(), ActionProgram.DEFAULT_ACTION_TIMEOUT_MS, nowMs);
            if (n instanceof CloseScreen) return runAction(prim, "close_screen", new JsonObject(), ActionProgram.DEFAULT_ACTION_TIMEOUT_MS, nowMs);
            if (n instanceof ClickSlot cs) {
                JsonObject p = new JsonObject();
                p.addProperty("slot", cs.slot()); p.addProperty("button", cs.button()); p.addProperty("clickType", cs.clickType());
                return runAction(prim, "click_slot", p, cs.timeoutMs(), nowMs);
            }
            if (n instanceof MoveItem mi) {
                JsonObject p = new JsonObject();
                p.addProperty("fromSlot", mi.fromSlot()); p.addProperty("toSlot", mi.toSlot()); p.addProperty("button", mi.button());
                return runAction(prim, "move_item", p, mi.timeoutMs(), nowMs);
            }
            if (n instanceof EquipItem ei) {
                JsonObject p = new JsonObject();
                p.addProperty("slot", ei.slot()); p.addProperty("armorSlot", ei.armorSlot()); p.addProperty("button", ei.button());
                return runAction(prim, "equip_item", p, ei.timeoutMs(), nowMs);
            }
            if (n instanceof DropItem di) {
                JsonObject p = new JsonObject();
                p.addProperty("item", di.item());
                if (di.slot() != null) p.addProperty("slot", di.slot());
                p.addProperty("fullStack", di.fullStack());
                return runAction(prim, "drop_item", p, di.timeoutMs(), nowMs);
            }
            if (n instanceof InteractEntity ie) {
                JsonObject p = new JsonObject();
                if (ie.entityId() != null) p.addProperty("entityId", ie.entityId());
                else p.addProperty("entityType", ie.entityType());
                p.addProperty("hand", ie.hand());
                if (ie.expect() != null) p.add("expect", ie.expect());
                p.addProperty("allowUnverified", ie.allowUnverified());
                return runAction(prim, "interact_entity", p, ie.timeoutMs(), nowMs);
            }
            throw new IllegalStateException("unknown node " + n);
        }

        private StepOutcome runAction(PrimF prim, String op, JsonObject params, long timeoutMs, long nowMs) {
            return runAction(prim, op, params, timeoutMs, nowMs, false);
        }

        private StepOutcome runAction(PrimF prim, String op, JsonObject params, long timeoutMs, long nowMs, boolean slotOnly) {
            String aid = slotOnly ? prim.selectActionId : prim.actionId;
            if (aid == null || aid.isEmpty()) {
                String signature = op + "|" + params;
                if (!"select_slot".equals(op) && ambiguousSignatures.contains(signature)) {
                    fail("non-idempotent action already attempted with an ambiguous outcome; replan required",
                            TaskErrorCode.NON_IDEMPOTENT_RETRY.name());
                    return StepOutcome.FAIL;
                }
                ActionRuntime.Action a = runtime.start(taskId, version, op, params, timeoutMs, nowMs);
                aid = a.actionId;
                if (slotOnly) prim.selectActionId = aid; else prim.actionId = aid;
                lastAction = a;
                return StepOutcome.WAIT;
            }
            ActionRuntime.Action a = runtime.get(aid);
            if (a == null) { fail("action result lost", TaskErrorCode.ACTION_NOT_FOUND.name()); return StepOutcome.FAIL; }
            lastAction = a;
            if (!a.terminal()) return StepOutcome.WAIT;
            if (a.state == ActionRuntime.State.COMPLETED) {
                if (slotOnly) prim.selectActionId = "";
                else prim.actionId = "";
                return StepOutcome.DONE;
            }
            String signature = op + "|" + params;
            if (!"select_slot".equals(op) && (a.state == ActionRuntime.State.FAILED
                    || a.state == ActionRuntime.State.TIMEOUT || a.state == ActionRuntime.State.CANCELLED)) {
                // Side effects may already have happened (timeout/mismatch/verification failure/agent
                // failure): never silently repeat the same mutating action in a Retry/Fallback.
                ambiguousSignatures.add(signature);
            }
            fail(a.errorMessage.isBlank() ? a.state.name() : a.errorMessage,
                    a.errorCode.isBlank() ? a.state.name() : a.errorCode);
            return StepOutcome.FAIL;
        }

        private boolean propagateFailure(String path) {
            failedStep = path;
            while (!stack.isEmpty()) {
                Frame top = stack.peek();
                if (top instanceof RetryF r) {
                    if (r.attempts < r.max) {
                        r.attempts++;
                        stack.push(new PrimF(r.body, r.path));
                        state = State.RUNNING;
                        return true;
                    }
                    stack.pop();
                    continue;
                }
                if (top instanceof FallbackF f) {
                    if (f.idx < f.alts.size()) {
                        stack.push(new PrimF(f.alts.get(f.idx++), f.path));
                        state = State.RUNNING;
                        return true;
                    }
                    stack.pop();
                    continue;
                }
                stack.pop();
            }
            state = State.FAILED;
            if (failureCode.isBlank()) failureCode = TaskErrorCode.ACTION_FAILED.name();
            if (detail.isBlank()) detail = "action failed";
            return false;
        }

        private void fail(String message, String code) {
            detail = message == null ? "" : message;
            failureCode = code == null ? "" : code;
            failedStep = currentStepPath;
            state = State.FAILED;
        }

        private Result result() {
            return new Result(state, detail, failureCode, failedStep, version);
        }

        private static JsonObject pos(int x, int y, int z) {
            JsonObject p = new JsonObject();
            p.addProperty("x", x); p.addProperty("y", y); p.addProperty("z", z);
            return p;
        }
        private static JsonObject json(String key, int value) {
            JsonObject o = new JsonObject(); o.addProperty(key, value); return o;
        }
        private static String childLabel(Node n, int idx) {
            if (n instanceof Seq s) return "Sequence[" + s.steps().size() + "]";
            if (n instanceof Move) return "Move";
            if (n instanceof Wait w) return "Wait(" + w.ticks() + ")";
            if (n instanceof LookAt l) return "LookAt(" + l.yaw() + "," + l.pitch() + ")";
            if (n instanceof Loop) return "Loop";
            if (n instanceof NestedLoop) return "NestedLoop";
            if (n instanceof Cond) return "Conditional";
            if (n instanceof Retry) return "Retry";
            if (n instanceof Fallback) return "Fallback";
            if (n instanceof Sub s) return "Subroutine[" + s.name() + "]";
            if (n instanceof Stop) return "Stop";
            if (n instanceof SelectSlot s) return "SelectSlot(" + s.slot() + ")";
            if (n instanceof BreakBlock b) return "BreakBlock(" + b.x() + "," + b.y() + "," + b.z() + ")";
            if (n instanceof PlaceBlock p) return "PlaceBlock(" + p.x() + "," + p.y() + "," + p.z() + "," + p.block() + ")";
            if (n instanceof UseItem u) return "UseItem(" + u.item() + ")";
            if (n instanceof InteractEntity i) return "InteractEntity(" + (i.entityId() == null ? i.entityType() : i.entityId()) + ")";
            return n.getClass().getSimpleName();
        }

        public record Result(State state, String detail, String failureCode, String failedStep, int version) { }
    }
}
