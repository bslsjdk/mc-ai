package io.mcai.fabric;

import io.mcai.api.McAiPlugin;
import io.mcai.api.PluginApiVersion;
import io.mcai.api.PluginCapability;
import io.mcai.api.PluginContext;
import io.mcai.api.PluginDependency;
import io.mcai.api.PluginDescriptor;
import io.mcai.api.PluginException;
import io.mcai.api.PluginState;
import io.mcai.core.PluginManager;
import io.mcai.runtime.AbstractRuntimeAdapter;
import io.mcai.runtime.RuntimeAdapter;
import io.mcai.runtime.RuntimeDescriptor;
import io.mcai.runtime.RuntimeState;
import org.junit.jupiter.api.Test;

import java.util.ArrayList;
import java.util.List;
import java.util.Set;
import java.util.concurrent.atomic.AtomicInteger;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

class RuntimePluginIntegrationTest {
    private static final class FakeAdapter extends AbstractRuntimeAdapter {
        FakeAdapter() {
            super(new RuntimeDescriptor("fake", "Fake", "test", "1", "1.21.1", 767, Set.of("client_lifecycle")));
        }

        void shutdown() {
            if (snapshot().state() == RuntimeState.CLIENT_STARTING) {
                fail("shutdown");
            }
            RuntimeState state = snapshot().state();
            if (state == RuntimeState.CLIENT_READY || state == RuntimeState.IN_WORLD
                    || state == RuntimeState.WORLD_DISCONNECTED || state == RuntimeState.FAILED) {
                markClientStopping();
            }
            if (snapshot().state() == RuntimeState.CLIENT_STOPPING) {
                markClientStopped();
            }
        }
    }

    private static final class LifecyclePlugin implements McAiPlugin {
        final String id;
        final List<String> calls;
        final boolean failStart;

        LifecyclePlugin(String id, List<String> calls, boolean failStart) {
            this.id = id;
            this.calls = calls;
            this.failStart = failStart;
        }

        @Override
        public void onStart(PluginContext context) {
            calls.add("start:" + id);
            if (failStart) {
                throw new IllegalStateException("boom-" + id);
            }
        }

        @Override
        public void onStop(PluginContext context) {
            calls.add("stop:" + id);
        }
    }

    private static PluginDescriptor descriptor(String id, String... deps) {
        List<PluginDependency> required = new ArrayList<>();
        for (String dep : deps) {
            required.add(new PluginDependency(dep));
        }
        return new PluginDescriptor(id, "1.0.0", PluginApiVersion.CURRENT, required, List.of());
    }

    private static PluginDescriptor runtimeDescriptor() {
        return new PluginDescriptor(McAiRuntimePlugin.PLUGIN_ID, "0.1.0",
                PluginApiVersion.CURRENT, List.of(), List.of(), Set.of(PluginCapability.RUNTIME_BRIDGE));
    }

    @Test
    void runtimePluginRegistersAdapterServiceAndCanBeObtainedByExternalModule() {
        PluginManager manager = new PluginManager();
        FakeAdapter adapter = new FakeAdapter();
        AtomicInteger shutdowns = new AtomicInteger();
        McAiRuntimePlugin runtimePlugin = new McAiRuntimePlugin(adapter, () -> {
            shutdowns.incrementAndGet();
            adapter.shutdown();
        });
        manager.register(runtimePlugin, runtimeDescriptor());
        manager.startAll();
        assertTrue(runtimePlugin.isStarted());
        RuntimeAdapter service = manager.findService(RuntimeAdapter.class).orElseThrow();
        assertEquals(adapter, service);
        assertEquals(RuntimeState.CLIENT_STARTING, service.snapshot().state());
        assertEquals(PluginState.STARTED, manager.stateOf(McAiRuntimePlugin.PLUGIN_ID));
        manager.stopAll();
        assertFalse(runtimePlugin.isStarted());
        assertEquals(1, shutdowns.get());
        assertTrue(manager.findService(RuntimeAdapter.class).isEmpty());
        assertEquals(RuntimeState.CLIENT_STOPPED, adapter.snapshot().state());
    }

    @Test
    void runtimePluginStartsBeforeDependentsAndStopsAfterThem() {
        PluginManager manager = new PluginManager();
        List<String> calls = new ArrayList<>();
        FakeAdapter adapter = new FakeAdapter();
        McAiRuntimePlugin runtimePlugin = new McAiRuntimePlugin(adapter, () -> calls.add("shutdown:runtime"));
        manager.register(runtimePlugin, runtimeDescriptor());
        manager.register(new LifecyclePlugin("dependent", calls, false),
                descriptor("dependent", McAiRuntimePlugin.PLUGIN_ID));
        assertEquals(List.of(McAiRuntimePlugin.PLUGIN_ID, "dependent"), manager.resolveOrder());
        manager.startAll();
        assertEquals(List.of("start:dependent"), calls);
        manager.stopAll();
        assertEquals(List.of("start:dependent", "stop:dependent", "shutdown:runtime"), calls);
    }

    @Test
    void startupFailureRollsBackRuntimePluginAndReleasesService() {
        PluginManager manager = new PluginManager();
        List<String> calls = new ArrayList<>();
        FakeAdapter adapter = new FakeAdapter();
        McAiRuntimePlugin runtimePlugin = new McAiRuntimePlugin(adapter, () -> {
            calls.add("shutdown:runtime");
            adapter.shutdown();
        });
        manager.register(runtimePlugin, runtimeDescriptor());
        manager.register(new LifecyclePlugin("dependent", calls, true),
                descriptor("dependent", McAiRuntimePlugin.PLUGIN_ID));
        PluginException ex = assertThrows(PluginException.class, manager::startAll);
        assertEquals("dependent", ex.pluginId());
        assertTrue(ex.getCause().getMessage().contains("boom-dependent"));
        assertEquals(PluginState.STOPPED, manager.stateOf(McAiRuntimePlugin.PLUGIN_ID));
        assertEquals(PluginState.FAILED, manager.stateOf("dependent"));
        assertTrue(manager.findService(RuntimeAdapter.class).isEmpty());
        assertEquals(1, calls.stream().filter("shutdown:runtime"::equals).count());
        assertFalse(runtimePlugin.isStarted());
        assertEquals(RuntimeState.CLIENT_STOPPED, adapter.snapshot().state());
    }

    @Test
    void repeatedShutdownIsIdempotent() {
        PluginManager manager = new PluginManager();
        FakeAdapter adapter = new FakeAdapter();
        AtomicInteger shutdowns = new AtomicInteger();
        McAiRuntimePlugin runtimePlugin = new McAiRuntimePlugin(adapter, () -> {
            shutdowns.incrementAndGet();
            adapter.shutdown();
        });
        manager.register(runtimePlugin, runtimeDescriptor());
        manager.startAll();
        manager.stopAll();
        manager.stopAll();
        manager.stop(McAiRuntimePlugin.PLUGIN_ID);
        runtimePlugin.onStop(null);
        assertEquals(1, shutdowns.get());
        assertEquals(PluginState.STOPPED, manager.stateOf(McAiRuntimePlugin.PLUGIN_ID));
        assertEquals(RuntimeState.CLIENT_STOPPED, adapter.snapshot().state());
    }

    @Test
    void runtimeAdapterServiceIsOnlyVisibleWhilePluginIsStarted() {
        PluginManager manager = new PluginManager();
        FakeAdapter adapter = new FakeAdapter();
        McAiRuntimePlugin runtimePlugin = new McAiRuntimePlugin(adapter, adapter::shutdown);
        manager.register(runtimePlugin, runtimeDescriptor());
        assertTrue(manager.findService(RuntimeAdapter.class).isEmpty());
        manager.startAll();
        assertTrue(manager.findService(RuntimeAdapter.class).isPresent());
        manager.stopAll();
        assertTrue(manager.findService(RuntimeAdapter.class).isEmpty());
    }
}
