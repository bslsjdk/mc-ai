package io.mcai.geopath;

import io.geopath3d.program.ProgramCompiler.CompiledProgram;
import io.geopath3d.program.ConditionEvaluator;
import io.geopath3d.program.ProgramNode;
import io.geopath3d.program.ProgramState;

import java.util.ArrayList;
import java.util.List;
import java.util.Map;

/**
 * Tick-driven interpreter for a {@link CompiledProgram}: the caller advances it one step per
 * client tick through {@link Host}. The runner never touches the world; Move/Wait/LookAt are
 * delegated to the host (navigation session / input injection) and conditions are evaluated on
 * the host-supplied {@link ProgramState}.
 */
public final class GeoPathProgramRunner {
    public record Result(boolean ok, String note) {
    }

    /** World-facing operations the task runtime provides. */
    public interface Host {
        /** Starts/continues navigating to the goal; true when ARRIVED, false when STALE/FAILED. */
        boolean moveTo(io.geopath3d.api.goal.GoalSpec goal);

        /** Mode-aware move; legacy hosts support WALK only. */
        default boolean moveTo(io.geopath3d.api.goal.GoalSpec goal, io.geopath3d.api.MovementMode mode) {
            return mode == io.geopath3d.api.MovementMode.WALK && moveTo(goal);
        }

        /** Requests the given orientation (set_look). */
        void lookAt(float yawDegrees, float pitchDegrees);

        /** Waits the given number of client ticks; returns false if the session was interrupted. */
        boolean waitTicks(int ticks);

        /** Current program state (player position, velocity, tick, blocks, entities, variables). */
        ProgramState state();
    }

    private final CompiledProgram program;
    private final Host host;
    private final Map<String, ProgramNode> subroutines;
    private int steps;
    private final long stepBound;
    private final List<String> trail = new ArrayList<>();
    private String note = "";

    public GeoPathProgramRunner(CompiledProgram program, Host host) {
        if (program == null || host == null) throw new IllegalArgumentException("program and host required");
        this.program = program;
        this.host = host;
        this.subroutines = program.subroutines();
        this.stepBound = Math.max(1, program.stepBound());
    }

    public Result run() {
        try {
            boolean ok = runNode(program.root(), 0);
            if (!ok && !trail.isEmpty()) {
                return new Result(false, String.join("/", trail) + ": " + note);
            }
            return new Result(ok, ok ? "program complete" : note);
        } catch (RuntimeException e) {
            return new Result(false, "program error: " + e);
        }
    }

    private boolean runNode(ProgramNode node, int depth) {
        if (depth > 64) {
            note = "program depth exceeded";
            return false;
        }
        if (node instanceof ProgramNode.Sequence sequence) {
            for (int i = 0; i < sequence.steps().size(); i++) {
                trail.add("Sequence[" + i + "]");
                boolean ok = runNode(sequence.steps().get(i), depth + 1);
                trail.remove(trail.size() - 1);
                if (!ok) return false;
            }
            return true;
        }
        if (node instanceof ProgramNode.Move move) {
            if (!countStep()) return false;
            boolean ok = host.moveTo(move.goal(), move.mode());
            if (!ok) note = "move failed: " + move.goal();
            return ok;
        }
        if (node instanceof ProgramNode.Wait wait) {
            return countStep() && host.waitTicks(wait.ticks());
        }
        if (node instanceof ProgramNode.LookAt look) {
            if (!countStep()) return false;
            host.lookAt(look.yawDegrees(), look.pitchDegrees());
            return true;
        }
        if (node instanceof ProgramNode.Stop) {
            return countStep();
        }
        if (node instanceof ProgramNode.Conditional conditional) {
            boolean branch = ConditionEvaluator.evaluate(conditional.condition(), host.state());
            trail.add(branch ? "Conditional[then]" : "Conditional[else]");
            boolean ok = branch
                    ? runNode(conditional.thenBranch(), depth + 1)
                    : conditional.elseBranch() == null || runNode(conditional.elseBranch(), depth + 1);
            trail.remove(trail.size() - 1);
            return ok;
        }
        if (node instanceof ProgramNode.Loop loop) {
            for (int i = 0; i < loop.maxIterations(); i++) {
                if (loop.until() != null && ConditionEvaluator.evaluate(loop.until(), host.state())) {
                    return true;
                }
                trail.add("Loop[" + i + "]");
                boolean ok = runNode(loop.body(), depth + 1);
                trail.remove(trail.size() - 1);
                if (!ok) return false;
            }
            return loop.until() == null
                    || ConditionEvaluator.evaluate(loop.until(), host.state());
        }
        if (node instanceof ProgramNode.NestedLoop nested) {
            for (int outer = 0; outer < nested.maxOuterIterations(); outer++) {
                for (int inner = 0; inner < nested.maxInnerIterations(); inner++) {
                    if (nested.until() != null && ConditionEvaluator.evaluate(nested.until(), host.state())) {
                        return true;
                    }
                    if (!runNode(nested.body(), depth + 1)) return false;
                }
            }
            return true;
        }
        if (node instanceof ProgramNode.Retry retry) {
            for (int attempt = 1; attempt <= retry.maxAttempts(); attempt++) {
                trail.add("Retry[" + attempt + "]");
                boolean ok = runNode(retry.body(), depth + 1);
                trail.remove(trail.size() - 1);
                if (ok) return true;
            }
            note = "retry attempts exhausted (" + retry.maxAttempts() + ")";
            return false;
        }
        if (node instanceof ProgramNode.Fallback fallback) {
            for (int i = 0; i < fallback.alternatives().size(); i++) {
                trail.add("Fallback[" + i + "]");
                boolean ok = runNode(fallback.alternatives().get(i), depth + 1);
                trail.remove(trail.size() - 1);
                if (ok) return true;
            }
            note = "all fallback alternatives failed";
            return false;
        }
        if (node instanceof ProgramNode.Task task) {
            return runSubroutine(task.name(), depth);
        }
        if (node instanceof ProgramNode.Subtask subtask) {
            return runSubroutine(subtask.name(), depth);
        }
        note = "unsupported program node: " + node.getClass().getSimpleName();
        return false;
    }

    private boolean countStep() {
        if (++steps > stepBound) {
            note = "program step bound exceeded";
            return false;
        }
        return true;
    }

    private boolean runSubroutine(String name, int depth) {
        ProgramNode body = subroutines.get(name);
        if (body == null) {
            note = "unknown subroutine: " + name;
            return false;
        }
        return runNode(body, depth + 1);
    }
}
