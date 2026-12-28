package io.mcai.core.plugin;

import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

import java.io.InputStream;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;

import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

class PluginHostEnvironmentTest {
    @TempDir
    Path temp;

    private Path pack(String target, List<String> entries) throws Exception {
        Path jar = temp.resolve(target);
        try (var out = new java.util.zip.ZipOutputStream(Files.newOutputStream(jar))) {
            for (String entry : entries) {
                try (InputStream in = PluginHostEnvironmentTest.class.getClassLoader().getResourceAsStream(entry)) {
                    if (in == null) throw new IllegalStateException("missing: " + entry);
                    out.putNextEntry(new java.util.zip.ZipEntry(entry));
                    in.transferTo(out);
                    out.closeEntry();
                }
            }
        }
        return jar;
    }

    @Test
    void childJvmInheritsNoHostEnvironmentVariables() throws Exception {
        Path apiJar = pack("mc-ai-api.jar", List.of(
                "io/mcai/api/McAiPlugin.class", "io/mcai/api/PluginApiVersion.class",
                "io/mcai/api/PluginCapability.class", "io/mcai/api/PluginContext.class",
                "io/mcai/api/PluginDependency.class", "io/mcai/api/PluginDescriptor.class",
                "io/mcai/api/PluginException.class", "io/mcai/api/PluginHostRpc.class",
                "io/mcai/api/PluginState.class", "io/mcai/api/PluginValidation.class"));
        Path coreJar = pack("mc-ai-core.jar", List.of(
                "io/mcai/core/plugin/PluginHostMain.class",
                "io/mcai/core/plugin/PluginHostMain$IsolatedContext.class"));
        Path fixtureJar = pack("fixture.jar", List.of(
                "io/mcai/core/plugin/fixture/EnvFixturePlugin.class"));

        Path src = temp.resolve("src");
        Files.createDirectories(src);
        Files.copy(fixtureJar, src.resolve("fixture.jar"));
        Files.writeString(src.resolve("plugin.json"), "{\"id\":\"example.env\",\"version\":\"1.0.0\","
                + "\"apiVersion\":\"1.0\",\"entrypoint\":\"io.mcai.core.plugin.fixture.EnvFixturePlugin\","
                + "\"permissions\":[\"READ_GAME_STATE\"],"
                + "\"files\":[{\"path\":\"fixture.jar\",\"sha256\":\""
                + PluginStore.sha256Public(Files.readAllBytes(fixtureJar)) + "\"}]}");
        PluginStore store = new PluginStore(temp.resolve("plugins"));
        PluginStore.InstalledPlugin installed = store.install(src);

        Path marker = temp.resolve("env-marker.txt");
        System.setProperty("mcai.test.marker", marker.toString());
        try {
            try (PluginHostProcess child = PluginHostProcess.start(installed, apiJar.toString(),
                    coreJar.toString(), 64, 10000)) {
                child.send("START");
                long deadline = System.currentTimeMillis() + 5000;
                while (System.currentTimeMillis() < deadline && !Files.exists(marker)) {
                    Thread.sleep(50);
                }
                assertTrue(Files.exists(marker), "child did not write environment report");
                String report = Files.readString(marker);
                assertTrue(report.contains("envSize=0"), report);
                assertFalse(report.contains("hasGithubToken=true"), report);
                assertFalse(report.contains("hasHome=true"), report);
                assertFalse(report.contains("hasPath=true"), report);
            }
        } finally {
            System.clearProperty("mcai.test.marker");
        }
    }
}
