package io.mcai.task;

import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import io.geopath3d.api.MovementMode;
import io.geopath3d.api.goal.GoalSpec;
import io.geopath3d.math.Vector3;
import io.geopath3d.program.ProgramState;
import io.mcai.bridge.protocol.PlayerState;
import io.mcai.geopath.GeoPathTaskSession;
import org.junit.jupiter.api.Test;

import static org.junit.jupiter.api.Assertions.*;

class TaskManagerTest {
    static final class FakeHost implements TaskManager.TaskHost {
        boolean controllable = true;
        boolean released;
        int releaseCount;
        int moveCalls;
        int arriveAfter = 2;
        boolean failMove;
        PlayerState state = new PlayerState(10, 1.5, -60, 2.5, 0, 0, 0, 0, 0, true, true,
                0.6, 1.8, false, false, false, false, false, false, false, 1.62, 0.08, 0.6, 0.42, 0.1, 0.6, 0.02, 0.02);

        @Override public GeoPathTaskSession.MoveStatus move(GoalSpec goal, long tick) {
            moveCalls++;
            if (failMove) throw new RuntimeException("boom");
            return moveCalls >= arriveAfter ? GeoPathTaskSession.MoveStatus.ARRIVED
                    : GeoPathTaskSession.MoveStatus.RUNNING;
        }
        @Override public GeoPathTaskSession.MoveStatus move(GoalSpec goal, MovementMode mode, long tick) { return move(goal, tick); }
        @Override public void lookAt(float yaw, float pitch) { }
        @Override public boolean lookSettled(float yaw, float pitch) { return true; }
        @Override public void releaseInput() { released = true; releaseCount++; }
        @Override public ProgramState state() {
            return ProgramState.of(new Vector3(1.5, -60, 2.5), true, 10);
        }
        @Override public PlayerState lastState() { return state; }
        @Override public boolean controllable() { return controllable; }
        @Override public String clientId() { return "c1"; }
        @Override public String sessionId() { return "s1"; }
        @Override public String worldToken() { return "w1"; }
        @Override public String dimension() { return "minecraft:overworld"; }
    }

    private static JsonObject params(String req, String key, String program) {
        JsonObject p = new JsonObject();
        p.addProperty("requestId", req);
        p.addProperty("idempotencyKey", key);
        p.add("program", JsonParser.parseString(program).getAsJsonObject());
        return p;
    }
    private static final String WAIT2 = "{\"root\":{\"type\":\"WAIT\",\"ticks\":2}}";
    private static final String WAIT10 = "{\"root\":{\"type\":\"WAIT\",\"ticks\":10}}";

    @Test
    void submitIdempotencyAndConflict() {
        FakeHost host = new FakeHost();
        TaskManager m = new TaskManager(new TaskProgramParser(), host);
        JsonObject a = m.submit(params("r1", "k1", WAIT2), 0);
        JsonObject b = m.submit(params("r1", "k1", WAIT2), 10);
        assertEquals(a.get("taskId").getAsString(), b.get("taskId").getAsString());
        assertEquals("RUNNING", a.get("state").getAsString());
        JsonObject diff = params("r2", "k1", WAIT10);
        TaskException e = assertThrows(TaskException.class, () -> m.submit(diff, 20));
        assertEquals(TaskErrorCode.IDEMPOTENCY_CONFLICT, e.code());
    }

    @Test
    void completesPollAndFeedbackSequence() {
        FakeHost host = new FakeHost();
        TaskManager m = new TaskManager(new TaskProgramParser(), host);
        JsonObject s = m.submit(params("r1", "k1", WAIT2), 0);
        String id = s.get("taskId").getAsString();
        long seq0 = s.get("feedbackSeq").getAsLong();
        m.tick(100);
        assertEquals("RUNNING", m.get(id).get("state").getAsString());
        assertTrue(m.get(id).get("feedbackSeq").getAsLong() > seq0);
        JsonObject done = m.tick(200);
        assertEquals("COMPLETED", done.get("state").getAsString());
        assertEquals("COMPLETED", done.get("lastResult").getAsJsonObject().get("state").getAsString());
        assertEquals(true, m.getResult(id).get("complete").getAsBoolean());
        assertEquals(false, m.getResult(id).get("canContinue").getAsBoolean());
    }

    @Test
    void queuePriorityAndFifoWithoutPreemption() {
        FakeHost host = new FakeHost();
        TaskManager m = new TaskManager(new TaskProgramParser(), host);
        JsonObject a = m.submit(params("r1", "k1", WAIT10), 0);
        JsonObject pb = params("r2", "k2", WAIT2); pb.addProperty("priority", 5);
        JsonObject pc = params("r3", "k3", WAIT2); pc.addProperty("priority", 10);
        JsonObject pd = params("r4", "k4", WAIT2); pd.addProperty("priority", 5);
        JsonObject bs = m.submit(pb, 1); JsonObject cs = m.submit(pc, 2); JsonObject ds = m.submit(pd, 3);
        JsonObject list = m.list(new JsonObject(), 4);
        assertEquals("RUNNING", list.get("tasks").getAsJsonArray().get(0).getAsJsonObject().get("state").getAsString());
        assertEquals(cs.get("taskId").getAsString(), list.getAsJsonArray("queue").get(0).getAsString());
        assertEquals(bs.get("taskId").getAsString(), list.getAsJsonArray("queue").get(1).getAsString());
        assertEquals(ds.get("taskId").getAsString(), list.getAsJsonArray("queue").get(2).getAsString());
        assertEquals("QUEUED", m.get(bs.get("taskId").getAsString()).get("state").getAsString());
        assertEquals(2, m.get(bs.get("taskId").getAsString()).get("queuePosition").getAsInt());
        m.cancel(a.get("taskId").getAsString(), 5);
        assertEquals(cs.get("taskId").getAsString(), m.activeTaskId());
    }

    @Test
    void pauseResumeCancelAndModifyVersioning() {
        FakeHost host = new FakeHost();
        TaskManager m = new TaskManager(new TaskProgramParser(), host);
        JsonObject a = m.submit(params("r1", "k1", WAIT10), 0);
        String id = a.get("taskId").getAsString();
        host.released = false;
        JsonObject paused = m.pause(id, 1);
        assertEquals("PAUSED", paused.get("state").getAsString());
        assertTrue(host.released);
        assertThrows(TaskException.class, () -> m.pause(id, 2));
        JsonObject res = m.resume(id, 3);
        assertEquals("RUNNING", res.get("state").getAsString());
        JsonObject modParams = new JsonObject();
        modParams.addProperty("expectedVersion", 5);
        modParams.add("program", JsonParser.parseString(WAIT2).getAsJsonObject());
        TaskException stale = assertThrows(TaskException.class, () -> m.modify(id, modParams, 4));
        assertEquals(TaskErrorCode.STALE_VERSION, stale.code());
        modParams.addProperty("expectedVersion", 0);
        host.moveCalls = 0;
        JsonObject modified = m.modify(id, modParams, 5);
        assertEquals(1, modified.get("programVersion").getAsInt());
        JsonObject cancelled = m.cancel(id, 6);
        assertEquals("CANCELLED", cancelled.get("state").getAsString());
        JsonObject again = m.cancel(id, 7);
        assertEquals("CANCELLED", again.get("state").getAsString());
        TaskException terminal = assertThrows(TaskException.class, () -> m.resume(id, 8));
        assertEquals(TaskErrorCode.TASK_ALREADY_TERMINAL, terminal.code());
    }

    @Test
    void timeoutStepTimeoutAndExecutorError() {
        FakeHost host = new FakeHost();
        TaskManager m = new TaskManager(new TaskProgramParser(), host);
        JsonObject p = params("r1", "k1", WAIT10);
        p.addProperty("timeoutMs", 5);
        JsonObject a = m.submit(p, 0);
        JsonObject timedOut = m.tick(10);
        assertEquals("TIMEOUT", timedOut.get("state").getAsString());
        assertEquals("TIMEOUT", timedOut.getAsJsonObject("error").get("code").getAsString());
        assertFalse(timedOut.get("failedStep").getAsString().isBlank());
        // step timeout
        TaskManager m2 = new TaskManager(new TaskProgramParser(), new FakeHost());
        JsonObject ps = params("r2", "k2", WAIT10);
        ps.addProperty("stepTimeoutTicks", 1);
        String id = m2.submit(ps, 0).get("taskId").getAsString();
        m2.tick(1); m2.tick(2); m2.tick(3);
        assertEquals("TIMEOUT", m2.get(id).get("state").getAsString());
        // executor exception cleanup and next task starts
        FakeHost failHost = new FakeHost();
        TaskManager m3 = new TaskManager(new TaskProgramParser(), failHost);
        failHost.failMove = true;
        JsonObject move = params("r3", "k3", "{\"root\":{\"type\":\"MOVE\",\"mode\":\"WALK\",\"target\":{\"type\":\"WORLD_POSITION\",\"x\":2.5,\"y\":-60,\"z\":2.5}}}");
        JsonObject e = m3.submit(move, 0);
        JsonObject q = m3.submit(params("r4", "k4", WAIT2), 1);
        m3.tick(2);
        assertEquals("FAILED", m3.get(e.get("taskId").getAsString()).get("state").getAsString());
        assertEquals("EXECUTOR_ERROR", m3.get(e.get("taskId").getAsString()).getAsJsonObject("error").get("code").getAsString());
        assertTrue(failHost.released);
        assertEquals(q.get("taskId").getAsString(), m3.activeTaskId());
    }

    @Test
    void sessionInvalidationCallbacksAndHistory() {
        FakeHost host = new FakeHost();
        TaskManager m = new TaskManager(new TaskProgramParser(), host, 2, 8, 1000, 1000, 0);
        JsonObject a = m.submit(params("r1", "k1", WAIT10), 0);
        JsonObject b = m.submit(params("r2", "k2", WAIT2), 1);
        m.onClientDisconnected(2);
        assertEquals("FAILED", m.get(a.get("taskId").getAsString()).get("state").getAsString());
        assertEquals("CLIENT_DISCONNECTED", m.get(a.get("taskId").getAsString()).getAsJsonObject("error").get("code").getAsString());
        assertEquals("FAILED", m.get(b.get("taskId").getAsString()).get("state").getAsString());
        assertTrue(host.released);
        assertThrows(TaskException.class, () -> m.submit(params("r3", "k3", WAIT2), 3));
        m.onSessionStarted("c1", "s2", "w2", "minecraft:overworld");
        JsonObject c = m.submit(params("r4", "k4", WAIT2), 4);
        assertEquals("RUNNING", c.get("state").getAsString());
        m.cancel(c.get("taskId").getAsString(), 5);
        m.onSessionStarted("c1", "s3", "w3", "minecraft:overworld");
        JsonObject d = m.submit(params("r5", "k5", WAIT2), 6);
        m.onWorldChanged(7);
        assertEquals("WORLD_CHANGED", m.get(d.get("taskId").getAsString()).getAsJsonObject("error").get("code").getAsString());
        m.onSessionStarted("c1", "s4", "w4", "minecraft:the_nether");
        JsonObject e = m.submit(params("r6", "k6", WAIT2), 8);
        m.onDimensionChanged(9);
        assertEquals("DIMENSION_CHANGED", m.get(e.get("taskId").getAsString()).getAsJsonObject("error").get("code").getAsString());
        // history bounded: complete 4 sequential tasks, only latest 2 terminal retained
        for (int i = 0; i < 4; i++) {
            m.onSessionStarted("c1", "s5", "w5", "minecraft:overworld");
            JsonObject t = m.submit(params("rh" + i, "kh" + i, WAIT2), 100 + i * 10);
            m.tick(101 + i * 10); m.tick(102 + i * 10);
        }
        JsonObject list = m.list(new JsonObject(), 200);
        assertEquals(2, list.get("total").getAsInt());
    }

    @Test
    void waitRequiresExactPlayerStateTicksAndIdleDoesNotAdvance() {
        FakeHost host = new FakeHost();
        TaskManager m = new TaskManager(new TaskProgramParser(), host);
        JsonObject p = params("r1", "k1", "{\"root\":{\"type\":\"WAIT\",\"ticks\":20}}");
        String id = m.submit(p, 0).get("taskId").getAsString();
        for (int i = 0; i < 50; i++) m.checkTimeouts(1 + i * 50);
        assertEquals("RUNNING", m.get(id).get("state").getAsString());
        assertEquals(0, m.get(id).getAsJsonObject("progress").get("steps").getAsLong());
        for (int i = 0; i < 19; i++) m.tick(1000 + i);
        assertEquals("RUNNING", m.get(id).get("state").getAsString());
        JsonObject done = m.tick(2000);
        assertEquals("COMPLETED", done.get("state").getAsString());
    }

    @Test
    void queuedModifyVersionPreservedAcrossStartAndStaleRejected() {
        FakeHost host = new FakeHost();
        TaskManager m = new TaskManager(new TaskProgramParser(), host);
        JsonObject a = m.submit(params("r1", "k1", WAIT10), 0);
        JsonObject b = m.submit(params("r2", "k2", WAIT10), 1);
        String bid = b.get("taskId").getAsString();
        JsonObject mod = new JsonObject();
        mod.addProperty("expectedVersion", 0);
        mod.add("program", JsonParser.parseString(WAIT2).getAsJsonObject());
        JsonObject mb = m.modify(bid, mod, 2);
        assertEquals(1, mb.get("programVersion").getAsInt());
        m.cancel(a.get("taskId").getAsString(), 3);
        assertEquals(bid, m.activeTaskId());
        JsonObject active = m.get(bid);
        assertEquals(1, active.get("programVersion").getAsInt());
        mod.addProperty("expectedVersion", 0);
        TaskException stale = assertThrows(TaskException.class, () -> m.modify(bid, mod, 4));
        assertEquals(TaskErrorCode.STALE_VERSION, stale.code());
        mod.addProperty("expectedVersion", 1);
        JsonObject ok = m.modify(bid, mod, 5);
        assertEquals(2, ok.get("programVersion").getAsInt());
    }

    @Test
    void pausedTimeoutSemanticsIdleFeedbackAndTtl() {
        FakeHost host = new FakeHost();
        TaskManager m = new TaskManager(new TaskProgramParser(), host);
        JsonObject p = params("r1", "k1", WAIT10);
        p.addProperty("timeoutMs", 100);
        String id = m.submit(p, 0).get("taskId").getAsString();
        m.tick(50);
        m.pause(id, 50);
        m.checkTimeouts(500);
        assertEquals("PAUSED", m.get(id).get("state").getAsString());
        long seqPaused = m.get(id).get("feedbackSeq").getAsLong();
        long updPaused = m.get(id).get("updatedAtMs").getAsLong();
        m.checkTimeouts(900);
        assertEquals(seqPaused, m.get(id).get("feedbackSeq").getAsLong());
        assertEquals(updPaused, m.get(id).get("updatedAtMs").getAsLong());
        m.resume(id, 1000);
        m.checkTimeouts(1060);
        assertEquals("TIMEOUT", m.get(id).get("state").getAsString());
        // TTL expiry: same key after TTL with different payload allowed (new task)
        TaskManager ttl = new TaskManager(new TaskProgramParser(), new FakeHost(), 8, 8, 100, 1000, 0);
        JsonObject a = ttl.submit(params("r1", "same", WAIT2), 0);
        JsonObject b = ttl.submit(params("r2", "same", WAIT10), 200);
        assertNotEquals(a.get("taskId").getAsString(), b.get("taskId").getAsString());
    }

    @Test
    void cancelQueuedTerminalAndInputReleaseCounts() {
        FakeHost host = new FakeHost();
        TaskManager m = new TaskManager(new TaskProgramParser(), host);
        JsonObject a = m.submit(params("r1", "k1", WAIT10), 0);
        JsonObject b = m.submit(params("r2", "k2", WAIT10), 1);
        String aid = a.get("taskId").getAsString();
        String bid = b.get("taskId").getAsString();
        JsonObject qc = m.cancel(bid, 2);
        assertEquals("CANCELLED", qc.get("state").getAsString());
        assertThrows(TaskException.class, () -> m.modify(bid, new JsonObject(), 3), "terminal modify");
        m.cancel(aid, 4);
        assertTrue(host.releaseCount >= 1);
        JsonObject again = m.cancel(aid, 5);
        assertEquals("CANCELLED", again.get("state").getAsString());
        TaskException done = assertThrows(TaskException.class, () -> m.modify(aid, new JsonObject(), 6));
        assertEquals(TaskErrorCode.TASK_ALREADY_TERMINAL, done.code());
    }

    @Test
    void screenOpenSubmitIsNotReadyWithoutTakeoverTerminal() {
        FakeHost host = new FakeHost();
        TaskManager m = new TaskManager(new TaskProgramParser(), host);
        String id = m.submit(params("r1", "k1", WAIT10), 0).get("taskId").getAsString();
        host.controllable = false;
        TaskException e = assertThrows(TaskException.class, () -> m.submit(params("r2", "k2", WAIT2), 1));
        assertEquals(TaskErrorCode.NOT_READY, e.code());
        assertEquals("RUNNING", m.get(id).get("state").getAsString());
        assertFalse(host.released, "screen open must not synthesize a takeover terminal state");
        host.controllable = true;
        m.cancel(id, 2);
        JsonObject n = m.submit(params("r3", "k3", WAIT2), 3);
        assertEquals("RUNNING", n.get("state").getAsString());
    }

    @Test
    void idleCheckTimeoutsTimeoutDoesNotThrowAndReleasesInput() {
        FakeHost host = new FakeHost();
        TaskManager m = new TaskManager(new TaskProgramParser(), host);
        JsonObject p = params("r1", "k1", WAIT10);
        p.addProperty("timeoutMs", 900);
        String id = m.submit(p, 0).get("taskId").getAsString();
        JsonObject timed = m.checkTimeouts(1000);
        assertNotNull(timed);
        assertEquals(id, timed.get("taskId").getAsString());
        assertEquals("TIMEOUT", timed.get("state").getAsString());
        assertEquals("TIMEOUT", timed.getAsJsonObject("error").get("code").getAsString());
        assertTrue(host.releaseCount > 0);
    }

    @Test
    void actionTimeoutSetsTopLevelErrorCodeAndLastErrorCode() {
        FakeHost host = new FakeHost();
        TaskManager m = new TaskManager(new TaskProgramParser(), host, 8, 8, 60_000L, 100_000L, 0, msg -> { });
        JsonObject p = params("r1", "k1", "{\"root\":{\"type\":\"BREAK_BLOCK\",\"position\":{\"x\":1,\"y\":-60,\"z\":2},\"timeoutMs\":100}}");
        String id = m.submit(p, 0).get("taskId").getAsString();
        m.tick(1); // interpreter starts BREAK_BLOCK action (timeoutMs=100)
        m.checkTimeouts(200); // ActionRuntime times out; sends action_cancel
        JsonObject done = m.tick(201);
        assertEquals("FAILED", done.get("state").getAsString());
        assertEquals("ACTION_TIMEOUT", done.get("errorCode").getAsString());
        assertEquals("ACTION_TIMEOUT", done.get("lastErrorCode").getAsString());
        assertEquals("ACTION_TIMEOUT", done.getAsJsonObject("error").get("code").getAsString());
        assertEquals("ACTION_TIMEOUT", done.getAsJsonArray("actions").get(0).getAsJsonObject().get("errorCode").getAsString());
        assertEquals("TIMEOUT", done.getAsJsonArray("actions").get(0).getAsJsonObject().get("operationState").getAsString());
    }
}
