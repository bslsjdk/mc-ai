package io.mcai.runtime;

/**
 * Shared pure-Java runtime state/tick/event implementation for loader adapters.
 *
 * <p>All mutating methods are expected to be called on the client main thread. The class has no
 * dependency on any game or loader type.
 */
public abstract class AbstractRuntimeAdapter implements RuntimeAdapter {
    private final RuntimeDescriptor descriptor;
    private final RuntimeStateMachine stateMachine = new RuntimeStateMachine(RuntimeState.CLIENT_STARTING);
    private final RuntimeEventDispatcher dispatcher = new RuntimeEventDispatcher();
    private long tick;
    private long eventSequence;
    private long sessionId;
    private String dimensionId = "";

    protected AbstractRuntimeAdapter(RuntimeDescriptor descriptor) {
        if (descriptor == null) {
            throw new IllegalArgumentException("descriptor must not be null");
        }
        this.descriptor = descriptor;
    }

    @Override
    public final RuntimeDescriptor descriptor() {
        return descriptor;
    }

    @Override
    public final RuntimeSnapshot snapshot() {
        return new RuntimeSnapshot(stateMachine.state(), descriptor.gameVersion(), dimensionId,
                sessionId, tick, eventSequence);
    }

    @Override
    public final void addListener(RuntimeEventListener listener) {
        dispatcher.addListener(listener);
    }

    @Override
    public final void removeListener(RuntimeEventListener listener) {
        dispatcher.removeListener(listener);
    }

    @Override
    public final int listenerCount() {
        return dispatcher.listenerCount();
    }

    /** Optional error hook for listener failures; never called on the hot tick path. */
    public final void setListenerErrorHandler(java.util.function.Consumer<Throwable> handler) {
        dispatcher.setErrorHandler(handler);
    }

    /** Advances the monotonic client tick counter; called once per client tick. */
    protected final void advanceTick() {
        tick++;
    }

    /** Transitions state, validates the transition and emits a STATE_CHANGED event. */
    protected final void transition(RuntimeState next) {
        RuntimeState previous = stateMachine.state();
        stateMachine.transitionTo(next);
        emit(RuntimeEventType.STATE_CHANGED, previous, next, "");
    }

    protected final void markClientReady() {
        transition(RuntimeState.CLIENT_READY);
    }

    /** Enters a world session: increments the session id and sets the generic dimension id. */
    protected final void joinWorld(String dimension) {
        requireDimension(dimension);
        RuntimeState previous = stateMachine.state();
        if (previous != RuntimeState.CLIENT_READY && previous != RuntimeState.WORLD_DISCONNECTED) {
            throw new IllegalStateException("Cannot join world from state " + previous);
        }
        sessionId++;
        dimensionId = dimension;
        stateMachine.transitionTo(RuntimeState.IN_WORLD);
        emit(RuntimeEventType.STATE_CHANGED, previous, RuntimeState.IN_WORLD, "");
        emit(RuntimeEventType.SESSION_JOINED, RuntimeState.IN_WORLD, RuntimeState.IN_WORLD, "");
    }

    /** Leaves the current world session; dimension and session id become empty/zero. */
    protected final void leaveWorld() {
        RuntimeState previous = stateMachine.state();
        if (previous != RuntimeState.IN_WORLD) {
            throw new IllegalStateException("Cannot leave world from state " + previous);
        }
        String oldDimension = dimensionId;
        long oldSession = sessionId;
        dimensionId = "";
        sessionId = 0;
        stateMachine.transitionTo(RuntimeState.WORLD_DISCONNECTED);
        emit(RuntimeEventType.STATE_CHANGED, previous, RuntimeState.WORLD_DISCONNECTED, "");
        emit(RuntimeEventType.SESSION_LEFT, RuntimeState.WORLD_DISCONNECTED, RuntimeState.WORLD_DISCONNECTED,
                "left " + oldDimension + " session " + oldSession);
    }

    /** Changes the dimension while staying in the same world session. */
    protected final void changeDimension(String dimension) {
        requireDimension(dimension);
        if (stateMachine.state() != RuntimeState.IN_WORLD) {
            throw new IllegalStateException("Cannot change dimension in state " + stateMachine.state());
        }
        dimensionId = dimension;
        emit(RuntimeEventType.DIMENSION_CHANGED, RuntimeState.IN_WORLD, RuntimeState.IN_WORLD, "");
    }

    protected final void markClientStopping() {
        if (stateMachine.state() == RuntimeState.IN_WORLD) {
            dimensionId = "";
            sessionId = 0;
        }
        transition(RuntimeState.CLIENT_STOPPING);
    }

    protected final void markClientStopped() {
        transition(RuntimeState.CLIENT_STOPPED);
    }

    /** Records a failure without throwing; idempotent once the runtime is already failed. */
    protected final void fail(String detail) {
        RuntimeState current = stateMachine.state();
        if (current == RuntimeState.FAILED || current == RuntimeState.CLIENT_STOPPED) {
            return;
        }
        RuntimeState previous = current;
        stateMachine.transitionTo(RuntimeState.FAILED);
        dimensionId = "";
        sessionId = 0;
        emit(RuntimeEventType.STATE_CHANGED, previous, RuntimeState.FAILED,
                detail == null ? "" : detail);
    }

    private void emit(RuntimeEventType type, RuntimeState previous, RuntimeState current, String detail) {
        long sequence = ++eventSequence;
        RuntimeEvent event = new RuntimeEvent(sequence, tick, type, previous, current,
                dimensionId, sessionId, detail);
        dispatcher.dispatch(event);
    }

    private static void requireDimension(String dimension) {
        if (dimension == null || dimension.isBlank()) {
            throw new IllegalArgumentException("dimensionId must not be blank");
        }
    }
}
