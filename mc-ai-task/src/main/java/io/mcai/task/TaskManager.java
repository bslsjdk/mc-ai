package io.mcai.task;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonNull;
import com.google.gson.JsonObject;
import io.geopath3d.program.ProgramCompiler;
import io.mcai.bridge.protocol.PlayerState;
import io.mcai.geopath.GeoPathTaskSession;

import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Comparator;
import java.util.Deque;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/** Pure synchronous task manager: no per-task threads, advanced by the service tick loop. */
public final class TaskManager {
    public static final String PROTOCOL_VERSION = "1.0";
    public static final long DEFAULT_TIMEOUT_MS = 120_000L;

    public enum TaskState { CREATED, QUEUED, RUNNING, PAUSED, COMPLETED, FAILED, CANCELLED, TIMEOUT }

    /** Host abstraction; production adapter wraps GeoPathTaskBridgeHost. */
    public interface TaskHost extends GeoPathTaskSession.Host {
        default PlayerState lastState() { return null; }
        default boolean controllable() {
            PlayerState s = lastState();
            return s == null || s.controllable();
        }
        default boolean blocksReady() { return true; }
        default String note() { return ""; }
        default String clientId() { return "client"; }
        default String sessionId() { return "session"; }
        default String worldToken() { return ""; }
        default String dimension() { return ""; }
    }

    private static final class Task {
        final String taskId;
        final String requestId;
        final String idempotencyKey;
        final String clientId;
        final String sessionId;
        final String worldToken;
        final String dimension;
        final int priority;
        final long timeoutMs;
        final int stepTimeoutTicks;
        final long createdAtMs;
        ProgramCompiler.CompiledProgram program;
        GeoPathTaskSession session;
        ActionProgram actionProgram;
        ActionProgram.Execution actionExec;
        JsonObject lastActionResult;
        TaskState state = TaskState.CREATED;
        int programVersion;
        int sessionVersionBase;
        long feedbackSeq;
        long updatedAtMs;
        long startedAtMs = -1;
        long finishedAtMs = -1;
        long activeElapsedMs;
        long activeStartedMs = -1;
        long stepTicks;
        long totalTicks;
        String trail = "";
        String currentStep = "";
        long stepsCompleted;
        long currentStepTicks;
        int stackDepth;
        JsonObject lastResult;
        JsonObject error;
        String failedStep;
        boolean needReplan;

        Task(String taskId, String requestId, String idempotencyKey, String clientId, String sessionId,
             String worldToken, String dimension, int priority, long timeoutMs, int stepTimeoutTicks,
             long createdAtMs, ProgramCompiler.CompiledProgram program) {
            this.taskId = taskId;
            this.requestId = requestId;
            this.idempotencyKey = idempotencyKey;
            this.clientId = clientId;
            this.sessionId = sessionId;
            this.worldToken = worldToken;
            this.dimension = dimension;
            this.priority = priority;
            this.timeoutMs = timeoutMs;
            this.stepTimeoutTicks = stepTimeoutTicks;
            this.createdAtMs = createdAtMs;
            this.updatedAtMs = createdAtMs;
            this.program = program;
        }

        boolean terminal() {
            return state == TaskState.COMPLETED || state == TaskState.FAILED
                    || state == TaskState.CANCELLED || state == TaskState.TIMEOUT;
        }
    }

    private record IdemEntry(String payload, String taskId, String snapshotText, long expiresAtMs) {
    }

    private final TaskProgramParser parser;
    private final TaskHost host;
    private final ActionRuntime actions;
    private final int maxHistory;
    private final int maxTasks;
    private final long idempotencyTtlMs;
    private final long defaultTimeoutMs;
    private final int maxStepTicks;
    private final Map<String, Task> tasks = new LinkedHashMap<>();
    private final List<Task> queue = new ArrayList<>();
    private final Map<String, IdemEntry> idempotency = new LinkedHashMap<>();
    private static final int MAX_IDEMPOTENCY = 512;
    private Task active;
    private TaskState activeState = TaskState.CREATED;
    private long taskSequence;
    private long nowMs;
    private boolean connected = true;
    private long reconnectCount;
    private String clientId;
    private String sessionId;
    private String worldToken;
    private String dimension;

    public TaskManager(TaskProgramParser parser, TaskHost host) {
        this(parser, host, 32, 64, 600_000L, DEFAULT_TIMEOUT_MS, 0, msg -> { });
    }

    public TaskManager(TaskProgramParser parser, TaskHost host, int maxHistory, int maxTasks,
                       long idempotencyTtlMs, long defaultTimeoutMs, int maxStepTicks) {
        this(parser, host, maxHistory, maxTasks, idempotencyTtlMs, defaultTimeoutMs, maxStepTicks, msg -> { });
    }

    public TaskManager(TaskProgramParser parser, TaskHost host, int maxHistory, int maxTasks,
                       long idempotencyTtlMs, long defaultTimeoutMs, int maxStepTicks,
                       java.util.function.Consumer<JsonObject> actionSender) {
        this.parser = parser;
        this.host = host;
        this.actions = new ActionRuntime(actionSender);
        this.maxHistory = Math.max(1, maxHistory);
        this.maxTasks = Math.max(1, maxTasks);
        this.idempotencyTtlMs = Math.max(1, idempotencyTtlMs);
        this.defaultTimeoutMs = Math.max(1, defaultTimeoutMs);
        this.maxStepTicks = Math.max(0, maxStepTicks);
        this.clientId = host.clientId();
        this.sessionId = host.sessionId();
        this.worldToken = host.worldToken();
        this.dimension = host.dimension();
    }

    public void setNow(long nowMs) { this.nowMs = nowMs; }
    public long now() { return nowMs; }
    public boolean connected() { return connected; }
    public String activeTaskId() { return active == null ? null : active.taskId; }

    /** Rebind to a new live client/world session after reconnect or world change. */
    public void onSessionStarted(String clientId, String sessionId, String worldToken, String dimension) {
        this.clientId = clientId;
        this.sessionId = sessionId;
        this.worldToken = worldToken;
        this.dimension = dimension;
        if (!this.connected) reconnectCount++;
        this.connected = true;
        actions.invalidateSession();
    }

    public synchronized JsonObject submit(JsonObject params, long nowMs) {
        setNow(nowMs);
        expireIdempotency(nowMs);
        String requestId = requiredString(params, "requestId");
        String key = requiredString(params, "idempotencyKey");
        if (!connected) throw new TaskException(TaskErrorCode.CLIENT_DISCONNECTED, "client disconnected");
        if (clientId == null || clientId.isBlank() || sessionId == null || sessionId.isBlank()
                || worldToken == null || worldToken.isBlank() || dimension == null || dimension.isBlank()) {
            throw new TaskException(TaskErrorCode.NOT_READY, "session/world identity not ready",
                    "clientId=" + clientId + " sessionId=" + sessionId + " worldToken=" + worldToken + " dimension=" + dimension);
        }
        if (!params.has("program") || !params.get("program").isJsonObject()) {
            throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "program object required");
        }
        JsonObject program = params.getAsJsonObject("program");
        boolean actionMode = ActionProgram.containsAction(program);
        ActionProgram actionProgram = actionMode ? ActionProgram.parse(program) : null;
        // While a screen/container is open, normal movement/action tasks stay NOT_READY (Stage6 semantics),
        // but container/menu-only action programs (open/close/click/move/equip) may be submitted so an
        // external AI can drive the open menu; ActionRuntime releases input while the screen is open.
        boolean screenSafe = actionMode && actionProgram != null && actionProgram.screenSafe();
        if (!host.controllable() && !screenSafe) {
            throw new TaskException(TaskErrorCode.NOT_READY, "player not controllable (screen open)");
        }
        if (!host.blocksReady()) {
            throw new TaskException(TaskErrorCode.NOT_READY, "world blocks snapshot not ready after world/dimension change");
        }
        String reqClient = params.has("clientId") && !params.get("clientId").isJsonNull()
                ? params.get("clientId").getAsString() : clientId;
        if (reqClient == null || reqClient.isBlank()) reqClient = clientId;
        int priority = params.has("priority") ? params.get("priority").getAsInt() : 0;
        long timeoutMs = params.has("timeoutMs") ? params.get("timeoutMs").getAsLong() : defaultTimeoutMs;
        if (timeoutMs <= 0) throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "timeoutMs must be > 0");
        int stepTimeout = params.has("stepTimeoutTicks") ? params.get("stepTimeoutTicks").getAsInt()
                : maxStepTicks;
        if (stepTimeout < 0) throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "stepTimeoutTicks must be >= 0");
        String payload = payload(reqClient, priority, timeoutMs, stepTimeout, program);
        IdemEntry existing = idempotency.get(key);
        if (existing != null && existing.expiresAtMs > nowMs) {
            if (!existing.payload().equals(payload)) {
                throw new TaskException(TaskErrorCode.IDEMPOTENCY_CONFLICT, "idempotencyKey reused with a different payload", key);
            }
            Task task = tasks.get(existing.taskId());
            if (task != null) return snapshot(task);
            try {
                return com.google.gson.JsonParser.parseString(existing.snapshotText()).getAsJsonObject();
            } catch (RuntimeException e) {
                throw new TaskException(TaskErrorCode.INTERNAL_ERROR, "stored idempotent snapshot unreadable");
            }
        }
        ProgramCompiler.CompiledProgram compiled = actionMode ? null : parser.parse(program);
        long nonTerminal = (active != null ? 1 : 0) + queue.size();
        if (nonTerminal >= maxTasks) {
            throw new TaskException(TaskErrorCode.CONFLICT, "task capacity reached", "maxTasks=" + maxTasks);
        }
        String taskId = "t-" + (++taskSequence) + "-" + Long.toHexString(System.nanoTime() & 0xffffffL);
        Task task = new Task(taskId, requestId, key, reqClient, sessionId, worldToken, dimension,
                priority, timeoutMs, stepTimeout, nowMs, compiled);
        task.actionProgram = actionProgram;
        task.updatedAtMs = nowMs;
        tasks.put(taskId, task);
        task.feedbackSeq = 1;
        if (active == null) {
            startTask(task, nowMs);
        } else {
            task.state = TaskState.QUEUED;
            queue.add(task);
            queue.sort(Comparator.comparingInt((Task t) -> -t.priority).thenComparingLong(t -> t.createdAtMs));
        }
        idempotency.put(key, new IdemEntry(payload, taskId, snapshot(task).toString(), nowMs + idempotencyTtlMs));
        trimIdempotency();
        return snapshot(task);
    }

    public synchronized JsonObject get(String taskId) {
        return snapshot(require(taskId));
    }

    public synchronized JsonObject list(JsonObject params, long nowMs) {
        setNow(nowMs);
        String stateFilter = params != null && params.has("state") && !params.get("state").isJsonNull()
                ? params.get("state").getAsString() : null;
        boolean includeTerminal = params == null || !params.has("includeTerminal")
                || params.get("includeTerminal").getAsBoolean();
        JsonArray arr = new JsonArray();
        for (Task t : tasks.values()) {
            if (!includeTerminal && t.terminal()) continue;
            if (stateFilter != null && !t.state.name().equalsIgnoreCase(stateFilter)) continue;
            arr.add(snapshot(t));
        }
        JsonObject out = new JsonObject();
        out.add("tasks", arr);
        JsonArray q = new JsonArray();
        for (int i = 0; i < queue.size(); i++) {
            Task t = queue.get(i);
            if (t.state == TaskState.QUEUED) q.add(t.taskId);
        }
        out.add("queue", q);
        out.addProperty("total", arr.size());
        out.add("activeTaskId", active == null ? JsonNull.INSTANCE : new com.google.gson.JsonPrimitive(active.taskId));
        return out;
    }

    public synchronized JsonObject pause(String taskId, long nowMs) {
        setNow(nowMs);
        Task t = require(taskId);
        if (t.terminal()) throw new TaskException(TaskErrorCode.TASK_ALREADY_TERMINAL, "task already terminal", t.state.name());
        if (t == active && t.state == TaskState.RUNNING) {
            if (t.actionExec != null && actions.hasInFlight(t.taskId)) {
                throw new TaskException(TaskErrorCode.TASK_STATE_INVALID, "action in flight; cannot pause safely",
                        "actionId=" + (actions.activeForTask(t.taskId) == null ? "" : actions.activeForTask(t.taskId).actionId));
            }
            accumulateActive(t, nowMs);
            if (t.actionExec != null) {
                if (!t.actionExec.pause(host)) throw new TaskException(TaskErrorCode.TASK_STATE_INVALID, "cannot pause execution");
            } else {
                t.session.pause();
            }
            host.releaseInput();
            t.state = TaskState.PAUSED;
            t.needReplan = false;
            touch(t, nowMs);
            return snapshot(t);
        }
        throw new TaskException(TaskErrorCode.TASK_STATE_INVALID, "task is not running", t.state.name());
    }

    public synchronized JsonObject resume(String taskId, long nowMs) {
        setNow(nowMs);
        Task t = require(taskId);
        if (t.terminal()) throw new TaskException(TaskErrorCode.TASK_ALREADY_TERMINAL, "task already terminal", t.state.name());
        if (t != active && t.state == TaskState.QUEUED) throw new TaskException(TaskErrorCode.TASK_STATE_INVALID, "task is queued");
        if (t.state != TaskState.PAUSED) throw new TaskException(TaskErrorCode.TASK_STATE_INVALID, "task is not paused", t.state.name());
        if (t.actionExec != null) t.actionExec.resume(); else t.session.resume();
        t.state = TaskState.RUNNING;
        t.activeStartedMs = nowMs;
        t.needReplan = false;
        touch(t, nowMs);
        return snapshot(t);
    }

    public synchronized JsonObject cancel(String taskId, long nowMs) {
        setNow(nowMs);
        Task t = require(taskId);
        if (t.state == TaskState.CANCELLED) return snapshot(t);
        if (t.terminal()) throw new TaskException(TaskErrorCode.TASK_ALREADY_TERMINAL, "task already terminal", t.state.name());
        if (t == active) {
            if (t.state == TaskState.RUNNING) accumulateActive(t, nowMs);
            if (t.actionProgram != null) {
                if (t.actionExec != null) t.actionExec.cancel(host);
                actions.cancelTask(t.taskId, nowMs);
            } else {
                t.session.cancel();
            }
            host.releaseInput();
            finish(t, TaskState.CANCELLED, nowMs, null, null, null);
            active = null;
            activeState = TaskState.CREATED;
            startNext(nowMs);
        } else {
            queue.remove(t);
            finish(t, TaskState.CANCELLED, nowMs, null, null, null);
        }
        return snapshot(t);
    }

    public synchronized JsonObject modify(String taskId, JsonObject params, long nowMs) {
        setNow(nowMs);
        Task t = require(taskId);
        if (t.terminal()) throw new TaskException(TaskErrorCode.TASK_ALREADY_TERMINAL, "task already terminal", t.state.name());
        if (!params.has("expectedVersion") || !params.get("expectedVersion").isJsonPrimitive()) {
            throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "expectedVersion required");
        }
        int expectedVersion = params.get("expectedVersion").getAsInt();
        int currentVersion = t.programVersion;
        if (expectedVersion != currentVersion) {
            throw new TaskException(TaskErrorCode.STALE_VERSION, "stale program version",
                    "expected=" + expectedVersion + " current=" + currentVersion);
        }
        if (!params.has("program") || !params.get("program").isJsonObject()) {
            throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "program object required");
        }
        JsonObject newProgramJson = params.getAsJsonObject("program");
        boolean newActionMode = ActionProgram.containsAction(newProgramJson);
        if (t.actionProgram != null || newActionMode) {
            if (t.actionProgram == null || !newActionMode) {
                throw new TaskException(TaskErrorCode.TASK_STATE_INVALID, "cannot switch between navigation and action program modes");
            }
            ActionProgram newActionProgram = ActionProgram.parse(newProgramJson);
            if (actions.hasInFlight(t.taskId)) {
                throw new TaskException(TaskErrorCode.TASK_STATE_INVALID, "action in flight; cannot modify safely");
            }
            if (t == active && t.actionExec != null) {
                boolean wasPaused = t.state == TaskState.PAUSED;
                boolean ok = t.actionExec.modify(newActionProgram, expectedVersion, host);
                if (!ok) throw new TaskException(TaskErrorCode.STALE_VERSION, "action executor rejected modify");
                t.actionProgram = newActionProgram;
                t.programVersion = t.actionExec.version();
                t.state = wasPaused ? TaskState.PAUSED : TaskState.RUNNING;
                if (wasPaused) t.needReplan = false;
                t.currentStep = t.actionExec.currentStep();
                t.trail = t.actionExec.currentStepPath();
                touch(t, nowMs);
                return snapshot(t);
            }
            t.actionProgram = newActionProgram;
            t.programVersion = currentVersion + 1;
            touch(t, nowMs);
            return snapshot(t);
        }
        ProgramCompiler.CompiledProgram compiled = parser.parse(newProgramJson);
        if (t == active && t.session != null) {
            boolean wasPaused = t.state == TaskState.PAUSED;
            int sessionExpected = t.programVersion - t.sessionVersionBase;
            boolean ok = t.session.modify(compiled, sessionExpected);
            if (!ok) throw new TaskException(TaskErrorCode.STALE_VERSION, "session rejected modify", "expected=" + expectedVersion);
            t.program = compiled;
            t.programVersion = t.sessionVersionBase + t.session.version();
            if (wasPaused) {
                if (t.session.state() == GeoPathTaskSession.State.RUNNING) t.session.pause();
                t.state = TaskState.PAUSED;
            } else {
                t.state = TaskState.RUNNING;
                t.activeStartedMs = nowMs;
            }
            host.releaseInput();
            t.needReplan = false;
            t.stepTicks = 0;
            GeoPathTaskSession.Progress pr = t.session.progress();
            t.trail = pr.currentStepPath() == null ? "" : pr.currentStepPath();
            t.currentStep = pr.currentStep();
            touch(t, nowMs);
            return snapshot(t);
        }
        t.program = compiled;
        t.programVersion = currentVersion + 1;
        t.needReplan = false;
        touch(t, nowMs);
        return snapshot(t);
    }

    /** Returns result payload; non-terminal tasks carry complete=false and never fake success. */
    public synchronized JsonObject getResult(String taskId) {
        Task t = require(taskId);
        JsonObject out = snapshot(t);
        out.addProperty("complete", t.terminal());
        if (!t.terminal()) {
            out.addProperty("message", "task not terminal");
        }
        return out;
    }

    /** Wall-clock deadline check only; never advances the interpreter (called while idle). */
    public synchronized JsonObject checkTimeouts(long nowMs) {
        setNow(nowMs);
        actions.tick(nowMs);
        Task t = active;
        if (t == null || t.terminal() || t.state != TaskState.RUNNING) return null;
        if (t.timeoutMs > 0 && activeElapsed(t, nowMs) >= t.timeoutMs) {
            timeout(t, nowMs);
            return snapshot(t);
        }
        return snapshot(t);
    }

    /** Advances the single active task by one player_state tick (never call while idle). */
    public synchronized JsonObject tick(long nowMs) {
        setNow(nowMs);
        if (active == null) return null;
        Task t = active;
        if (t.terminal()) {
            active = null;
            startNext(nowMs);
            return null;
        }
        if (t.state == TaskState.PAUSED) {
            return snapshot(t);
        }
        if (t.state != TaskState.RUNNING) return snapshot(t);
        if (t.timeoutMs > 0 && activeElapsed(t, nowMs) >= t.timeoutMs) {
            timeout(t, nowMs);
            return snapshot(t);
        }
        if (t.actionProgram != null) return tickAction(t, nowMs);
        try {
            long beforeTicks = t.totalTicks;
            long beforeSteps = t.stepsCompleted;
            GeoPathTaskSession.Result result = t.session.tick(host);
            t.totalTicks++;
            t.updatedAtMs = nowMs;
            GeoPathTaskSession.Progress progress = t.session.progress();
            String trail = progress.currentStepPath();
            t.stepsCompleted = progress.stepsCompleted();
            t.currentStepTicks = progress.currentStepTicks();
            t.stackDepth = progress.stackDepth();
            t.currentStep = progress.currentStep();
            if (trail == null) trail = "";
            if (!trail.equals(t.trail)) {
                t.trail = trail;
                t.stepTicks = 0;
            } else {
                t.stepTicks++;
            }
            if (t.stepTimeoutTicks > 0 && t.currentStepTicks > t.stepTimeoutTicks) {
                timeout(t, nowMs);
                return snapshot(t);
            }
            if (result.state() == GeoPathTaskSession.State.COMPLETED) {
                if (t.state == TaskState.RUNNING) accumulateActive(t, nowMs);
                JsonObject res = new JsonObject();
                res.addProperty("state", "COMPLETED");
                res.addProperty("detail", result.detail());
                finish(t, TaskState.COMPLETED, nowMs, res, null, null);
                host.releaseInput();
                active = null;
                activeState = TaskState.CREATED;
                startNext(nowMs);
                return snapshot(t);
            }
            if (result.state() == GeoPathTaskSession.State.FAILED) {
                if (t.state == TaskState.RUNNING) accumulateActive(t, nowMs);
                String hostNote = host.note();
            String detail = result.detail() == null ? "" : result.detail();
            if (hostNote != null && !hostNote.isBlank()) detail = detail + " | " + hostNote;
            JsonObject err = error(TaskErrorCode.EXECUTOR_ERROR, "executor reported failure", detail);
                finish(t, TaskState.FAILED, nowMs, null, err, t.currentStep);
                host.releaseInput();
                active = null;
                activeState = TaskState.CREATED;
                startNext(nowMs);
                return snapshot(t);
            }
            if (result.state() == GeoPathTaskSession.State.CANCELLED) {
                if (t.state == TaskState.RUNNING) accumulateActive(t, nowMs);
                finish(t, TaskState.CANCELLED, nowMs, null, null, null);
                host.releaseInput();
                active = null;
                activeState = TaskState.CREATED;
                startNext(nowMs);
                return snapshot(t);
            }
            if (t.totalTicks != beforeTicks || result.running() || t.stepsCompleted != beforeSteps) {
                t.feedbackSeq++;
            }
            t.updatedAtMs = nowMs;
            activeState = t.state;
            return snapshot(t);
        } catch (RuntimeException e) {
            if (t.state == TaskState.RUNNING) accumulateActive(t, nowMs);
            JsonObject err = error(TaskErrorCode.INTERNAL_ERROR, "executor error", String.valueOf(e));
            finish(t, TaskState.FAILED, nowMs, null, err, t.currentStep);
            host.releaseInput();
            active = null;
            activeState = TaskState.CREATED;
            startNext(nowMs);
            return snapshot(t);
        }
    }

    private JsonObject tickAction(Task t, long nowMs) {
        ActionProgram.Execution ex = t.actionExec;
        if (ex == null) {
            JsonObject err = error(TaskErrorCode.EXECUTOR_ERROR, "action executor missing", "");
            finish(t, TaskState.FAILED, nowMs, null, err, t.currentStep);
            host.releaseInput();
            active = null;
            startNext(nowMs);
            return snapshot(t);
        }
        try {
            ActionProgram.Execution.Result r = ex.tick(host, nowMs);
            t.totalTicks++;
            t.updatedAtMs = nowMs;
            t.trail = ex.currentStepPath() == null ? "" : ex.currentStepPath();
            t.currentStep = ex.currentStep() == null ? "" : ex.currentStep();
            t.stepsCompleted = ex.stepsCompleted();
            t.currentStepTicks = ex.currentStepTicks();
            t.stackDepth = ex.stackDepth();
            if (ex.lastAction() != null) t.lastActionResult = ex.lastAction().toJson();
            if (t.stepTimeoutTicks > 0 && t.currentStepTicks > t.stepTimeoutTicks) {
                timeout(t, nowMs);
                return snapshot(t);
            }
            if (r.state() == ActionProgram.Execution.State.COMPLETED) {
                accumulateActive(t, nowMs);
                JsonObject res = new JsonObject();
                res.addProperty("state", "COMPLETED");
                res.addProperty("detail", r.detail());
                finish(t, TaskState.COMPLETED, nowMs, res, null, null);
                host.releaseInput();
                active = null;
                activeState = TaskState.CREATED;
                startNext(nowMs);
                return snapshot(t);
            }
            if (r.state() == ActionProgram.Execution.State.FAILED) {
                accumulateActive(t, nowMs);
                String codeName = r.failureCode() == null || r.failureCode().isBlank()
                        ? TaskErrorCode.ACTION_FAILED.name() : r.failureCode();
                TaskErrorCode code;
                try { code = TaskErrorCode.valueOf(codeName); } catch (IllegalArgumentException e) { code = TaskErrorCode.ACTION_FAILED; }
                JsonObject err = error(code, r.detail() == null ? "action task failed" : r.detail(), r.failureCode());
                err.addProperty("step", r.failedStep());
                finish(t, TaskState.FAILED, nowMs, null, err, r.failedStep());
                host.releaseInput();
                active = null;
                activeState = TaskState.CREATED;
                startNext(nowMs);
                return snapshot(t);
            }
            if (r.state() == ActionProgram.Execution.State.CANCELLED) {
                accumulateActive(t, nowMs);
                finish(t, TaskState.CANCELLED, nowMs, null, null, null);
                host.releaseInput();
                active = null;
                activeState = TaskState.CREATED;
                startNext(nowMs);
                return snapshot(t);
            }
            t.feedbackSeq++;
            activeState = t.state;
            return snapshot(t);
        } catch (RuntimeException e) {
            accumulateActive(t, nowMs);
            JsonObject err = error(TaskErrorCode.EXECUTOR_ERROR, "action executor error", String.valueOf(e));
            finish(t, TaskState.FAILED, nowMs, null, err, t.currentStep);
            host.releaseInput();
            active = null;
            activeState = TaskState.CREATED;
            startNext(nowMs);
            return snapshot(t);
        }
    }

    public synchronized void onBridgeMessage(JsonObject msg, long nowMs) {
        actions.onMessage(msg, nowMs);
        actions.tick(nowMs);
    }

    public ActionRuntime actions() { return actions; }

    public synchronized JsonObject serviceMetrics(long nowMs) {
        JsonObject o = actions.metrics();
        Object tasksCount = new com.google.gson.JsonPrimitive(tasks.size());
        o.add("tasks", (com.google.gson.JsonElement) tasksCount);
        o.addProperty("activeTaskId", active == null ? "" : active.taskId);
        o.addProperty("queueLength", queue.size());
        o.addProperty("connected", connected);
        o.addProperty("reconnects", reconnectCount);
        return o;
    }

    public synchronized void onClientDisconnected(long nowMs) {
        failAll(nowMs, TaskState.FAILED, TaskErrorCode.CLIENT_DISCONNECTED, "client disconnected");
        connected = false;
        actions.invalidateSession();
    }

    public synchronized void onWorldChanged(long nowMs) {
        failAll(nowMs, TaskState.FAILED, TaskErrorCode.WORLD_CHANGED, "world changed");
        actions.invalidateSession();
        worldToken = host.worldToken();
        sessionId = host.sessionId();
    }

    public synchronized void onDimensionChanged(long nowMs) {
        failAll(nowMs, TaskState.FAILED, TaskErrorCode.DIMENSION_CHANGED, "dimension changed");
        actions.invalidateSession();
        dimension = host.dimension();
        worldToken = host.worldToken();
        sessionId = host.sessionId();
    }

    public synchronized void shutdown(long nowMs) {
        setNow(nowMs);
        if (active != null && !active.terminal()) {
            if (active.state == TaskState.RUNNING) accumulateActive(active, nowMs);
            actions.cancelTask(active.taskId, nowMs);
            if (active.actionExec != null) active.actionExec.cancel(host);
            else if (active.session != null) active.session.cancel();
        }
        host.releaseInput();
    }

    private void failAll(long nowMs, TaskState terminal, TaskErrorCode code, String message) {
        setNow(nowMs);
        actions.cancelAll(nowMs);
        List<Task> all = new ArrayList<>();
        if (active != null && !active.terminal()) all.add(active);
        all.addAll(queue);
        queue.clear();
        for (Task t : all) {
            if (t.terminal()) continue;
            if (t.state == TaskState.RUNNING) accumulateActive(t, nowMs);
            if (t.actionExec != null) {
                try { t.actionExec.cancel(host); } catch (RuntimeException ignored) { }
            } else if (t.session != null) {
                try { t.session.cancel(); } catch (RuntimeException ignored) { }
            }
            JsonObject err = error(code, message, "");
            finish(t, terminal, nowMs, null, err, t.currentStep);
        }
        host.releaseInput();
        active = null;
        activeState = TaskState.CREATED;
    }

    private void timeout(Task t, long nowMs) {
        if (t.state == TaskState.RUNNING) accumulateActive(t, nowMs);
        actions.cancelTask(t.taskId, nowMs);
        if (t.actionExec != null) {
            try { t.actionExec.cancel(host); } catch (RuntimeException ignored) { }
        } else if (t.session != null) {
            try { t.session.cancel(); } catch (RuntimeException ignored) { }
        }
        JsonObject err = error(TaskErrorCode.TIMEOUT, "task timed out", t.stepTimeoutTicks > 0 && t.stepTicks > t.stepTimeoutTicks ? "stepTimeoutTicks" : "timeoutMs");
        String failed = t.currentStep;
        if (failed == null || failed.isBlank()) {
            try {
                failed = t.session != null ? t.session.progress().currentStep() : "timeout";
            } catch (RuntimeException ignored) {
                failed = "timeout";
            }
        }
        if (failed == null || failed.isBlank()) failed = "timeout";
        finish(t, TaskState.TIMEOUT, nowMs, null, err, failed);
        host.releaseInput();
        active = null;
        activeState = TaskState.CREATED;
        startNext(nowMs);
    }

    private void startNext(long nowMs) {
        if (active != null) return;
        queue.removeIf(t -> t.terminal());
        if (queue.isEmpty()) return;
        queue.sort(Comparator.comparingInt((Task t) -> -t.priority).thenComparingLong(t -> t.createdAtMs));
        Task next = queue.remove(0);
        startTask(next, nowMs);
    }

    private void startTask(Task t, long nowMs) {
        if (t.actionProgram != null) {
            t.actionExec = new ActionProgram.Execution(actions, t.taskId, t.actionProgram);
            t.actionExec.start();
            t.programVersion = t.actionExec.version();
            t.state = TaskState.RUNNING;
            t.startedAtMs = nowMs;
            t.activeStartedMs = nowMs;
            t.activeElapsedMs = 0;
            t.trail = t.actionExec.currentStepPath();
            t.currentStep = t.actionExec.currentStep();
            t.stepTicks = 0;
            t.updatedAtMs = nowMs;
            t.feedbackSeq++;
            active = t;
            activeState = t.state;
            return;
        }
        if (t.session == null) t.session = new GeoPathTaskSession(t.program);
        t.sessionVersionBase = t.programVersion;
        t.session.start();
        t.state = TaskState.RUNNING;
        t.startedAtMs = nowMs;
        t.activeStartedMs = nowMs;
        t.activeElapsedMs = 0;
        t.trail = t.session.trail();
        t.currentStep = lastSegment(t.trail);
        t.stepTicks = 0;
        t.updatedAtMs = nowMs;
        t.feedbackSeq++;
        active = t;
        activeState = t.state;
    }

    private void finish(Task t, TaskState terminal, long nowMs, JsonObject result, JsonObject error, String failedStep) {
        t.state = terminal;
        t.finishedAtMs = nowMs;
        t.updatedAtMs = nowMs;
        t.lastResult = result;
        t.error = error;
        t.failedStep = failedStep;
        t.needReplan = terminal == TaskState.FAILED || terminal == TaskState.TIMEOUT;
        t.feedbackSeq++;
        if (terminal == TaskState.COMPLETED) {
            t.currentStep = "COMPLETED";
        }
        trimHistory();
    }

    private void touch(Task t, long nowMs) {
        t.updatedAtMs = nowMs;
        t.feedbackSeq++;
    }

    private void accumulateActive(Task t, long nowMs) {
        if (t.activeStartedMs >= 0) {
            t.activeElapsedMs += Math.max(0, nowMs - t.activeStartedMs);
            t.activeStartedMs = nowMs;
        }
    }

    private long activeElapsed(Task t, long nowMs) {
        return t.activeElapsedMs + (t.activeStartedMs >= 0 ? Math.max(0, nowMs - t.activeStartedMs) : 0);
    }

    private Task require(String taskId) {
        if (taskId == null || taskId.isBlank()) throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "taskId required");
        Task t = tasks.get(taskId);
        if (t == null) throw new TaskException(TaskErrorCode.NOT_FOUND, "task not found", taskId);
        return t;
    }

    private static String requiredString(JsonObject o, String key) {
        if (o == null || !o.has(key) || !o.get(key).isJsonPrimitive()) {
            throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, key + " required");
        }
        String v = o.get(key).getAsString();
        if (v.isBlank()) throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, key + " must not be blank");
        return v;
    }

    private static String payload(String clientId, int priority, long timeoutMs, int stepTimeout,
                                  JsonObject program) {
        JsonObject o = new JsonObject();
        o.addProperty("clientId", clientId);
        o.addProperty("priority", priority);
        o.addProperty("timeoutMs", timeoutMs);
        o.addProperty("stepTimeoutTicks", stepTimeout);
        o.add("program", program);
        return o.toString();
    }

    private void expireIdempotency(long nowMs) {
        idempotency.entrySet().removeIf(e -> e.getValue().expiresAtMs() <= nowMs);
    }

    private void trimIdempotency() {
        while (idempotency.size() > MAX_IDEMPOTENCY) {
            String first = idempotency.keySet().iterator().next();
            idempotency.remove(first);
        }
    }

    private void trimHistory() {
        List<Task> terminal = new ArrayList<>();
        for (Task t : tasks.values()) if (t.terminal()) terminal.add(t);
        while (terminal.size() > maxHistory) {
            Task oldest = terminal.remove(0);
            tasks.remove(oldest.taskId);
        }
    }

    private JsonObject snapshot(Task t) {
        JsonObject o = new JsonObject();
        o.addProperty("protocolVersion", PROTOCOL_VERSION);
        o.addProperty("taskId", t.taskId);
        o.addProperty("requestId", t.requestId);
        o.addProperty("idempotencyKey", t.idempotencyKey);
        o.addProperty("clientId", t.clientId);
        o.addProperty("sessionId", t.sessionId);
        o.addProperty("worldToken", t.worldToken);
        o.addProperty("dimension", t.dimension);
        o.addProperty("state", t.state.name());
        int version = t == active && t.session != null && t.actionProgram == null
                ? t.sessionVersionBase + t.session.version() : t.programVersion;
        o.addProperty("programVersion", version);
        o.addProperty("feedbackSeq", t.feedbackSeq);
        String trail = t.trail;
        String current = t.currentStep;
        int versionField = t == active && t.session != null ? t.sessionVersionBase + t.session.version() : t.programVersion;
        if (t.actionProgram != null) versionField = t.programVersion;
        long stepsCompleted = t.stepsCompleted;
        long stepTicks = t.stepTicks;
        int stackDepth = t.stackDepth;
        if (t == active && t.session != null && t.actionProgram == null) {
            GeoPathTaskSession.Progress pr = t.session.progress();
            trail = pr.currentStepPath() == null ? "" : pr.currentStepPath();
            current = pr.currentStep();
            stepsCompleted = pr.stepsCompleted();
            stepTicks = Math.max(t.stepTicks, pr.currentStepTicks());
            stackDepth = pr.stackDepth();
        }
        o.addProperty("currentStep", current);
        o.addProperty("currentStepPath", trail);
        JsonObject prog = new JsonObject();
        prog.addProperty("steps", stepsCompleted);
        prog.addProperty("completed", stepsCompleted);
        prog.addProperty("stepTicks", stepTicks);
        prog.addProperty("stackDepth", stackDepth);
        o.add("progress", prog);
        PlayerState ps = host.lastState();
        if (ps == null) {
            o.add("player", JsonNull.INSTANCE);
        } else {
            JsonObject p = new JsonObject();
            p.addProperty("x", ps.x());
            p.addProperty("y", ps.y());
            p.addProperty("z", ps.z());
            p.addProperty("tick", ps.tick());
            p.addProperty("onGround", ps.onGround());
            p.addProperty("controllable", ps.controllable());
            p.addProperty("inWater", ps.inWater());
            p.addProperty("flying", ps.flying());
            o.add("player", p);
        }
        o.addProperty("createdAtMs", t.createdAtMs);
        o.addProperty("updatedAtMs", t.updatedAtMs);
        o.addProperty("startedAtMs", t.startedAtMs >= 0 ? t.startedAtMs : null);
        o.addProperty("finishedAtMs", t.finishedAtMs >= 0 ? t.finishedAtMs : null);
        o.add("lastResult", t.lastResult == null ? JsonNull.INSTANCE : t.lastResult);
        o.add("error", t.error == null ? JsonNull.INSTANCE : t.error);
        o.addProperty("failedStep", t.failedStep);
        o.addProperty("canContinue", t.state == TaskState.RUNNING || t.state == TaskState.PAUSED);
        o.addProperty("needReplan", t.needReplan);
        int pos = 0;
        for (int i = 0; i < queue.size(); i++) {
            if (queue.get(i) == t) pos = i + 1;
        }
        if (pos > 0) o.addProperty("queuePosition", pos); else o.add("queuePosition", JsonNull.INSTANCE);
        JsonObject currentAction = t == active && t.actionExec != null ? actions.currentActionJson(t.taskId) : null;
        o.add("currentAction", currentAction == null ? JsonNull.INSTANCE : currentAction);
        o.add("lastActionResult", t.lastActionResult == null ? JsonNull.INSTANCE : t.lastActionResult);
        o.add("actions", actions.actionsJson(t.taskId));
        String errCode = t.error != null && t.error.has("code") ? t.error.get("code").getAsString() : "";
        o.addProperty("errorCode", errCode);
        o.addProperty("lastErrorCode", errCode);
        o.addProperty("lastErrorMessage", t.error != null && t.error.has("message") ? t.error.get("message").getAsString() : "");
        o.addProperty("actionQueueLength", actions.queueLength());
        o.add("pendingActionId", currentAction == null ? JsonNull.INSTANCE : currentAction.get("actionId"));
        o.add("metrics", actions.metrics());
        return o;
    }

    private static JsonObject error(TaskErrorCode code, String message, String detail) {
        JsonObject e = new JsonObject();
        e.addProperty("code", code.name());
        e.addProperty("message", message); 
        e.addProperty("detail", detail == null ? "" : detail);
        return e;
    }

    private static String lastSegment(String trail) {
        if (trail == null || trail.isBlank()) return "";
        int i = trail.lastIndexOf('/');
        return i < 0 ? trail : trail.substring(i + 1);
    }
}
