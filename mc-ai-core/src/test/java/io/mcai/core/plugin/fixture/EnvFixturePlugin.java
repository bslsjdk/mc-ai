package io.mcai.core.plugin.fixture;

import io.mcai.api.McAiPlugin;
import io.mcai.api.PluginContext;

import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;

/** Test plugin that reports which host environment variables are visible in the child JVM. */
public final class EnvFixturePlugin implements McAiPlugin {
    @Override
    public void onStart(PluginContext context) throws Exception {
        String marker = System.getProperty("mcai.test.marker");
        String report = "envSize=" + System.getenv().size() + "\n"
                + "hasGithubToken=" + System.getenv().containsKey("GITHUB_TOKEN") + "\n"
                + "hasHome=" + System.getenv().containsKey("HOME") + "\n"
                + "hasPath=" + System.getenv().containsKey("PATH") + "\n";
        Files.writeString(Path.of(marker), report, StandardCharsets.UTF_8);
    }

    @Override
    public void onStop(PluginContext context) {
        // nothing to release
    }
}
