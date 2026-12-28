package io.mcai.geopath;

import io.geopath3d.api.Capabilities;
import io.geopath3d.api.GeoPath3D;
import io.geopath3d.api.goal.GoalSpec;
import io.geopath3d.math.Vector3;
import io.geopath3d.program.Condition;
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

class GeoPathProgramRunnerTest {
    private static final class FakeHost implements GeoPathProgramRunner.Host {
        final List<String> calls = new ArrayList<>();
        long tick = 0;
        int moves;
        int maxMoves = 10;
        int failFirstMoves = 0;

        @Override public boolean moveTo(GoalSpec goal) {
            calls.add("move");
            moves++;
            if (moves <= failFirstMoves) return false;
            return moves <= maxMoves;
        }

        @Override public void lookAt(float yawDegrees, float pitchDegrees) {
            calls.add("look " + (int) yawDegrees + "," + (int) pitchDegrees);
        }

        @Override public boolean waitTicks(int ticks) {
            calls.add("wait " + ticks);
            tick += ticks;
            return true;
        }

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

    @Test
    void runsSequenceMoveWaitLookAndConditional() {
        GoalSpec first = new GoalSpec.WorldPosition(new Vector3(2, 64, 0));
        GoalSpec thenGoal = new GoalSpec.WorldPosition(new Vector3(4, 64, 0));
        GoalSpec elseGoal = new GoalSpec.WorldPosition(new Vector3(9, 64, 0));
        ProgramNode root = new ProgramNode.Sequence(List.of(
                new ProgramNode.Move(io.geopath3d.api.MovementMode.WALK, first),
                new ProgramNode.Wait(5),
                new ProgramNode.LookAt(90f, 0f),
                new ProgramNode.Conditional(new Condition.TickAtLeast(5),
                        new ProgramNode.Move(io.geopath3d.api.MovementMode.WALK, thenGoal),
                        new ProgramNode.Move(io.geopath3d.api.MovementMode.WALK, elseGoal))));
        FakeHost host = new FakeHost();
        GeoPathProgramRunner.Result result = new GeoPathProgramRunner(compile(root, Map.of()), host).run();
        assertTrue(result.ok(), result.note());
        assertEquals(List.of("move", "wait 5", "look 90,0", "move"), host.calls);
    }

    @Test
    void retryAndFallbackAndSubroutine() {
        GoalSpec goal = new GoalSpec.WorldPosition(new Vector3(2, 64, 0));
        ProgramNode sub = new ProgramNode.Move(io.geopath3d.api.MovementMode.WALK, goal);
        ProgramNode root = new ProgramNode.Retry(3, new ProgramNode.Fallback(List.of(
                new ProgramNode.Move(io.geopath3d.api.MovementMode.WALK, goal),
                new ProgramNode.Task("go", Map.of()))));
        FakeHost host = new FakeHost();
        host.maxMoves = 10;
        host.failFirstMoves = 1;
        GeoPathProgramRunner.Result result = new GeoPathProgramRunner(compile(root, Map.of("go", sub)), host).run();
        assertTrue(result.ok(), result.note());
        assertTrue(host.calls.size() >= 2);
    }

    @Test
    void failsWhenRetryExhausted() {
        GoalSpec goal = new GoalSpec.WorldPosition(new Vector3(2, 64, 0));
        ProgramNode root = new ProgramNode.Retry(2, new ProgramNode.Move(io.geopath3d.api.MovementMode.WALK, goal));
        FakeHost host = new FakeHost();
        host.maxMoves = 0;
        GeoPathProgramRunner.Result result = new GeoPathProgramRunner(compile(root, Map.of()), host).run();
        assertFalse(result.ok());
        assertEquals(2, host.calls.size());
    }
}
