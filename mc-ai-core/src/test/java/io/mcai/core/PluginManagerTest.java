package io.mcai.core;

import io.mcai.api.McAiPlugin;
import io.mcai.api.PluginApiVersion;
import io.mcai.api.PluginCapability;
import io.mcai.api.PluginContext;
import io.mcai.api.PluginDependency;
import io.mcai.api.PluginDescriptor;
import io.mcai.api.PluginException;
import io.mcai.api.PluginState;
import org.junit.jupiter.api.Test;

import java.util.ArrayList;
import java.util.List;
import java.util.Optional;
import java.util.Set;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

class PluginManagerTest {
    interface GreetingService {
        String greet();
    }

    private static final class RecordingPlugin implements McAiPlugin {
        final String id;
        final List<String> calls;
        final boolean failStart;
        final boolean failStop;
        final List<String> seenServices = new ArrayList<>();
        final GreetingService serviceToRegister;

        RecordingPlugin(String id, List<String> calls) {
            this(id, calls, false, false, null);
        }

        RecordingPlugin(String id, List<String> calls, boolean failStart, boolean failStop,
                        GreetingService serviceToRegister) {
            this.id = id;
            this.calls = calls;
            this.failStart = failStart;
            this.failStop = failStop;
            this.serviceToRegister = serviceToRegister;
        }

        @Override
        public void onStart(PluginContext context) throws Exception {
            calls.add("start:" + id);
            if (serviceToRegister != null) {
                context.registerService(GreetingService.class, serviceToRegister);
            }
            context.findService(GreetingService.class).ifPresent(s -> seenServices.add(s.greet()));
            if (failStart) {
                throw new IllegalStateException("boom-start-" + id);
            }
        }

        @Override
        public void onStop(PluginContext context) throws Exception {
            calls.add("stop:" + id);
            if (failStop) {
                throw new IllegalStateException("boom-stop-" + id);
            }
        }
    }

    private static PluginDescriptor descriptor(String id, String version, String... deps) {
        List<PluginDependency> required = new ArrayList<>();
        for (String dep : deps) {
            required.add(new PluginDependency(dep));
        }
        return new PluginDescriptor(id, version, PluginApiVersion.CURRENT, required, List.of());
    }

    private static PluginDescriptor descriptorWithOptional(String id, List<String> required,
                                                           List<String> optional) {
        return new PluginDescriptor(id, "1.0.0", PluginApiVersion.CURRENT,
                required.stream().map(PluginDependency::new).toList(),
                optional.stream().map(PluginDependency::new).toList());
    }

    @Test
    void registersStartsAndStopsSinglePlugin() {
        PluginManager manager = new PluginManager();
        List<String> calls = new ArrayList<>();
        manager.register(new RecordingPlugin("alpha", calls), descriptor("alpha", "1.0.0"));
        assertEquals(PluginState.REGISTERED, manager.stateOf("alpha"));
        manager.startAll();
        assertEquals(PluginState.STARTED, manager.stateOf("alpha"));
        assertEquals(List.of("alpha"), manager.startupOrder());
        manager.stopAll();
        assertEquals(PluginState.STOPPED, manager.stateOf("alpha"));
        assertEquals(List.of("start:alpha", "stop:alpha"), calls);
        assertTrue(manager.startupOrder().isEmpty());
    }

    @Test
    void startsDependenciesBeforeDependentsAndStopsInReverse() {
        PluginManager manager = new PluginManager();
        List<String> calls = new ArrayList<>();
        manager.register(new RecordingPlugin("app", calls), descriptor("app", "1.0.0", "lib", "base"));
        manager.register(new RecordingPlugin("lib", calls), descriptor("lib", "1.0.0", "base"));
        manager.register(new RecordingPlugin("base", calls), descriptor("base", "1.0.0"));
        assertEquals(List.of("base", "lib", "app"), manager.resolveOrder());
        manager.startAll();
        assertEquals(List.of("start:base", "start:lib", "start:app"), calls);
        manager.stopAll();
        assertEquals(List.of("start:base", "start:lib", "start:app", "stop:app", "stop:lib", "stop:base"), calls);
    }

    @Test
    void ordersIndependentPluginsDeterministically() {
        List<String> first = new ArrayList<>();
        PluginManager one = new PluginManager();
        one.register(new RecordingPlugin("zeta", first), descriptor("zeta", "1.0.0"));
        one.register(new RecordingPlugin("alpha", first), descriptor("alpha", "1.0.0"));
        one.register(new RecordingPlugin("middle", first), descriptor("middle", "1.0.0"));
        assertEquals(List.of("alpha", "middle", "zeta"), one.resolveOrder());
        one.startAll();
        assertEquals(List.of("start:alpha", "start:middle", "start:zeta"), first);

        List<String> second = new ArrayList<>();
        PluginManager two = new PluginManager();
        two.register(new RecordingPlugin("middle", second), descriptor("middle", "1.0.0"));
        two.register(new RecordingPlugin("zeta", second), descriptor("zeta", "1.0.0"));
        two.register(new RecordingPlugin("alpha", second), descriptor("alpha", "1.0.0"));
        assertEquals(one.resolveOrder(), two.resolveOrder());
        two.startAll();
        assertEquals(first, second);
    }

    @Test
    void rejectsDuplicatePluginId() {
        PluginManager manager = new PluginManager();
        List<String> calls = new ArrayList<>();
        manager.register(new RecordingPlugin("dup", calls), descriptor("dup", "1.0.0"));
        PluginException ex = assertThrows(PluginException.class,
                () -> manager.register(new RecordingPlugin("dup", calls), descriptor("dup", "2.0.0")));
        assertEquals("dup", ex.pluginId());
        assertTrue(ex.getMessage().contains("Duplicate"));
        assertEquals(PluginState.REGISTERED, manager.stateOf("dup"));
    }

    @Test
    void rejectsMissingRequiredDependency() {
        PluginManager manager = new PluginManager();
        List<String> calls = new ArrayList<>();
        manager.register(new RecordingPlugin("app", calls), descriptor("app", "1.0.0", "missing"));
        PluginException ex = assertThrows(PluginException.class, manager::startAll);
        assertEquals("app", ex.pluginId());
        assertTrue(ex.getMessage().contains("missing"));
        assertEquals(PluginState.REGISTERED, manager.stateOf("app"));
        assertTrue(calls.isEmpty());
    }

    @Test
    void allowsMissingOptionalDependencyAndOrdersPresentOptionalDependency() {
        PluginManager manager = new PluginManager();
        List<String> calls = new ArrayList<>();
        manager.register(new RecordingPlugin("app", calls),
                descriptorWithOptional("app", List.of(), List.of("optional-lib")));
        assertEquals(List.of("app"), manager.resolveOrder());
        manager.startAll();
        assertEquals(List.of("start:app"), calls);
        manager.stopAll();

        PluginManager withOptional = new PluginManager();
        List<String> calls2 = new ArrayList<>();
        withOptional.register(new RecordingPlugin("app", calls2),
                descriptorWithOptional("app", List.of(), List.of("optional-lib")));
        withOptional.register(new RecordingPlugin("optional-lib", calls2), descriptor("optional-lib", "1.0.0"));
        assertEquals(List.of("optional-lib", "app"), withOptional.resolveOrder());
        withOptional.startAll();
        assertEquals(List.of("start:optional-lib", "start:app"), calls2);
    }

    @Test
    void rejectsDependencyCycleIncludingSelfCycle() {
        PluginManager manager = new PluginManager();
        List<String> calls = new ArrayList<>();
        manager.register(new RecordingPlugin("a", calls), descriptor("a", "1.0.0", "b"));
        manager.register(new RecordingPlugin("b", calls), descriptor("b", "1.0.0", "a"));
        PluginException ex = assertThrows(PluginException.class, manager::startAll);
        assertTrue(ex.getMessage().contains("cycle"));
        assertTrue(calls.isEmpty());
        assertEquals(PluginState.REGISTERED, manager.stateOf("a"));
        assertEquals(PluginState.REGISTERED, manager.stateOf("b"));

        PluginManager self = new PluginManager();
        self.register(new RecordingPlugin("self", calls), descriptor("self", "1.0.0", "self"));
        PluginException selfEx = assertThrows(PluginException.class, self::resolveOrder);
        assertTrue(selfEx.getMessage().contains("cycle"));
    }

    @Test
    void rejectsIncompatibleApiVersionAtRegistration() {
        PluginManager manager = new PluginManager();
        List<String> calls = new ArrayList<>();
        RecordingPlugin plugin = new RecordingPlugin("future", calls);
        PluginDescriptor newerMinor = new PluginDescriptor("future", "1.0.0",
                PluginApiVersion.parse("1.1"), List.of(), List.of());
        PluginException ex = assertThrows(PluginException.class, () -> manager.register(plugin, newerMinor));
        assertEquals("future", ex.pluginId());
        assertTrue(ex.getMessage().contains("API"));
        assertThrows(PluginException.class, () -> manager.register(plugin,
                new PluginDescriptor("future", "1.0.0", PluginApiVersion.parse("2.0"), List.of(), List.of())));
        assertThrows(PluginException.class, () -> manager.register(plugin,
                new PluginDescriptor("future", "1.0.0", PluginApiVersion.parse("0.9"), List.of(), List.of())));
        assertThrows(PluginException.class, () -> manager.stateOf("future"));
        // Same major and older/equal minor is compatible.
        manager.register(new RecordingPlugin("ok", calls),
                new PluginDescriptor("ok", "1.0.0", PluginApiVersion.parse("1.0"), List.of(), List.of()));
        assertEquals(PluginState.REGISTERED, manager.stateOf("ok"));
    }

    @Test
    void startupFailureLeavesFailedStateAndRollsBackInReverse() {
        PluginManager manager = new PluginManager();
        List<String> calls = new ArrayList<>();
        manager.register(new RecordingPlugin("a", calls), descriptor("a", "1.0.0"));
        manager.register(new RecordingPlugin("b", calls), descriptor("b", "1.0.0", "a"));
        manager.register(new RecordingPlugin("c", calls, true, false, null), descriptor("c", "1.0.0", "b"));
        PluginException ex = assertThrows(PluginException.class, manager::startAll);
        assertEquals("c", ex.pluginId());
        assertTrue(ex.getCause() instanceof IllegalStateException);
        assertEquals("boom-start-c", ex.getCause().getMessage());
        assertEquals(List.of("start:a", "start:b", "start:c", "stop:b", "stop:a"), calls);
        assertEquals(PluginState.STOPPED, manager.stateOf("a"));
        assertEquals(PluginState.STOPPED, manager.stateOf("b"));
        assertEquals(PluginState.FAILED, manager.stateOf("c"));
        assertTrue(manager.startupOrder().isEmpty());
    }

    @Test
    void rollbackStopFailureIsPreservedAsSuppressedAndStateConsistent() {
        PluginManager manager = new PluginManager();
        List<String> calls = new ArrayList<>();
        manager.register(new RecordingPlugin("a", calls, false, true, null), descriptor("a", "1.0.0"));
        manager.register(new RecordingPlugin("b", calls), descriptor("b", "1.0.0", "a"));
        manager.register(new RecordingPlugin("c", calls, true, false, null), descriptor("c", "1.0.0", "b"));
        PluginException ex = assertThrows(PluginException.class, manager::startAll);
        assertEquals("c", ex.pluginId());
        assertTrue(ex.getSuppressed().length >= 1);
        assertTrue(ex.getSuppressed()[0].getMessage().contains("boom-stop-a"));
        assertEquals(PluginState.FAILED, manager.stateOf("a"));
        assertEquals(PluginState.STOPPED, manager.stateOf("b"));
        assertEquals(PluginState.FAILED, manager.stateOf("c"));
        assertTrue(manager.startupOrder().isEmpty());
    }

    @Test
    void stopAllUsesReverseStartOrderAndRepeatedStopIsIdempotent() {
        PluginManager manager = new PluginManager();
        List<String> calls = new ArrayList<>();
        manager.register(new RecordingPlugin("a", calls), descriptor("a", "1.0.0"));
        manager.register(new RecordingPlugin("b", calls), descriptor("b", "1.0.0", "a"));
        manager.register(new RecordingPlugin("c", calls), descriptor("c", "1.0.0", "b"));
        manager.startAll();
        manager.stopAll();
        assertEquals(List.of("start:a", "start:b", "start:c", "stop:c", "stop:b", "stop:a"), calls);
        int callCount = calls.size();
        manager.stopAll();
        manager.stopAll();
        assertEquals(callCount, calls.size());
        assertEquals(PluginState.STOPPED, manager.stateOf("a"));
        assertEquals(PluginState.STOPPED, manager.stateOf("b"));
        assertEquals(PluginState.STOPPED, manager.stateOf("c"));
        // stopping an unstarted plugin is a no-op
        PluginManager fresh = new PluginManager();
        List<String> freshCalls = new ArrayList<>();
        fresh.register(new RecordingPlugin("x", freshCalls), descriptor("x", "1.0.0"));
        fresh.stop("x");
        fresh.stop("x");
        assertTrue(freshCalls.isEmpty());
        assertEquals(PluginState.REGISTERED, fresh.stateOf("x"));
    }

    @Test
    void stopFailureKeepsExceptionAndContinuesStoppingOtherPlugins() {
        PluginManager manager = new PluginManager();
        List<String> calls = new ArrayList<>();
        manager.register(new RecordingPlugin("a", calls), descriptor("a", "1.0.0"));
        manager.register(new RecordingPlugin("b", calls, false, true, null), descriptor("b", "1.0.0", "a"));
        manager.startAll();
        PluginException ex = assertThrows(PluginException.class, manager::stopAll);
        assertEquals("b", ex.pluginId());
        assertTrue(ex.getCause().getMessage().contains("boom-stop-b"));
        assertEquals(PluginState.STOPPED, manager.stateOf("a"));
        assertEquals(PluginState.FAILED, manager.stateOf("b"));
        assertTrue(manager.startupOrder().isEmpty());
        manager.stopAll();
        assertEquals(PluginState.STOPPED, manager.stateOf("a"));
        assertEquals(PluginState.FAILED, manager.stateOf("b"));
    }

    @Test
    void startByIdRequiresStartedDependencies() {
        PluginManager manager = new PluginManager();
        List<String> calls = new ArrayList<>();
        manager.register(new RecordingPlugin("base", calls), descriptor("base", "1.0.0"));
        manager.register(new RecordingPlugin("app", calls), descriptor("app", "1.0.0", "base"));
        PluginException ex = assertThrows(PluginException.class, () -> manager.start("app"));
        assertEquals("app", ex.pluginId());
        assertEquals(PluginState.REGISTERED, manager.stateOf("app"));
        manager.start("base");
        manager.start("app");
        assertEquals(List.of("start:base", "start:app"), calls);
        assertEquals(PluginState.STARTED, manager.stateOf("app"));
        manager.start("app");
        assertEquals(2, calls.size());
        manager.stop("app");
        manager.stop("app");
        assertEquals(List.of("start:base", "start:app", "stop:app"), calls);
    }

    @Test
    void validatesDescriptorFields() {
        assertThrows(IllegalArgumentException.class, () -> new PluginDescriptor(
                "", "1.0.0", PluginApiVersion.CURRENT, List.of(), List.of()));
        assertThrows(IllegalArgumentException.class, () -> new PluginDescriptor(
                "Bad ID", "1.0.0", PluginApiVersion.CURRENT, List.of(), List.of()));
        assertThrows(IllegalArgumentException.class, () -> new PluginDescriptor(
                "Upper", "1.0.0", PluginApiVersion.CURRENT, List.of(), List.of()));
        assertThrows(IllegalArgumentException.class, () -> new PluginDescriptor(
                "valid-id", "1.0", PluginApiVersion.CURRENT, List.of(), List.of()));
        assertThrows(IllegalArgumentException.class, () -> new PluginDescriptor(
                "valid-id", null, PluginApiVersion.CURRENT, List.of(), List.of()));
        assertThrows(IllegalArgumentException.class, () -> new PluginDescriptor(
                "valid-id", "1.0.0", null, List.of(), List.of()));
        assertThrows(IllegalArgumentException.class, () -> new PluginDescriptor(
                "valid-id", "1.0.0", PluginApiVersion.CURRENT, null, List.of()));
        assertThrows(IllegalArgumentException.class, () -> new PluginDescriptor(
                "valid-id", "1.0.0", PluginApiVersion.CURRENT, List.of(), null));
        assertThrows(IllegalArgumentException.class, () -> new PluginDescriptor(
                "valid-id", "1.0.0", PluginApiVersion.CURRENT, List.of(), List.of(), null));
        List<PluginDependency> nullEntry = new ArrayList<>();
        nullEntry.add(null);
        assertThrows(IllegalArgumentException.class, () -> new PluginDescriptor(
                "valid-id", "1.0.0", PluginApiVersion.CURRENT, nullEntry, List.of()));
        assertThrows(IllegalArgumentException.class, () -> new PluginDescriptor(
                "valid-id", "1.0.0", PluginApiVersion.CURRENT,
                List.of(new PluginDependency("dep")), List.of(new PluginDependency("dep"))));
        assertThrows(IllegalArgumentException.class, () -> new PluginDependency(null));
        assertThrows(IllegalArgumentException.class, () -> new PluginDependency("Invalid"));
        assertThrows(IllegalArgumentException.class, () -> PluginApiVersion.parse(null));
        assertThrows(IllegalArgumentException.class, () -> PluginApiVersion.parse("1"));
        assertThrows(IllegalArgumentException.class, () -> PluginApiVersion.parse("1.0.0"));
        assertThrows(IllegalArgumentException.class, () -> new PluginApiVersion(-1, 0));
        assertTrue(PluginApiVersion.CURRENT.isCompatibleWith(PluginApiVersion.parse("1.0")));
        assertTrue(PluginApiVersion.parse("1.2").isCompatibleWith(PluginApiVersion.parse("1.0")));
        assertFalse(PluginApiVersion.CURRENT.isCompatibleWith(PluginApiVersion.parse("1.1")));
        assertFalse(PluginApiVersion.CURRENT.isCompatibleWith(PluginApiVersion.parse("2.0")));
    }

    @Test
    void handlesNullAndBoundaryInputs() {
        PluginManager manager = new PluginManager();
        List<String> calls = new ArrayList<>();
        RecordingPlugin plugin = new RecordingPlugin("alpha", calls);
        assertThrows(PluginException.class, () -> manager.register(null, descriptor("alpha", "1.0.0")));
        assertThrows(PluginException.class, () -> manager.register(plugin, null));
        assertThrows(PluginException.class, () -> manager.stateOf(null));
        assertThrows(PluginException.class, () -> manager.stateOf("missing"));
        assertThrows(PluginException.class, () -> manager.start(null));
        assertThrows(PluginException.class, () -> manager.findService(null));
        assertThrows(PluginException.class, () -> manager.stop("missing"));
        assertTrue(manager.resolveOrder().isEmpty());
        manager.startAll();
        manager.stopAll();
        manager.register(plugin, descriptor("alpha", "1.0.0"));
        assertTrue(manager.states().containsKey("alpha"));
        assertThrows(UnsupportedOperationException.class, () -> manager.states().put("x", PluginState.STARTED));
    }

    @Test
    void contextProvidesControlledTypedServiceAccessAndCleansUpOnStop() {
        PluginManager manager = new PluginManager();
        List<String> calls = new ArrayList<>();
        GreetingService greeting = () -> "hello";
        RecordingPlugin provider = new RecordingPlugin("provider", calls, false, false, greeting);
        RecordingPlugin consumer = new RecordingPlugin("consumer", calls);
        manager.register(provider, descriptor("provider", "1.0.0"));
        manager.register(consumer, descriptor("consumer", "1.0.0", "provider"));
        manager.startAll();
        assertEquals(List.of("hello"), consumer.seenServices);
        assertEquals("hello", manager.findService(GreetingService.class).orElseThrow().greet());
        assertEquals(PluginState.STARTED, manager.stateOf("provider"));
        manager.stopAll();
        assertEquals(PluginState.STOPPED, manager.stateOf("provider"));
        assertTrue(manager.findService(GreetingService.class).isEmpty());
        // A fresh start re-registers the service and the consumer sees it again.
        consumer.seenServices.clear();
        manager.startAll();
        assertEquals(List.of("hello"), consumer.seenServices);
        manager.stopAll();
    }

    @Test
    void contextRejectsInvalidServiceRegistrations() {
        PluginManager manager = new PluginManager();
        List<String> calls = new ArrayList<>();
        class StringService {
        }
        McAiPlugin invalid = new McAiPlugin() {
            @Override
            public void onStart(PluginContext context) {
                assertThrows(PluginException.class, () -> context.registerService(null, "x"));
                assertThrows(PluginException.class, () -> context.registerService(GreetingService.class, null));
                assertThrows(PluginException.class, () -> context.registerService(StringService.class,
                        new StringService()));
                assertThrows(PluginException.class, () -> context.findService(null));
                assertEquals("invalid", context.pluginId());
            }

            @Override
            public void onStop(PluginContext context) {
            }
        };
        manager.register(invalid, descriptor("invalid", "1.0.0"));
        manager.startAll();
        assertEquals(PluginState.STARTED, manager.stateOf("invalid"));
        assertEquals(Optional.empty(), Optional.empty());
        assertNull(new PluginException("x").pluginId());
    }
}
