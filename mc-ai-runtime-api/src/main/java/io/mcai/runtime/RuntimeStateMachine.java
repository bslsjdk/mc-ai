package io.mcai.runtime;

import java.util.EnumMap;
import java.util.EnumSet;
import java.util.Map;
import java.util.Set;

/**
 * Validates generic runtime lifecycle transitions. Main-thread only by contract; the adapter
 * invoking it is responsible for serialising calls.
 */
public final class RuntimeStateMachine {
    private static final Map<RuntimeState, Set<RuntimeState>> ALLOWED = new EnumMap<>(RuntimeState.class);

    static {
        ALLOWED.put(RuntimeState.CLIENT_STARTING,
                EnumSet.of(RuntimeState.CLIENT_READY, RuntimeState.FAILED));
        ALLOWED.put(RuntimeState.CLIENT_READY,
                EnumSet.of(RuntimeState.IN_WORLD, RuntimeState.CLIENT_STOPPING, RuntimeState.FAILED));
        ALLOWED.put(RuntimeState.IN_WORLD,
                EnumSet.of(RuntimeState.WORLD_DISCONNECTED, RuntimeState.CLIENT_STOPPING, RuntimeState.FAILED));
        ALLOWED.put(RuntimeState.WORLD_DISCONNECTED,
                EnumSet.of(RuntimeState.CLIENT_READY, RuntimeState.IN_WORLD,
                        RuntimeState.CLIENT_STOPPING, RuntimeState.FAILED));
        ALLOWED.put(RuntimeState.CLIENT_STOPPING,
                EnumSet.of(RuntimeState.CLIENT_STOPPED, RuntimeState.FAILED));
        ALLOWED.put(RuntimeState.CLIENT_STOPPED, EnumSet.noneOf(RuntimeState.class));
        ALLOWED.put(RuntimeState.FAILED,
                EnumSet.of(RuntimeState.CLIENT_STOPPING, RuntimeState.CLIENT_STOPPED));
    }

    private RuntimeState state;

    public RuntimeStateMachine(RuntimeState initial) {
        if (initial == null) {
            throw new IllegalArgumentException("initial state must not be null");
        }
        this.state = initial;
    }

    public RuntimeState state() {
        return state;
    }

    public boolean canTransitionTo(RuntimeState next) {
        if (next == null) {
            return false;
        }
        return ALLOWED.get(state).contains(next);
    }

    /** Applies a transition or throws IllegalStateException for an illegal transition. */
    public void transitionTo(RuntimeState next) {
        if (next == null) {
            throw new IllegalArgumentException("next state must not be null");
        }
        if (!canTransitionTo(next)) {
            throw new IllegalStateException("Illegal runtime state transition: " + state + " -> " + next);
        }
        state = next;
    }
}
