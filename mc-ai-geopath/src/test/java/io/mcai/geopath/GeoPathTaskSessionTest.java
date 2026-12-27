package io.mcai.geopath;

import io.geopath3d.api.Capabilities;
import io.geopath3d.api.GeoPath3D;
import io.geopath3d.api.MovementMode;
import io.geopath3d.api.goal.GoalSpec;
import io.geopath3d.math.Vector3;
import io.geopath3d.program.ProgramCompiler;
import io.geopath3d.program.ProgramNode;
import io.geopath3d.program.ProgramState;
import org.junit.jupiter.api.Test;

import java.util.ArrayList;
import java.util.List;
import java.util.Map;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

class GeoPathTaskSessionTest {
    private static final class FakeHost implements GeoPathTaskSession.Host {
        final List<String> calls = new ArrayList<>();
        long tick;
        int moveTicks;
        boolean moveFails;
        boolean lookSettled = true;
        int released;

        @Override public GeoPathTaskSession.MoveStatus move(GoalSpec goal, long now) {
            tick++;
            calls.add("move " + goal);
            if (moveFails) return GeoPathTaskSession.MoveStatus.FAILED;
            if (moveTicks <= 0) return GeoPathTaskSession.MoveStatus.ARRIVED;
            moveTicks--;
            return GeoPathTaskSession.MoveStatus.RUNNING;
        }

        @Override public void lookAt(float yawDegrees, float pitchDegrees) {
            calls.add("look " + (int) yawDegrees + "," + (int) pitchDegrees);
        }

        @Override public boolean lookSettled(float yawDegrees, float pitchDegrees) {
            tick++;
            return lookSettled;
        }

        @Override public void releaseInput() {
            released++;
            calls.add("release");
        }

        @Override public ProgramState state() {
            return new ProgramState(new Vector3(0, 64, 0), Vector3.ZERO, true, tick, 0,
                    Map.of(), Map.of(), Map.of());
        }
    }

    private static ProgramCompiler.CompiledProgram compile(ProgramNode root) {
        Capabilities caps = new GeoPath3D().capabilities();
        ProgramCompiler.CompileResult result = ProgramCompiler.compile(root, Map.of(), caps, caps.limits());
        assertTrue(result.ok(), "compile errors: " + result.errors());
        return result.requireProgram();
    }

    private static GoalSpec goal(double x) {
        return new GoalSpec.WorldPosition(new Vector3(x, 64, 0));
    }

    @Test
    void runsSequenceAndCompletes() {
        ProgramNode root = new ProgramNode.Sequence(List.of(
                new ProgramNode.Move(MovementMode.WALK, goal(2)),
                new ProgramNode.Wait(3),
                new ProgramNode.LookAt(90f, 0f)));
        GeoPathTaskSession session = new GeoPathTaskSession(compile(root));
        FakeHost host = new FakeHost();
        assertTrue(session.start());
        GeoPathTaskSession.Result result = null;
        for (int i = 0; i < 20 && session.state() == GeoPathTaskSession.State.RUNNING; i++) {
            result = session.tick(host);
        }
        assertEquals(GeoPathTaskSession.State.COMPLETED, session.state());
        assertTrue(result.finished());
        assertEquals(0, session.version());
        assertTrue(host.calls.contains("look 90,0"));
    }

    @Test
    void pauseReleasesInputAndResumeContinues() {
        ProgramNode root = new ProgramNode.Move(MovementMode.WALK, goal(3));
        GeoPathTaskSession session = new GeoPathTaskSession(compile(root));
        FakeHost host = new FakeHost();
        host.moveTicks = 5;
        session.start();
        session.tick(host);
        session.tick(host);
        assertTrue(session.pause());
        int movesBefore = host.calls.size();
        assertEquals(1, host.released);
        GeoPathTaskSession.Result paused = session.tick(host);
        assertEquals(GeoPathTaskSession.State.PAUSED, paused.state());
        assertEquals(movesBefore, host.calls.size(), "paused task must not advance");
        assertTrue(session.resume());
        for (int i = 0; i < 20 && session.state() == GeoPathTaskSession.State.RUNNING; i++) {
            session.tick(host);
        }
        assertEquals(GeoPathTaskSession.State.COMPLETED, session.state());
    }

    @Test
    void cancelStopsAndReleasesInput() {
        GeoPathTaskSession session = new GeoPathTaskSession(compile(
                new ProgramNode.Move(MovementMode.WALK, goal(3))));
        FakeHost host = new FakeHost();
        host.moveTicks = 10;
        session.start();
        session.tick(host);
        assertTrue(session.cancel());
        assertEquals(GeoPathTaskSession.State.CANCELLED, session.state());
        assertEquals(1, host.released);
        int calls = host.calls.size();
        session.tick(host);
        assertEquals(calls, host.calls.size());
        assertFalse(session.resume());
        assertFalse(session.pause());
    }

    @Test
    void modifyUsesOptimisticVersionAndRestartsProgram() {
        GeoPathTaskSession session = new GeoPathTaskSession(compile(
                new ProgramNode.Move(MovementMode.WALK, goal(3))));
        FakeHost host = new FakeHost();
        host.moveTicks = 10;
        session.start();
        session.tick(host);
        ProgramNode modified = new ProgramNode.Sequence(List.of(
                new ProgramNode.Wait(1),
                new ProgramNode.LookAt(45f, 0f)));
        assertFalse(session.modify(compile(modified), 7), "stale expectedVersion must be rejected");
        assertEquals(0, session.version());
        assertTrue(session.modify(compile(modified), 0));
        assertEquals(1, session.version());
        for (int i = 0; i < 20 && session.state() == GeoPathTaskSession.State.RUNNING; i++) {
            session.tick(host);
        }
        assertEquals(GeoPathTaskSession.State.COMPLETED, session.state());
        assertTrue(host.calls.contains("look 45,0"));
        assertFalse(session.modify(compile(modified), 1), "terminal task cannot be modified");
    }

    @Test
    void retryAndFallbackStillWork() {
        ProgramNode root = new ProgramNode.Retry(2, new ProgramNode.Fallback(List.of(
                new ProgramNode.Move(MovementMode.WALK, goal(2)),
                new ProgramNode.Wait(1))));
        GeoPathTaskSession session = new GeoPathTaskSession(compile(root));
        FakeHost host = new FakeHost();
        host.moveFails = true;
        session.start();
        for (int i = 0; i < 20 && session.state() == GeoPathTaskSession.State.RUNNING; i++) {
            session.tick(host);
        }
        assertEquals(GeoPathTaskSession.State.COMPLETED, session.state());
        assertTrue(host.calls.stream().anyMatch(c -> c.startsWith("move")));
    }
}
