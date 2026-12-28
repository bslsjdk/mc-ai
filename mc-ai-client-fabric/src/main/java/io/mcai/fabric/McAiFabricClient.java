package io.mcai.fabric;

import io.mcai.api.PluginApiVersion;
import io.mcai.api.PluginCapability;
import io.mcai.api.PluginDescriptor;
import io.mcai.core.PluginManager;
import io.mcai.core.plugin.PluginHost;
import io.mcai.core.plugin.PluginStore;
import io.mcai.runtime.RuntimeAdapter;
import io.mcai.runtime.RuntimeSnapshot;
import io.mcai.runtime.RuntimeState;
import net.fabricmc.api.ClientModInitializer;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientLifecycleEvents;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayConnectionEvents;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientWorldEvents;
import net.fabricmc.loader.api.FabricLoader;
import net.minecraft.SharedConstants;
import net.minecraft.client.MinecraftClient;
import net.minecraft.client.gui.screen.TitleScreen;

import java.io.FileWriter;
import java.io.PrintWriter;
import java.nio.file.Path;
import java.util.List;
import java.util.Set;

/**
 * Fabric 1.21.1 client entrypoint for mc-ai Phase 2.
 *
 * <p>Boots the explicit plugin kernel, registers the built-in runtime plugin which provides a
 * generic {@link RuntimeAdapter} service, and maps official Fabric client lifecycle events to
 * the loader-agnostic runtime state machine. All lifecycle callbacks run on the client main
 * thread; the tick callback only advances a long counter (plus optional test-mode timing).
 */
public final class McAiFabricClient implements ClientModInitializer {
    public static final String BOOTSTRAP_STARTED = "MC_AI_BOOTSTRAP_STARTED";
    public static final String BOOTSTRAP_FAILED = "MC_AI_BOOTSTRAP_FAILED";
    public static final String PLUGIN_STARTED = "MC_AI_PLUGIN_STARTED";
    public static final String PLUGIN_STOPPED = "MC_AI_PLUGIN_STOPPED";
    public static final String CLIENT_READY = "MC_AI_CLIENT_READY";
    public static final String WORLD_JOINED = "MC_AI_WORLD_JOINED";
    public static final String WORLD_LEFT = "MC_AI_WORLD_LEFT";
    public static final String DIMENSION_CHANGED = "MC_AI_DIMENSION_CHANGED";
    public static final String CLIENT_STOPPING = "MC_AI_CLIENT_STOPPING";
    public static final String CLIENT_STOPPED = "MC_AI_CLIENT_STOPPED";
    public static final String PLUGIN_LOAD_FAILED = "MC_AI_PLUGIN_LOAD_FAILED";
    public static final String PLUGIN_START_FAILED = "MC_AI_PLUGIN_START_FAILED";
    public static final String EXTERNAL_PLUGIN_STARTED = "MC_AI_PLUGIN_STARTED";
    public static final String EXTERNAL_PLUGIN_HOST_READY = "MC_AI_PLUGIN_HOST_READY";

    private static PluginManager pluginManager;
    private static PluginHost externalPluginHost;
    private static FabricRuntimeAdapter adapter;
    private static boolean testMode;
    private static String testOut = "mcai-client-test.json";
    private static boolean stoppingHandled;
    private static boolean worldJoinedLogged;
    private static boolean worldLeftLogged;
    private static boolean testDisconnectRequested;
    private static int testWorldTicks;
    private static int testAfterLeftTicks;
    private static long bootStartNanos;
    private static long bootstrapDoneNanos;
    private static long adapterCreateNanos;
    private static long pluginStartNanos;
    private static long clientReadyNanos;
    private static long worldJoinedTick = -1;
    private static long worldLeftTick = -1;
    private static String worldJoinedDimension = "";
    private static long worldJoinedSession = -1;
    private static long tickCallbackSamples;
    private static long tickCallbackTotalNanos;
    private static long tickCallbackMaxNanos;
    private static String failureDetail = "";
    private static long renderDistanceAtJoin = -1;
    private static long heapUsedAtJoin;
    private static long heapMax;

    @Override
    public void onInitializeClient() {
        bootStartNanos = System.nanoTime();
        marker(BOOTSTRAP_STARTED);
        testMode = System.getProperty("mcai.test") != null && !"false".equalsIgnoreCase(System.getProperty("mcai.test"));
        String configuredOut = System.getProperty("mcai.test.out");
        if (configuredOut != null && !configuredOut.isBlank()) {
            testOut = configuredOut;
        }
        String loaderVersion = FabricLoader.getInstance().getModContainer("fabricloader")
                .map(c -> c.getMetadata().getVersion().getFriendlyString())
                .orElse("unknown");
        String gameVersion = SharedConstants.getGameVersion().getName();
        int protocolVersion = SharedConstants.getProtocolVersion();
        long adapterStart = System.nanoTime();
        adapter = new FabricRuntimeAdapter(loaderVersion, gameVersion, protocolVersion);
        adapterCreateNanos = System.nanoTime() - adapterStart;
        PluginManager manager = new PluginManager();
        PluginDescriptor descriptor = new PluginDescriptor(
                McAiRuntimePlugin.PLUGIN_ID, "0.1.0", PluginApiVersion.CURRENT,
                List.of(), List.of(), Set.of(PluginCapability.RUNTIME_BRIDGE));
        manager.register(new McAiRuntimePlugin(adapter, adapter::shutdown), descriptor);
        try {
            long pluginStart = System.nanoTime();
            manager.startAll();
            pluginStartNanos = System.nanoTime() - pluginStart;
            RuntimeAdapter service = manager.findService(RuntimeAdapter.class)
                    .orElseThrow(() -> new IllegalStateException("RuntimeAdapter service was not registered"));
            if (service != adapter) {
                throw new IllegalStateException("RuntimeAdapter service is not the Fabric adapter");
            }
            pluginManager = manager;
            bootstrapDoneNanos = System.nanoTime();
            marker(PLUGIN_STARTED + " id=" + McAiRuntimePlugin.PLUGIN_ID);
            loadExternalPlugins(manager);
        } catch (Throwable failure) {
            failureDetail = failure.getClass().getSimpleName() + ": " + failure.getMessage();
            marker(BOOTSTRAP_FAILED + " " + failureDetail);
            try {
                manager.stopAll();
            } catch (Throwable suppressed) {
                failure.addSuppressed(suppressed);
            }
            try {
                adapter.shutdown();
            } catch (Throwable suppressed) {
                failure.addSuppressed(suppressed);
            }
            if (failure instanceof RuntimeException runtime) {
                throw runtime;
            }
            if (failure instanceof Error error) {
                throw error;
            }
            throw new RuntimeException("mc-ai bootstrap failed: " + failureDetail, failure);
        }

        ClientLifecycleEvents.CLIENT_STARTED.register(client -> {
            if (adapter.snapshot().state() == RuntimeState.CLIENT_STARTING) {
                adapter.clientReady();
            }
            clientReadyNanos = System.nanoTime();
            marker(CLIENT_READY + " tick=" + adapter.snapshot().tick()
                    + " game=" + adapter.descriptor().gameVersion()
                    + " protocol=" + adapter.descriptor().protocolVersion()
                    + " loader=" + adapter.descriptor().loaderVersion());
        });
        ClientTickEvents.END_CLIENT_TICK.register(this::onClientTick);
        ClientPlayConnectionEvents.JOIN.register((handler, sender, client) -> {
            if (client.world == null) {
                return;
            }
            RuntimeSnapshot snapshot = adapter.snapshot();
            if (snapshot.state() == RuntimeState.IN_WORLD) {
                return;
            }
            String dimension = dimensionOf(client);
            if (dimension.isEmpty()) {
                return;
            }
            adapter.worldJoined(dimension);
            RuntimeSnapshot joined = adapter.snapshot();
            worldJoinedTick = joined.tick();
            worldJoinedDimension = joined.dimensionId();
            worldJoinedSession = joined.sessionId();
            worldJoinedLogged = true;
            worldLeftLogged = false;
            testWorldTicks = 0;
            testAfterLeftTicks = 0;
            testDisconnectRequested = false;
            renderDistanceAtJoin = client.options == null ? -1 : client.options.getViewDistance().getValue();
            heapUsedAtJoin = usedHeapMB();
            heapMax = Runtime.getRuntime().maxMemory() / (1024 * 1024);
            marker(WORLD_JOINED + " dimension=" + joined.dimensionId() + " session=" + joined.sessionId()
                    + " tick=" + joined.tick());
        });
        // DISCONNECT may fire on the network thread (ClientConnection channelInactive), so always
        // marshal the state mutation onto the client main thread.
        ClientPlayConnectionEvents.DISCONNECT.register((handler, client) -> {
            marker("MC_AI_DISCONNECT_EVENT thread=" + (client.isOnThread() ? "client" : "other"));
            client.execute(this::handleWorldDisconnect);
        });
        ClientWorldEvents.AFTER_CLIENT_WORLD_CHANGE.register((client, world) -> {
            RuntimeSnapshot snapshot = adapter.snapshot();
            if (world == null) {
                if (snapshot.state() == RuntimeState.IN_WORLD) {
                    adapter.worldLeft();
                    worldLeftTick = adapter.snapshot().tick();
                    if (!worldLeftLogged) {
                        worldLeftLogged = true;
                        marker(WORLD_LEFT + " tick=" + worldLeftTick + " session=" + worldJoinedSession);
                    }
                }
                return;
            }
            String dimension = dimensionOf(client);
            if (snapshot.state() == RuntimeState.IN_WORLD && !dimension.isEmpty()
                    && !dimension.equals(snapshot.dimensionId())) {
                adapter.dimensionChanged(dimension);
                marker(DIMENSION_CHANGED + " dimension=" + dimension + " session=" + adapter.snapshot().sessionId()
                        + " tick=" + adapter.snapshot().tick());
            }
        });
        ClientLifecycleEvents.CLIENT_STOPPING.register(this::onClientStopping);
    }

    private void onClientTick(MinecraftClient client) {
        // Defensive world-leave detection on the client main thread: the DISCONNECT event may be
        // dispatched on the network thread, and the client world can also be cleared without it.
        if (adapter.snapshot().state() == RuntimeState.IN_WORLD
                && (client.world == null || client.player == null)) {
            handleWorldDisconnect();
        }
        if (testMode) {
            long start = System.nanoTime();
            adapter.tick();
            long elapsed = System.nanoTime() - start;
            tickCallbackSamples++;
            tickCallbackTotalNanos += elapsed;
            tickCallbackMaxNanos = Math.max(tickCallbackMaxNanos, elapsed);
            handleTestMode(client);
        } else {
            adapter.tick();
        }
    }

    private void handleTestMode(MinecraftClient client) {
        RuntimeSnapshot snapshot = adapter.snapshot();
        if (snapshot.state() == RuntimeState.IN_WORLD && !testDisconnectRequested) {
            testWorldTicks++;
            if (testWorldTicks >= 20) {
                testDisconnectRequested = true;
                marker("MC_AI_TEST_DISCONNECT_REQUESTED tick=" + snapshot.tick()
                        + " dimension=" + snapshot.dimensionId() + " session=" + snapshot.sessionId());
                // Disconnect the world connection first: client.disconnect() waits for the
                // integrated server to stop, which only happens after the connection closes.
                if (client.world != null) {
                    client.world.disconnect();
                }
                client.disconnect(new TitleScreen());
            }
            return;
        }
        if (testDisconnectRequested && snapshot.state() == RuntimeState.WORLD_DISCONNECTED) {
            testAfterLeftTicks++;
            if (testAfterLeftTicks >= 5) {
                client.scheduleStop();
            }
        }
    }

    private void handleWorldDisconnect() {
        if (adapter.snapshot().state() == RuntimeState.IN_WORLD) {
            adapter.worldLeft();
            worldLeftTick = adapter.snapshot().tick();
            if (!worldLeftLogged) {
                worldLeftLogged = true;
                marker(WORLD_LEFT + " tick=" + worldLeftTick + " session=" + worldJoinedSession);
            }
        }
    }

    private void onClientStopping(MinecraftClient client) {
        if (stoppingHandled) {
            return;
        }
        stoppingHandled = true;
        handleWorldDisconnect();
        RuntimeSnapshot snapshot = adapter.snapshot();
        marker(CLIENT_STOPPING + " tick=" + snapshot.tick() + " state=" + snapshot.state());
        try {
            adapter.clientStopping();
        } catch (Throwable failure) {
            failureDetail = failure.getClass().getSimpleName() + ": " + failure.getMessage();
            adapter.failed(failureDetail);
        }
        if (externalPluginHost != null) {
            try {
                externalPluginHost.close();
                marker("MC_AI_EXTERNAL_PLUGINS_STOPPED");
            } catch (Throwable failure) {
                failureDetail = failure.getClass().getSimpleName() + ": " + failure.getMessage();
                marker(PLUGIN_LOAD_FAILED + " stop " + failureDetail);
            }
            externalPluginHost = null;
        }
        if (pluginManager != null) {
            try {
                pluginManager.stopAll();
                marker(PLUGIN_STOPPED + " id=" + McAiRuntimePlugin.PLUGIN_ID);
            } catch (Throwable failure) {
                failureDetail = failure.getClass().getSimpleName() + ": " + failure.getMessage();
                marker(BOOTSTRAP_FAILED + " plugin-stop " + failureDetail);
            }
        }
        try {
            adapter.clientStopped();
        } catch (Throwable failure) {
            failureDetail = failure.getClass().getSimpleName() + ": " + failure.getMessage();
        }
        RuntimeSnapshot end = adapter.snapshot();
        marker(CLIENT_STOPPED + " state=" + end.state() + " tick=" + end.tick()
                + " events=" + end.eventSequence());
        writeTestResult(end);
    }

    private static void loadExternalPlugins(PluginManager manager) {
        String dir = System.getProperty("mcai.plugins.dir");
        if (dir == null || dir.isBlank()) {
            return;
        }
        PluginStore store = new PluginStore(Path.of(dir));
        PluginHost host = new PluginHost(store, manager);
        int loaded = 0;
        int failed = 0;
        for (String id : store.enabled()) {
            try {
                if (!host.isLoaded(id)) {
                    host.load(id);
                }
                loaded++;
            } catch (Throwable failure) {
                failed++;
                marker(PLUGIN_LOAD_FAILED + " id=" + id + " error=" + failure.getClass().getSimpleName()
                        + ": " + failure.getMessage());
            }
        }
        for (String id : store.enabled()) {
            if (!host.isLoaded(id)) {
                continue;
            }
            try {
                host.start(id);
                marker(EXTERNAL_PLUGIN_STARTED + " id=" + id);
            } catch (Throwable failure) {
                failed++;
                marker(PLUGIN_START_FAILED + " id=" + id + " error=" + failure.getClass().getSimpleName()
                        + ": " + failure.getMessage());
            }
        }
        externalPluginHost = host;
        marker(EXTERNAL_PLUGIN_HOST_READY + " loaded=" + loaded + " failed=" + failed);
    }

    private void writeTestResult(RuntimeSnapshot end) {
        if (!testMode) {
            return;
        }
        try (PrintWriter out = new PrintWriter(new FileWriter(testOut))) {
            out.println("{");
            out.println("  \"kind\": \"done\",");
            out.println("  \"adapterId\": \"" + escape(adapter.descriptor().adapterId()) + "\",");
            out.println("  \"loader\": \"" + escape(adapter.descriptor().loader()) + "\",");
            out.println("  \"loaderVersion\": \"" + escape(adapter.descriptor().loaderVersion()) + "\",");
            out.println("  \"gameVersion\": \"" + escape(adapter.descriptor().gameVersion()) + "\",");
            out.println("  \"protocolVersion\": " + adapter.descriptor().protocolVersion() + ",");
            out.println("  \"renderDistance\": " + renderDistanceAtJoin + ",");
            out.println("  \"finalState\": \"" + end.state() + "\",");
            out.println("  \"finalDimensionId\": \"" + escape(end.dimensionId()) + "\",");
            out.println("  \"finalSessionId\": " + end.sessionId() + ",");
            out.println("  \"finalTick\": " + end.tick() + ",");
            out.println("  \"eventSequence\": " + end.eventSequence() + ",");
            out.println("  \"worldJoinedLogged\": " + worldJoinedLogged + ",");
            out.println("  \"worldLeftLogged\": " + worldLeftLogged + ",");
            out.println("  \"worldJoinedTick\": " + worldJoinedTick + ",");
            out.println("  \"worldLeftTick\": " + worldLeftTick + ",");
            out.println("  \"worldJoinedDimension\": \"" + escape(worldJoinedDimension) + "\",");
            out.println("  \"worldJoinedSession\": " + worldJoinedSession + ",");
            out.println("  \"bootstrapNanos\": " + (bootstrapDoneNanos - bootStartNanos) + ",");
            out.println("  \"adapterCreateNanos\": " + adapterCreateNanos + ",");
            out.println("  \"pluginStartNanos\": " + pluginStartNanos + ",");
            out.println("  \"clientReadyNanos\": " + (clientReadyNanos > 0 ? clientReadyNanos - bootStartNanos : -1) + ",");
            out.println("  \"tickCallbackSamples\": " + tickCallbackSamples + ",");
            out.println("  \"tickCallbackTotalNanos\": " + tickCallbackTotalNanos + ",");
            out.println("  \"tickCallbackMaxNanos\": " + tickCallbackMaxNanos + ",");
            out.println("  \"heapUsedMBAtJoin\": " + heapUsedAtJoin + ",");
            out.println("  \"heapMaxMB\": " + heapMax + ",");
            out.println("  \"failure\": \"" + escape(failureDetail) + "\"");
            out.println("}");
        } catch (Exception e) {
            marker("MC_AI_TEST_WRITE_FAILED " + e);
        }
    }

    private static String dimensionOf(MinecraftClient client) {
        if (client.world == null) {
            return "";
        }
        return client.world.getRegistryKey().getValue().toString();
    }

    private static long usedHeapMB() {
        Runtime runtime = Runtime.getRuntime();
        return (runtime.totalMemory() - runtime.freeMemory()) / (1024 * 1024);
    }

    private static void marker(String marker) {
        System.out.println(marker);
        System.out.flush();
    }

    private static String escape(String value) {
        if (value == null) {
            return "";
        }
        return value.replace("\\", "\\\\").replace("\"", "\\\"").replace("\n", " ");
    }

    /** Generic runtime service accessor for other modules/tests; null before bootstrap completes. */
    public static RuntimeAdapter runtimeAdapter() {
        return adapter;
    }

    public static PluginManager pluginManager() {
        return pluginManager;
    }
}
