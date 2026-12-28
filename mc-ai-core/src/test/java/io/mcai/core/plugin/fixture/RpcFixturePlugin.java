package io.mcai.core.plugin.fixture;

import io.mcai.api.McAiPlugin;
import io.mcai.api.PluginContext;
import io.mcai.api.PluginHostRpc;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardOpenOption;
import java.util.Optional;

/** Test plugin that exercises the permission-gated host RPC channel from an isolated JVM. */
public final class RpcFixturePlugin implements McAiPlugin {
    @Override
    public void onStart(PluginContext context) throws IOException {
        Optional<PluginHostRpc> rpc = context.findService(PluginHostRpc.class);
        String result = rpc.isEmpty() ? "NO_RPC" : rpc.get().call("game.read_state", "{\"key\":\"alpha\"}");
        record("start:" + context.pluginId() + "|rpc:" + result);
    }

    @Override
    public void onStop(PluginContext context) throws IOException {
        record("stop:" + context.pluginId());
    }

    private static void record(String line) throws IOException {
        String marker = System.getProperty("mcai.test.marker");
        if (marker == null || marker.isBlank()) {
            marker = System.getenv("MCAI_TEST_MARKER");
        }
        if (marker == null || marker.isBlank()) {
            return;
        }
        Files.writeString(Path.of(marker), line + "\n", StandardCharsets.UTF_8,
                StandardOpenOption.CREATE, StandardOpenOption.APPEND);
    }
}
