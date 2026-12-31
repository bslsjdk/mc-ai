package io.mcai.geopath;

import io.geopath3d.api.goal.GoalSpec;
import io.geopath3d.program.Condition;
import io.geopath3d.program.ConditionEvaluator;
import io.geopath3d.program.ProgramCompiler.CompiledProgram;
import io.geopath3d.program.ProgramNode;
import io.geopath3d.program.ProgramState;

import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Deque;
import java.util.List;
import java.util.Map;

/**
 * Tick-driven task runtime for a {@link CompiledProgram} with the task lifecycle operations
 * PAUSE / RESUME / CANCEL / MODIFY. Unlike {@link GeoPathProgramRunner} (one blocking call per
 * program), this session advances one primitive step per {@link #tick(Host)} so a running task
 * can be paused between ticks (input released), resumed, cancelled, or replaced by a modified
 * program with optimistic concurrency ({@code expectedVersion}). The program itself is never
 * mutated by the runtime; MODIFY bumps {@code version} and restarts interpretation on the new
 * program.
 */
public final class GeoPathTaskSession {
    public enum State { CREATED, RUNNING, PAUSED, COMPLETED, FAILED, CANCELLED }

    public enum MoveStatus { RUNNING, ARRIVED, FAILED }

    /** Result of one tick. */
    public record Result(State state, String detail, int version) {
        public boolean running() { return state == State.RUNNING; }
        public boolean finished() { return state == State.COMPLETED; }
    }

    /** Observable execution progress for task-service status responses. */
    public record Progress(String currentStep, String currentStepPath, long currentStepTicks,
                           long stepsCompleted, int stackDepth) {
    }

    /** World-facing operations for one tick; Move is async and advanced on every tick. */
    public interface Host {
        MoveStatus move(GoalSpec goal, long tick);

        /** Mode-aware move; legacy hosts support WALK only. */
        default MoveStatus move(GoalSpec goal, io.geopath3d.api.MovementMode mode, long tick) {
            return mode == io.geopath3d.api.MovementMode.WALK ? move(goal, tick) : MoveStatus.FAILED;
        }

        void lookAt(float yawDegrees, float pitchDegrees);

        boolean lookSettled(float yawDegrees, float pitchDegrees);

        void releaseInput();

        ProgramState state();
    }

    private interface Frame {
        String label();
    }

    private static final class NodeFrame implements Frame {
        final ProgramNode node;

        NodeFrame(ProgramNode node) { this.node = node; }

        public String label() { return "Node"; }
    }

    private static final class SeqFrame implements Frame {
        final List<ProgramNode> steps;
        int index;

        SeqFrame(List<ProgramNode> steps) { this.steps = steps; }

        public String label() { return "Sequence[" + Math.max(0, index - 1) + "]"; }
    }

    private static final class LoopFrame implements Frame {
        final int maxIterations;
        final Condition until;
        final ProgramNode body;
        int remaining;
        int iteration;

        LoopFrame(ProgramNode.Loop loop) {
            this.maxIterations = loop.maxIterations();
            this.until = loop.until();
            this.body = loop.body();
            this.remaining = loop.maxIterations();
        }

        public String label() { return "Loop[" + Math.max(0, iteration - 1) + "]"; }
    }

    private static final class NestedFrame implements Frame {
        final int maxOuter;
        final int maxInner;
        final Condition until;
        final ProgramNode body;
        int outerLeft;
        int innerLeft;

        NestedFrame(ProgramNode.NestedLoop nested) {
            this.maxOuter = nested.maxOuterIterations();
            this.maxInner = nested.maxInnerIterations();
            this.until = nested.until();
            this.body = nested.body();
            this.outerLeft = nested.maxOuterIterations();
            this.innerLeft = nested.maxInnerIterations();
        }

        public String label() { return "NestedLoop"; }
    }

    private static final class RetryFrame implements Frame {
        final ProgramNode body;
        int attemptsLeft;
        int attempt;
        boolean inBody;

        RetryFrame(ProgramNode.Retry retry) {
            this.body = retry.body();
            this.attemptsLeft = retry.maxAttempts();
        }

        public String label() { return "Retry[" + Math.max(1, attempt) + "]"; }
    }

    private static final class FallbackFrame implements Frame {
        final List<ProgramNode> alternatives;
        int index;
        boolean inBody;

        FallbackFrame(List<ProgramNode> alternatives) { this.alternatives = alternatives; }

        public String label() { return "Fallback[" + Math.max(0, index - 1) + "]"; }
    }

    private static final class SubFrame implements Frame {
        final String name;
        final int depth;
        boolean inBody;

        SubFrame(String name, int depth) {
            this.name = name;
            this.depth = depth;
        }

        public String label() { return "Subroutine[" + name + "]"; }
    }

    private static final class PrimFrame implements Frame {
        final ProgramNode node;
        long remaining;
        boolean started;
        boolean lookRequested;
        long ticks;

        PrimFrame(ProgramNode node) { this.node = node; }

        public String label() { return node.getClass().getSimpleName(); }
    }

    private CompiledProgram program;
    private Map<String, ProgramNode> subroutines;
    private long stepBound;
    private final Deque<Frame> stack = new ArrayDeque<>();
    private State state = State.CREATED;
    private String detail = "";
    private int version;
    private long steps;
    private long completedSteps;
    private String failedPath = "";
    private String failedStep = "";
    private long failedStepTicks = 0L;
    private String lastActivePath = "";
    private Host host;

    public GeoPathTaskSession(CompiledProgram program) {
        if (program == null) throw new IllegalArgumentException("program required");
        this.program = program;
        this.subroutines = program.subroutines();
        this.stepBound = Math.max(1, program.stepBound());
        resetStack();
    }

    public State state() { return state; }

    public String detail() { return detail; }

    public int version() { return version; }

    public String trail() {
        if (state == State.FAILED && !failedPath.isEmpty()) return failedPath;
        String path = currentPath();
        if (path.isEmpty() && !lastActivePath.isEmpty()) return lastActivePath;
        return path;
    }

    /** Current observable progress (current step, full path, step ticks, completed steps, depth). */
    public Progress progress() {
        if (state == State.FAILED && !failedPath.isEmpty()) {
            return new Progress(failedStep, failedPath, failedStepTicks, completedSteps, 0);
        }
        PrimFrame prim = activePrimitive();
        String path = currentPath();
        if (!path.isEmpty()) lastActivePath = path;
        return new Progress(prim == null ? "" : stepText(prim.node), path,
                prim == null ? 0L : prim.ticks, completedSteps, stack.size());
    }

    private void resetStack() {
        stack.clear();
        stack.push(new NodeFrame(program.root()));
        steps = 0;
        completedSteps = 0;
        failedPath = "";
        failedStep = "";
        failedStepTicks = 0L;
        lastActivePath = "";
    }

    private PrimFrame activePrimitive() {
        for (Frame frame : stack) {
            if (frame instanceof PrimFrame prim) return prim;
        }
        return null;
    }

    private String currentPath() {
        if (state == State.FAILED && !failedPath.isEmpty()) return failedPath;
        List<Frame> ordered = new ArrayList<>();
        for (Frame frame : stack) ordered.add(frame);
        // Deque push puts stack top first; path is root -> ... -> current top.
        StringBuilder out = new StringBuilder();
        for (int i = ordered.size() - 1; i >= 0; i--) {
            Frame frame = ordered.get(i);
            if (frame instanceof NodeFrame) continue;
            String label = frame instanceof PrimFrame prim ? stepText(prim.node) : frame.label();
            if (out.length() > 0) out.append('/');
            out.append(label);
        }
        return out.toString();
    }

    private static String stepText(ProgramNode node) {
        if (node instanceof ProgramNode.Move move) {
            return "Move(" + move.mode() + " -> " + move.goal() + ")";
        }
        if (node instanceof ProgramNode.Wait wait) {
            return "Wait(" + wait.ticks() + ")";
        }
        if (node instanceof ProgramNode.LookAt look) {
            return "LookAt(" + look.yawDegrees() + "," + look.pitchDegrees() + ")";
        }
        if (node instanceof ProgramNode.Stop) return "Stop";
        return node.getClass().getSimpleName();
    }

    /** Starts a CREATED task. */
    public boolean start() {
        if (state != State.CREATED) return false;
        state = State.RUNNING;
        return true;
    }

    /** PAUSE: stops advancing and releases movement input; effective immediately. */
    public boolean pause() {
        if (state != State.RUNNING) return false;
        state = State.PAUSED;
        if (host != null) host.releaseInput();
        return true;
    }

    /** RESUME: continues from the paused step on the next tick. */
    public boolean resume() {
        if (state != State.PAUSED) return false;
        state = State.RUNNING;
        return true;
    }

    /** CANCEL: terminal, releases input and drops the remaining program. */
    public boolean cancel() {
        if (state == State.COMPLETED || state == State.FAILED || state == State.CANCELLED) return false;
        state = State.CANCELLED;
        detail = "cancelled";
        stack.clear();
        if (host != null) host.releaseInput();
        return true;
    }

    /**
     * MODIFY: replaces the running program when {@code expectedVersion} matches the current
     * version (optimistic concurrency). Version bumps on success and interpretation restarts at
     * the new root. Rejected (returns false) for terminal tasks or a stale version.
     */
    public boolean modify(CompiledProgram modified, int expectedVersion) {
        if (modified == null) throw new IllegalArgumentException("modified program required");
        if (state == State.COMPLETED || state == State.FAILED || state == State.CANCELLED) return false;
        if (expectedVersion != version) return false;
        boolean wasPaused = state == State.PAUSED;
        this.program = modified;
        this.subroutines = modified.subroutines();
        this.stepBound = Math.max(1, modified.stepBound());
        version++;
        detail = "";
        resetStack();
        // MODIFY preserves PAUSED: a paused task restarts the new program but does not advance
        // until an explicit resume. Running tasks continue immediately.
        state = wasPaused ? State.PAUSED : State.RUNNING;
        if (host != null) host.releaseInput();
        return true;
    }

    /** Advances the task by one tick. No-op unless RUNNING. */
    public Result tick(Host host) {
        if (host == null) throw new IllegalArgumentException("host required");
        this.host = host;
        if (state == State.CREATED) state = State.RUNNING;
        if (state != State.RUNNING) {
            return new Result(state, detail, version);
        }
        try {
            while (true) {
                if (stack.isEmpty()) {
                    state = State.COMPLETED;
                    detail = "program complete";
                    return new Result(state, detail, version);
                }
                Frame top = stack.peek();
                if (top instanceof SubFrame sub) {
                    if (sub.inBody) {
                        stack.pop();
                        continue;
                    }
                    ProgramNode body = subroutines.get(sub.name);
                    if (body == null) {
                        fail("unknown subroutine: " + sub.name);
                        if (state != State.RUNNING) return new Result(state, detail, version);
                        continue;
                    }
                    if (sub.depth > 64) {
                        fail("program depth exceeded");
                        if (state != State.RUNNING) return new Result(state, detail, version);
                        continue;
                    }
                    sub.inBody = true;
                    stack.push(new NodeFrame(body));
                    continue;
                }
                if (top instanceof PrimFrame prim) {
                    boolean done = stepPrimitive(prim, host);
                    if (done) {
                        String donePath = currentPath();
                        if (!donePath.isEmpty()) lastActivePath = donePath;
                        completedSteps++;
                        stack.pop();
                        continue;
                    }
                    return new Result(state, detail, version);
                }
                stack.pop();
                if (top instanceof NodeFrame node) {
                    expand(node.node);
                } else if (top instanceof SeqFrame seq) {
                    if (seq.index < seq.steps.size()) {
                        ProgramNode next = seq.steps.get(seq.index);
                        seq.index++;
                        stack.push(seq);
                        stack.push(new NodeFrame(next));
                    }
                } else if (top instanceof LoopFrame loop) {
                    if (loop.until != null && ConditionEvaluator.evaluate(loop.until, host.state())) {
                        continue;
                    }
                    if (loop.remaining <= 0) {
                        if (loop.until != null) {
                            fail("loop until-condition not satisfied after " + loop.maxIterations + " iterations");
                        }
                        continue;
                    }
                    loop.remaining--;
                    loop.iteration++;
                    stack.push(loop);
                    stack.push(new NodeFrame(loop.body));
                } else if (top instanceof NestedFrame nested) {
                    if (nested.until != null && ConditionEvaluator.evaluate(nested.until, host.state())) {
                        continue;
                    }
                    if (nested.outerLeft <= 0) continue;
                    if (nested.innerLeft <= 0) {
                        nested.outerLeft--;
                        nested.innerLeft = nested.maxInner;
                        if (nested.outerLeft <= 0) continue;
                    }
                    nested.innerLeft--;
                    stack.push(nested);
                    stack.push(new NodeFrame(nested.body));
                } else if (top instanceof RetryFrame retry) {
                    if (retry.inBody) {
                        // The body completed successfully: the retry frame is done.
                        retry.inBody = false;
                        continue;
                    }
                    if (retry.attemptsLeft <= 0) {
                        fail("retry attempts exhausted (" + retry.attempt + ")");
                        if (state != State.RUNNING) return new Result(state, detail, version);
                        continue;
                    }
                    retry.attemptsLeft--;
                    retry.attempt++;
                    retry.inBody = true;
                    stack.push(retry);
                    stack.push(new NodeFrame(retry.body));
                } else if (top instanceof FallbackFrame fallback) {
                    if (fallback.inBody) {
                        // The chosen alternative completed successfully: done.
                        fallback.inBody = false;
                        continue;
                    }
                    if (fallback.index >= fallback.alternatives.size()) {
                        fail("all fallback alternatives failed");
                        if (state != State.RUNNING) return new Result(state, detail, version);
                        continue;
                    }
                    ProgramNode alt = fallback.alternatives.get(fallback.index);
                    fallback.index++;
                    fallback.inBody = true;
                    stack.push(fallback);
                    stack.push(new NodeFrame(alt));
                }
                if (state != State.RUNNING) return new Result(state, detail, version);
            }
        } catch (RuntimeException e) {
            state = State.FAILED;
            detail = "program error: " + e;
            return new Result(state, detail, version);
        }
    }

    private void expand(ProgramNode node) {
        if (node instanceof ProgramNode.Sequence sequence) {
            stack.push(new SeqFrame(sequence.steps()));
        } else if (node instanceof ProgramNode.Loop loop) {
            stack.push(new LoopFrame(loop));
        } else if (node instanceof ProgramNode.NestedLoop nested) {
            stack.push(new NestedFrame(nested));
        } else if (node instanceof ProgramNode.Conditional conditional) {
            boolean branch = ConditionEvaluator.evaluate(conditional.condition(), host.state());
            if (branch) {
                stack.push(new NodeFrame(conditional.thenBranch()));
            } else if (conditional.elseBranch() != null) {
                stack.push(new NodeFrame(conditional.elseBranch()));
            }
        } else if (node instanceof ProgramNode.Retry retry) {
            stack.push(new RetryFrame(retry));
        } else if (node instanceof ProgramNode.Fallback fallback) {
            stack.push(new FallbackFrame(fallback.alternatives()));
        } else if (node instanceof ProgramNode.Task task) {
            stack.push(new SubFrame(task.name(), 0));
        } else if (node instanceof ProgramNode.Subtask subtask) {
            stack.push(new SubFrame(subtask.name(), 0));
        } else {
            PrimFrame prim = new PrimFrame(node);
            if (node instanceof ProgramNode.Wait wait) prim.remaining = wait.ticks();
            stack.push(prim);
        }
    }

    private boolean stepPrimitive(PrimFrame prim, Host host) {
        if (!prim.started) {
            prim.started = true;
            if (++steps > stepBound) {
                fail("program step bound exceeded");
                return false;
            }
        }
        prim.ticks++;
        ProgramNode node = prim.node;
        if (node instanceof ProgramNode.Stop) return true;
        if (node instanceof ProgramNode.Wait) {
            if (prim.remaining <= 0) return true;
            prim.remaining--;
            return prim.remaining <= 0;
        }
        if (node instanceof ProgramNode.Move move) {
            MoveStatus status = host.move(move.goal(), move.mode(), host.state().tick());
            if (status == MoveStatus.ARRIVED) return true;
            if (status == MoveStatus.FAILED) {
                fail("move failed: " + move.goal());
            }
            return false;
        }
        if (node instanceof ProgramNode.LookAt look) {
            if (!prim.lookRequested) {
                prim.lookRequested = true;
                host.lookAt(look.yawDegrees(), look.pitchDegrees());
            }
            if (host.lookSettled(look.yawDegrees(), look.pitchDegrees())) return true;
            if (prim.ticks >= 60) {
                fail("look did not settle");
            }
            return false;
        }
        fail("unsupported program node: " + node.getClass().getSimpleName());
        return false;
    }

    /** Propagates a failure to the nearest Retry/Fallback frame, otherwise fails the task. */
    private void fail(String note) {
        PrimFrame failing = activePrimitive();
        if (failing != null) {
            failedStep = stepText(failing.node);
            failedStepTicks = failing.ticks;
        } else {
            failedStep = "";
            failedStepTicks = 0L;
        }
        failedPath = currentPath();
        if (failedPath.isEmpty() && failing != null) failedPath = stepText(failing.node);
        while (!stack.isEmpty()) {
            Frame frame = stack.pop();
            if (frame instanceof RetryFrame retry && retry.attemptsLeft > 0) {
                retry.inBody = false;
                stack.push(retry);
                return;
            }
            if (frame instanceof FallbackFrame fallback && fallback.index < fallback.alternatives.size()) {
                fallback.inBody = false;
                stack.push(fallback);
                return;
            }
        }
        // Keep failedPath captured above: after the stack unwinds there is no live path left.
        state = State.FAILED;
        detail = note;
    }
}
