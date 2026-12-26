package io.mcai.fabric;

import io.mcai.api.McAiPlugin;
import io.mcai.api.PluginContext;
import io.mcai.runtime.RuntimeAdapter;

import java.util.Objects;

/**
 * Built-in plugin that exposes the Fabric runtime adapter as a generic RuntimeAdapter service.
 * Explicitly constructed by the Fabric entrypoint; never discovered or loaded dynamically.
 */
public final class McAiRuntimePlugin implements McAiPlugin {
    public static final String PLUGIN_ID = "mc-ai-runtime";

    private final RuntimeAdapter adapter;
    private final Runnable shutdown;
    private boolean started;

    public McAiRuntimePlugin(RuntimeAdapter adapter, Runnable shutdown) {
        this.adapter = Objects.requireNonNull(adapter, "adapter");
        this.shutdown = Objects.requireNonNull(shutdown, "shutdown");
    }

    @Override
    public void onStart(PluginContext context) {
        if (started) {
            return;
        }
        context.registerService(RuntimeAdapter.class, adapter);
        started = true;
    }

    @Override
    public void onStop(PluginContext context) {
        if (!started) {
            return;
        }
        started = false;
        shutdown.run();
    }

    public boolean isStarted() {
        return started;
    }
}
