package io.mcai.core.plugin.fixture;

import io.mcai.api.McAiPlugin;
import io.mcai.api.PluginContext;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardOpenOption;

/** Test plugin packaged into a JAR at test runtime by PluginHostTest. */
public final class FixturePlugin implements McAiPlugin {
    @Override
    public void onStart(PluginContext context) throws IOException {
        record("start:" + context.pluginId());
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
