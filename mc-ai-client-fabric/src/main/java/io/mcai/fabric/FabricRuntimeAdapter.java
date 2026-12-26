package io.mcai.fabric;

import io.mcai.runtime.AbstractRuntimeAdapter;
import io.mcai.runtime.RuntimeDescriptor;
import io.mcai.runtime.RuntimeState;

import java.util.Set;

/** Fabric 1.21.1 implementation of the loader-agnostic runtime adapter. */
public final class FabricRuntimeAdapter extends AbstractRuntimeAdapter {
    public static final String ADAPTER_ID = "fabric-1.21.1";
    public static final String LOADER = "fabric";
    public static final Set<String> CAPABILITIES = Set.of(
            "client_lifecycle", "world_session", "dimension_tracking", "tick_counter");

    private boolean closed;

    public FabricRuntimeAdapter(String loaderVersion, String gameVersion, int protocolVersion) {
        super(new RuntimeDescriptor(ADAPTER_ID, "mc-ai Fabric 1.21.1", LOADER, loaderVersion,
                gameVersion, protocolVersion, CAPABILITIES));
    }

    public void tick() {
        advanceTick();
    }

    public void clientReady() {
        markClientReady();
    }

    public void worldJoined(String dimensionId) {
        joinWorld(dimensionId);
    }

    public void worldLeft() {
        if (snapshot().state() == RuntimeState.IN_WORLD) {
            leaveWorld();
        }
    }

    public void dimensionChanged(String dimensionId) {
        if (snapshot().state() == RuntimeState.IN_WORLD) {
            changeDimension(dimensionId);
        }
    }

    public void clientStopping() {
        RuntimeState state = snapshot().state();
        if (state == RuntimeState.CLIENT_STOPPED || state == RuntimeState.CLIENT_STOPPING) {
            return;
        }
        if (state == RuntimeState.CLIENT_STARTING) {
            fail("client stopping before ready");
            transitionStopping();
            return;
        }
        if (state == RuntimeState.FAILED) {
            transitionStopping();
            return;
        }
        markClientStopping();
    }

    private void transitionStopping() {
        // FAILED -> CLIENT_STOPPING is a valid transition; expose it through markClientStopping.
        if (snapshot().state() == RuntimeState.FAILED) {
            markClientStopping();
        }
    }

    public void clientStopped() {
        RuntimeState state = snapshot().state();
        if (state == RuntimeState.CLIENT_STOPPED) {
            return;
        }
        if (state == RuntimeState.CLIENT_STARTING) {
            fail("client stopped before ready");
            markClientStopped();
            return;
        }
        if (state == RuntimeState.CLIENT_READY || state == RuntimeState.IN_WORLD
                || state == RuntimeState.WORLD_DISCONNECTED) {
            markClientStopping();
        }
        markClientStopped();
    }

    public void failed(String detail) {
        fail(detail);
    }

    /** Idempotent shutdown used by the runtime plugin's onStop and by failure cleanup. */
    public synchronized void shutdown() {
        if (closed) {
            return;
        }
        closed = true;
        clientStopping();
        clientStopped();
    }

    public synchronized boolean isClosed() {
        return closed;
    }
}
