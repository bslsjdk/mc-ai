package io.mcai.geopath;

import com.google.gson.JsonObject;
import io.geopath3d.api.Capabilities;
import io.geopath3d.api.GeoPath3D;
import io.geopath3d.api.MovementMode;
import io.geopath3d.api.goal.GoalSpec;
import io.geopath3d.math.Vector3;
import io.geopath3d.program.ProgramCompiler;
import io.geopath3d.program.ProgramNode;
import io.geopath3d.program.ProgramState;
import io.mcai.bridge.protocol.PlayerState;
import org.junit.jupiter.api.Test;

import java.util.ArrayList;
import java.util.List;
import java.util.Map;

import static org.junit.jupiter.api.Assertions.*;

class GeoPathTaskServiceRuntimeTest {
    private static final class FakeHost implements GeoPathTaskSession.Host {
        long tick;
        int moveTicks;
        boolean moveFails;
        int released;

        @Override public GeoPathTaskSession.MoveStatus move(GoalSpec goal, long now) {
            tick++;
            if (moveFails) return GeoPathTaskSession.MoveStatus.FAILED;
            if (moveTicks <= 0) return GeoPathTaskSession.MoveStatus.ARRIVED;
            moveTicks--;
            return GeoPathTaskSession.MoveStatus.RUNNING;
        }

        @Override public void lookAt(float yawDegrees, float pitchDegrees) {}
        @Override public boolean lookSettled(float yawDegrees, float pitchDegrees) { tick++; return true; }
        @Override public void releaseInput() { released++; }
        @Override public ProgramState state() {
            return new ProgramState(new Vector3(0, 64, 0), Vector3.ZERO, true, tick, 0,
                    Map.of(), Map.of(), Map.of());
        }
    }

    private static ProgramCompiler.CompiledProgram compile(ProgramNode root, Map<String, ProgramNode> subs) {
        Capabilities caps = new GeoPath3D().capabilities();
        ProgramCompiler.CompileResult result = ProgramCompiler.compile(root, subs, caps, caps.limits());
        assertTrue(result.ok(), "compile errors: " + result.errors());
        return result.requireProgram();
    }

    private static GoalSpec goal(double x) {
        return new GoalSpec.WorldPosition(new Vector3(x, 64, 0));
    }

    private static JsonObject playerState(long tick, double x, double yaw) {
        JsonObject o = new JsonObject();
        o.addProperty("type", "player_state");
        o.addProperty("tick", tick);
        o.addProperty("x", x);
        o.addProperty("y", 64.0);
        o.addProperty("z", 0.0);
        o.addProperty("vx", 0.0);
        o.addProperty("vy", 0.0);
        o.addProperty("vz", 0.0);
        o.addProperty("yaw", yaw);
        o.addProperty("pitch", 0.0);
        o.addProperty("onGround", true);
        o.addProperty("controllable", true);
        o.addProperty("inputForward", 1.0);
        o.addProperty("inputJump", true);
        return o;
    }

    @Test
    void progressTracksCurrentStepPathTicksAndCompletedSteps() {
        ProgramNode root = new ProgramNode.Sequence(List.of(
                new ProgramNode.Move(MovementMode.WALK, goal(2)),
                new ProgramNode.Wait(2),
                new ProgramNode.LookAt(90f, 0f)));
        GeoPathTaskSession session = new GeoPathTaskSession(compile(root, Map.of()));
        FakeHost host = new FakeHost();
        host.moveTicks = 2;
        session.start();

        session.tick(host);
        GeoPathTaskSession.Progress first = session.progress();
        assertTrue(first.currentStep().startsWith("Move("), first.currentStep());
        assertTrue(first.currentStepPath().contains("Sequence[0]"), first.currentStepPath());
        assertTrue(first.currentStepPath().contains("Move("), first.currentStepPath());
        assertEquals(1, first.currentStepTicks());
        assertEquals(0, first.stepsCompleted());
        assertTrue(first.stackDepth() > 0);
        assertTrue(session.trail().contains("Move("));

        int guard = 0;
        while (session.state() == GeoPathTaskSession.State.RUNNING && guard++ < 20) session.tick(host);
        assertEquals(GeoPathTaskSession.State.COMPLETED, session.state());
        assertTrue(session.trail().contains("LookAt("), "completed trail=" + session.trail());
        GeoPathTaskSession.Progress done = session.progress();
        assertEquals(3, done.stepsCompleted());
        assertFalse(session.trail().isEmpty(), "completed task keeps its last path in trail()");
    }

    @Test
    void nestedCompiledSequencePathIncludesParentFrames() {
        Map<String, ProgramNode> subs = Map.of("go", new ProgramNode.Sequence(List.of(
                new ProgramNode.Wait(2))));
        ProgramNode root = new ProgramNode.Sequence(List.of(
                new ProgramNode.Task("go", Map.of()),
                new ProgramNode.Wait(1)));
        GeoPathTaskSession session = new GeoPathTaskSession(compile(root, subs));
        FakeHost host = new FakeHost();
        session.start();
        session.tick(host);
        GeoPathTaskSession.Progress p = session.progress();
        // The compiler inlines a parameterless Task: the path still exposes both nested
        // Sequence frames and the active Wait step.
        assertTrue(p.currentStepPath().startsWith("Sequence[0]/Sequence[0]/"), p.currentStepPath());
        assertTrue(p.currentStepPath().contains("Wait(2)"), p.currentStepPath());
        assertEquals(1, p.currentStepTicks());
        assertTrue(p.stackDepth() >= 3, "nested stack depth=" + p.stackDepth());
    }

    @Test
    void failureProgressKeepsFailingStepAndPath() {
        ProgramNode root = new ProgramNode.Retry(1, new ProgramNode.Sequence(List.of(
                new ProgramNode.Move(MovementMode.WALK, goal(2)),
                new ProgramNode.Wait(1))));
        GeoPathTaskSession session = new GeoPathTaskSession(compile(root, Map.of()));
        FakeHost host = new FakeHost();
        host.moveFails = true;
        session.start();
        session.tick(host);
        assertEquals(GeoPathTaskSession.State.FAILED, session.state());
        GeoPathTaskSession.Progress p = session.progress();
        assertTrue(p.currentStep().startsWith("Move("), p.currentStep());
        assertTrue(p.currentStepPath().contains("Move("), p.currentStepPath());
        assertTrue(session.trail().contains("Move("), session.trail());
        assertTrue(session.detail().contains("move failed") || session.detail().contains("retry"), session.detail());
    }

    @Test
    void modifyPreservesPausedUntilResume() {
        GeoPathTaskSession session = new GeoPathTaskSession(compile(
                new ProgramNode.Move(MovementMode.WALK, goal(3)), Map.of()));
        FakeHost host = new FakeHost();
        host.moveTicks = 10;
        session.start();
        session.tick(host);
        assertTrue(session.pause());
        assertEquals(GeoPathTaskSession.State.PAUSED, session.state());
        int released = host.released;
        ProgramNode modified = new ProgramNode.Wait(1);
        assertTrue(session.modify(compile(modified, Map.of()), 0));
        assertEquals(GeoPathTaskSession.State.PAUSED, session.state());
        assertEquals(1, session.version());
        assertEquals(released + 1, host.released, "modify releases input");
        session.tick(host);
        assertEquals(GeoPathTaskSession.State.PAUSED, session.state(), "modified paused task must not advance");
        assertTrue(session.resume());
        for (int i = 0; i < 5 && session.state() == GeoPathTaskSession.State.RUNNING; i++) session.tick(host);
        assertEquals(GeoPathTaskSession.State.COMPLETED, session.state());
    }

    @Test
    void tickDrivenHostAppliesMessagesWithoutBlockingAndUsesLatestState() {
        BridgeWorldStateSource source = new BridgeWorldStateSource();
        GeoPathTaskBridgeHost host = new GeoPathTaskBridgeHost(null, source,
                -10, 60, -10, 10, 70, 10, true);
        assertTrue(host.tickDriven());
        assertNull(host.lastState());
        assertFalse(host.lookSettled(20f, 0f));

        // Non-player world message is applied to the source and returns null.
        JsonObject world = new JsonObject();
        world.addProperty("type", "world_state");
        world.addProperty("worldToken", "tok-1");
        world.addProperty("dimension", "minecraft:overworld");
        assertNull(host.applyMessage(world));
        assertEquals("tok-1", host.worldIdentity());
        assertEquals("minecraft:overworld", host.worldDimension());

        PlayerState st = host.applyMessage(playerState(120L, 1.25, 20f));
        assertNotNull(st);
        assertEquals(1.25, host.lastState().x(), 1e-9);
        assertEquals(1.0f, host.lastInputForward(), 1e-6f);
        assertTrue(host.lastInputJump());
        assertTrue(host.lookSettled(20f, 0f));
        assertFalse(host.lookSettled(90f, 0f));
        assertFalse(host.inputHeld());
        // Non-player messages (e.g. blocks_snapshot / world_state) must not replace last/tick.
        JsonObject blocks = new JsonObject();
        blocks.addProperty("type", "blocks_snapshot");
        assertNull(host.applyMessage(blocks));
        assertEquals(1.25, host.lastState().x(), 1e-9);
        assertNull(host.applyMessage(world));
        assertEquals(1.25, host.lastState().x(), 1e-9);

        // releaseInput is safe/idempotent, and tick-driven move without state fails fast (no read).
        host.releaseInput();
        assertFalse(host.inputHeld());
        GeoPathTaskBridgeHost empty = new GeoPathTaskBridgeHost(null, source,
                -10, 60, -10, 10, 70, 10, true);
        assertEquals(GeoPathTaskSession.MoveStatus.FAILED,
                empty.move(goal(2), MovementMode.WALK, 0L));
        assertTrue(empty.note().contains("no player_state"));
    }
}
