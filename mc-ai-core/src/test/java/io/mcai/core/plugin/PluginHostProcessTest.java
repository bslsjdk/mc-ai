package io.mcai.core.plugin;

import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

import java.io.IOException;
import java.io.InputStream;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;
import java.util.Map;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

class PluginHostProcessTest {
    @TempDir
    Path temp;

    @Test
    void realChildJvmStartsStopAndRejectsBadHeap() throws Exception {
        Path apiJar = temp.resolve("mc-ai-api.jar");
        Path coreJar = temp.resolve("mc-ai-core.jar");
        try (var out = new java.util.zip.ZipOutputStream(Files.newOutputStream(apiJar))) {
            for (String name : List.of("McAiPlugin.class", "PluginApiVersion.class", "PluginCapability.class",
                    "PluginContext.class", "PluginDependency.class", "PluginDescriptor.class",
                    "PluginException.class", "PluginHostRpc.class", "PluginState.class", "PluginValidation.class")) {
                String entry = "io/mcai/api/" + name;
                try (InputStream in = PluginHostProcessTest.class.getClassLoader().getResourceAsStream(entry)) {
                    if (in == null) continue;
                    out.putNextEntry(new java.util.zip.ZipEntry(entry));
                    in.transferTo(out);
                    out.closeEntry();
                }
            }
        }
        try (var out = new java.util.zip.ZipOutputStream(Files.newOutputStream(coreJar))) {
            for (String name : List.of("io/mcai/core/plugin/PluginHostMain.class",
                    "io/mcai/core/plugin/PluginHostMain$IsolatedContext.class")) {
                try (InputStream in = PluginHostProcessTest.class.getClassLoader().getResourceAsStream(name)) {
                    if (in == null) continue;
                    out.putNextEntry(new java.util.zip.ZipEntry(name));
                    in.transferTo(out);
                    out.closeEntry();
                }
            }
        }
        Path fixtureJar = temp.resolve("fixture.jar");
        String entry = "io/mcai/core/plugin/fixture/FixturePlugin.class";
        try (var in = PluginHostProcessTest.class.getClassLoader().getResourceAsStream(entry);
             var out = new java.util.zip.ZipOutputStream(Files.newOutputStream(fixtureJar))) {
            out.putNextEntry(new java.util.zip.ZipEntry(entry));
            in.transferTo(out);
            out.closeEntry();
        }
        Files.copy(fixtureJar, temp.resolve("fixture-copy.jar"));
        Path src = temp.resolve("src");
        Files.createDirectories(src);
        Files.copy(fixtureJar, src.resolve("fixture.jar"));
        Files.writeString(src.resolve("plugin.json"), "{\"id\":\"example.isolated\",\"version\":\"1.0.0\","
                + "\"apiVersion\":\"1.0\",\"entrypoint\":\"io.mcai.core.plugin.fixture.FixturePlugin\","
                + "\"permissions\":[\"READ_GAME_STATE\"],"
                + "\"files\":[{\"path\":\"fixture.jar\",\"sha256\":\""
                + PluginStore.sha256Public(Files.readAllBytes(fixtureJar)) + "\"}]}");
        PluginStore store = new PluginStore(temp.resolve("plugins"));
        PluginStore.InstalledPlugin installed = store.install(src);

        assertThrows(IllegalArgumentException.class,
                () -> PluginHostProcess.start(installed, apiJar.toString(), 16, 5000));
        assertThrows(IllegalStateException.class,
                () -> PluginHostProcess.start(installed, temp.resolve("missing.jar").toString(), 64, 5000));
        // The child classpath has only mc-ai-api + PluginHostMain + the plugin's own jar.
        // FixturePlugin starts/stops inside that child and records lifecycle markers to a temp file.
        Path marker = temp.resolve("child-marker.txt");
        System.setProperty("mcai.test.marker", marker.toString());
        try {
            try (PluginHostProcess child = PluginHostProcess.start(installed, apiJar.toString(),
                    coreJar.toString(), 64, 10000)) {
                assertTrue(child.alive());
                assertEquals("example.isolated", child.status().get("pluginId"));
                assertEquals(true, child.status().get("isolated"));
                child.send("START");
                Thread.sleep(400);
                assertTrue(Files.readString(marker).contains("start:example.isolated"));
                child.send("STOP");
            }
            assertTrue(Files.readString(marker).contains("stop:example.isolated"));
        } finally {
            System.clearProperty("mcai.test.marker");
        }
    }
}
