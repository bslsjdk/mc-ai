package io.mcai.runtime;

import org.junit.jupiter.api.Test;

import java.util.ArrayList;
import java.util.List;
import java.util.Set;
import java.util.concurrent.atomic.AtomicInteger;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

class RuntimeApiTest {
    private static final class TestAdapter extends AbstractRuntimeAdapter {
        TestAdapter() {
            super(new RuntimeDescriptor("test-adapter", "Test Adapter", "test-loader", "1.0.0",
                    "1.21.1", 767, Set.of("client_lifecycle", "world_session")));
        }

        void tick() {
            advanceTick();
        }

        void ready() {
            markClientReady();
        }

        void join(String dimension) {
            joinWorld(dimension);
        }

        void leave() {
            leaveWorld();
        }

        void dimension(String dimension) {
            changeDimension(dimension);
        }

        void stopping() {
            markClientStopping();
        }

        void stopped() {
            markClientStopped();
        }

        void failed(String detail) {
            fail(detail);
        }
    }

    private static List<String> record(TestAdapter adapter) {
        List<String> events = new ArrayList<>();
        adapter.addListener(e -> events.add(e.sequence() + ":" + e.tick() + ":" + e.type() + ":"
                + e.previousState() + "->" + e.state() + ":" + e.dimensionId() + ":" + e.sessionId()));
        return events;
    }

    @Test
    void stateMachineAllowsValidTransitionsAndRejectsIllegalOnes() {
        RuntimeStateMachine machine = new RuntimeStateMachine(RuntimeState.CLIENT_STARTING);
        assertTrue(machine.canTransitionTo(RuntimeState.CLIENT_READY));
        assertFalse(machine.canTransitionTo(RuntimeState.CLIENT_STOPPED));
        assertFalse(machine.canTransitionTo(null));
        machine.transitionTo(RuntimeState.CLIENT_READY);
        machine.transitionTo(RuntimeState.IN_WORLD);
        machine.transitionTo(RuntimeState.WORLD_DISCONNECTED);
        machine.transitionTo(RuntimeState.CLIENT_STOPPING);
        machine.transitionTo(RuntimeState.CLIENT_STOPPED);
        assertEquals(RuntimeState.CLIENT_STOPPED, machine.state());
        IllegalStateException ex = assertThrows(IllegalStateException.class,
                () -> machine.transitionTo(RuntimeState.CLIENT_READY));
        assertTrue(ex.getMessage().contains("CLIENT_STOPPED -> CLIENT_READY"));
        assertThrows(IllegalArgumentException.class, () -> new RuntimeStateMachine(null));
        assertThrows(IllegalArgumentException.class, () -> machine.transitionTo(null));
        assertThrows(IllegalStateException.class,
                () -> new RuntimeStateMachine(RuntimeState.CLIENT_STARTING).transitionTo(RuntimeState.IN_WORLD));
    }

    @Test
    void snapshotIsImmutableAndValidated() {
        RuntimeSnapshot snapshot = new RuntimeSnapshot(RuntimeState.IN_WORLD, "1.21.1",
                "overworld", 2, 42, 7);
        assertEquals(RuntimeState.IN_WORLD, snapshot.state());
        assertEquals("1.21.1", snapshot.gameVersion());
        assertEquals("overworld", snapshot.dimensionId());
        assertEquals(2, snapshot.sessionId());
        assertEquals(42, snapshot.tick());
        assertEquals(7, snapshot.eventSequence());
        assertTrue(snapshot.inWorld());
        assertFalse(new RuntimeSnapshot(RuntimeState.CLIENT_READY, "1.21.1", "", 0, 0, 0).inWorld());
        assertThrows(IllegalArgumentException.class, () -> new RuntimeSnapshot(null, "1.21.1", "", 0, 0, 0));
        assertThrows(IllegalArgumentException.class, () -> new RuntimeSnapshot(RuntimeState.CLIENT_READY, "", "", 0, 0, 0));
        assertThrows(IllegalArgumentException.class, () -> new RuntimeSnapshot(RuntimeState.CLIENT_READY, "1.21.1", null, 0, 0, 0));
        assertThrows(IllegalArgumentException.class, () -> new RuntimeSnapshot(RuntimeState.CLIENT_READY, "1.21.1", "", -1, 0, 0));
        assertThrows(IllegalArgumentException.class, () -> new RuntimeSnapshot(RuntimeState.CLIENT_READY, "1.21.1", "", 0, -1, 0));
        assertThrows(IllegalArgumentException.class, () -> new RuntimeSnapshot(RuntimeState.CLIENT_READY, "1.21.1", "", 0, 0, -1));
        assertThrows(UnsupportedOperationException.class,
                () -> new RuntimeDescriptor("a", "A", "l", "1", "1.21.1", 767, Set.of("x")).capabilities().add("y"));
    }

    @Test
    void tickCounterIncrementsAndEventsPreserveOrder() {
        TestAdapter adapter = new TestAdapter();
        List<String> events = record(adapter);
        assertEquals(0, adapter.snapshot().tick());
        adapter.tick();
        adapter.tick();
        assertEquals(2, adapter.snapshot().tick());
        adapter.ready();
        adapter.tick();
        adapter.join("overworld");
        adapter.dimension("the_nether");
        adapter.tick();
        adapter.leave();
        adapter.stopping();
        adapter.stopped();
        assertEquals(List.of(
                "1:2:STATE_CHANGED:CLIENT_STARTING->CLIENT_READY::0",
                "2:3:STATE_CHANGED:CLIENT_READY->IN_WORLD:overworld:1",
                "3:3:SESSION_JOINED:IN_WORLD->IN_WORLD:overworld:1",
                "4:3:DIMENSION_CHANGED:IN_WORLD->IN_WORLD:the_nether:1",
                "5:4:STATE_CHANGED:IN_WORLD->WORLD_DISCONNECTED::0",
                "6:4:SESSION_LEFT:WORLD_DISCONNECTED->WORLD_DISCONNECTED::0",
                "7:4:STATE_CHANGED:WORLD_DISCONNECTED->CLIENT_STOPPING::0",
                "8:4:STATE_CHANGED:CLIENT_STOPPING->CLIENT_STOPPED::0"), events);
        RuntimeSnapshot end = adapter.snapshot();
        assertEquals(RuntimeState.CLIENT_STOPPED, end.state());
        assertEquals("", end.dimensionId());
        assertEquals(0, end.sessionId());
        assertEquals(8, end.eventSequence());
        assertThrows(IllegalStateException.class, () -> adapter.join("overworld"));
    }

    @Test
    void listenerRegistrationRemovalAndDuplicateProtection() {
        TestAdapter adapter = new TestAdapter();
        RuntimeEventListener listener = event -> { };
        assertEquals(0, adapter.listenerCount());
        adapter.addListener(listener);
        adapter.addListener(listener);
        assertEquals(1, adapter.listenerCount());
        adapter.removeListener(listener);
        assertEquals(0, adapter.listenerCount());
        adapter.removeListener(listener);
        assertThrows(IllegalArgumentException.class, () -> adapter.addListener(null));
        adapter.removeListener(null);
    }

    @Test
    void listenerExceptionDoesNotBreakOtherListenersAndIsReported() {
        TestAdapter adapter = new TestAdapter();
        List<String> received = new ArrayList<>();
        AtomicInteger errors = new AtomicInteger();
        adapter.setListenerErrorHandler(t -> errors.incrementAndGet());
        adapter.addListener(e -> received.add("first:" + e.sequence()));
        adapter.addListener(e -> {
            throw new IllegalStateException("listener boom");
        });
        adapter.addListener(e -> received.add("third:" + e.sequence()));
        adapter.ready();
        assertEquals(List.of("first:1", "third:1"), received);
        assertEquals(1, errors.get());
        // A throwing error handler must also not break dispatch.
        adapter.setListenerErrorHandler(t -> {
            throw new RuntimeException("handler boom");
        });
        adapter.stopping();
        adapter.stopped();
        assertEquals(RuntimeState.CLIENT_STOPPED, adapter.snapshot().state());
    }

    @Test
    void descriptorAndEventValidation() {
        RuntimeDescriptor descriptor = new RuntimeDescriptor("test-adapter", "Test Adapter",
                "test-loader", "1.0.0", "1.21.1", 767, Set.of("client_lifecycle"));
        assertTrue(descriptor.supports("client_lifecycle"));
        assertFalse(descriptor.supports(null));
        assertFalse(descriptor.supports("other"));
        assertThrows(IllegalArgumentException.class, () -> new RuntimeDescriptor(null, "x", "l", "1", "1.21.1", 767, Set.of()));
        assertThrows(IllegalArgumentException.class, () -> new RuntimeDescriptor("a", " ", "l", "1", "1.21.1", 767, Set.of()));
        assertThrows(IllegalArgumentException.class, () -> new RuntimeDescriptor("a", "A", "l", "1", "1.21.1", 0, Set.of()));
        assertThrows(IllegalArgumentException.class, () -> new RuntimeDescriptor("a", "A", "l", "1", "1.21.1", 767, null));
        assertThrows(IllegalArgumentException.class, () -> new RuntimeDescriptor("a", "A", "l", "1", "1.21.1", 767, Set.of(" ")));
        RuntimeEvent event = new RuntimeEvent(0, 0, RuntimeEventType.STATE_CHANGED,
                RuntimeState.CLIENT_STARTING, RuntimeState.CLIENT_READY, "", 0, null);
        assertEquals("", event.detail());
        assertThrows(IllegalArgumentException.class, () -> new RuntimeEvent(-1, 0, RuntimeEventType.STATE_CHANGED,
                RuntimeState.CLIENT_STARTING, RuntimeState.CLIENT_READY, "", 0, ""));
        assertThrows(IllegalArgumentException.class, () -> new RuntimeEvent(0, -1, RuntimeEventType.STATE_CHANGED,
                RuntimeState.CLIENT_STARTING, RuntimeState.CLIENT_READY, "", 0, ""));
        assertThrows(IllegalArgumentException.class, () -> new RuntimeEvent(0, 0, null,
                RuntimeState.CLIENT_STARTING, RuntimeState.CLIENT_READY, "", 0, ""));
        assertThrows(IllegalArgumentException.class, () -> new RuntimeEvent(0, 0, RuntimeEventType.STATE_CHANGED,
                null, RuntimeState.CLIENT_READY, "", 0, ""));
        assertThrows(IllegalArgumentException.class, () -> new RuntimeEvent(0, 0, RuntimeEventType.STATE_CHANGED,
                RuntimeState.CLIENT_STARTING, RuntimeState.CLIENT_READY, null, 0, ""));
        assertThrows(IllegalArgumentException.class, () -> new RuntimeEvent(0, 0, RuntimeEventType.STATE_CHANGED,
                RuntimeState.CLIENT_STARTING, RuntimeState.CLIENT_READY, "", -1, ""));
    }

    @Test
    void failureStateIsReachedOnceAndCanStillStop() {
        TestAdapter adapter = new TestAdapter();
        List<String> events = record(adapter);
        adapter.failed("boom");
        adapter.failed("again");
        assertEquals(RuntimeState.FAILED, adapter.snapshot().state());
        assertEquals(1, events.size());
        assertTrue(events.get(0).contains("CLIENT_STARTING->FAILED"));
        adapter.stopping();
        adapter.stopped();
        assertEquals(RuntimeState.CLIENT_STOPPED, adapter.snapshot().state());
    }

    @Test
    void nullAndBoundaryInputsAreRejected() {
        TestAdapter adapter = new TestAdapter();
        assertThrows(IllegalArgumentException.class, () -> adapter.join(null));
        assertThrows(IllegalArgumentException.class, () -> adapter.join(" "));
        assertThrows(IllegalStateException.class, adapter::leave);
        assertThrows(IllegalStateException.class, () -> adapter.dimension("overworld"));
        assertThrows(IllegalStateException.class, adapter::stopping);
        adapter.ready();
        adapter.join("overworld");
        assertThrows(IllegalStateException.class, () -> adapter.join("the_nether"));
        assertThrows(IllegalArgumentException.class, () -> adapter.dimension(""));
        assertThrows(IllegalStateException.class, adapter::ready);
        RuntimeEventDispatcher dispatcher = new RuntimeEventDispatcher();
        assertThrows(IllegalArgumentException.class, () -> dispatcher.addListener(null));
        assertThrows(NullPointerException.class, () -> dispatcher.dispatch(null));
        assertEquals(0, dispatcher.listenerCount());
    }
}
