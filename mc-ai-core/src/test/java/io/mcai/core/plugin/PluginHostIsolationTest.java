package io.mcai.core.plugin;

import io.mcai.api.PluginException;
import io.mcai.core.PluginManager;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

import java.io.IOException;
import java.io.InputStream;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

class PluginHostIsolationTest {
    @TempDir
    Path temp;

    private static void writeJarEntry(java.util.zip.ZipOutputStream out, String name) throws IOException {
        try (InputStream in = PluginHostIsolationTest.class.getClassLoader().getResourceAsStream(name)) {
            if (in == null) throw new IllegalStateException("missing class: " + name);
            out.putNextEntry(new java.util.zip.ZipEntry(name));
            in.transferTo(out);
            out.closeEntry();
        }
    }

    @Test
    void isolatedPluginRunsInChildJvmThroughDefaultHost() throws Exception {
        Path apiJar = temp.resolve("mc-ai-api.jar");
        Path coreJar = temp.resolve("mc-ai-core.jar");
        try (var out = new java.util.zip.ZipOutputStream(Files.newOutputStream(apiJar))) {
            for (String name : List.of("McAiPlugin.class", "PluginApiVersion.class", "PluginCapability.class",
                    "PluginContext.class", "PluginDependency.class", "PluginDescriptor.class",
                    "PluginException.class", "PluginState.class", "PluginValidation.class")) {
                writeJarEntry(out, "io/mcai/api/" + name);
            }
        }
        try (var out = new java.util.zip.ZipOutputStream(Files.newOutputStream(coreJar))) {
            writeJarEntry(out, "io/mcai/core/plugin/PluginHostMain.class");
            writeJarEntry(out, "io/mcai/core/plugin/PluginHostMain$IsolatedContext.class");
        }
        Path fixtureJar = temp.resolve("fixture.jar");
        try (var out = new java.util.zip.ZipOutputStream(Files.newOutputStream(fixtureJar))) {
            writeJarEntry(out, "io/mcai/core/plugin/fixture/FixturePlugin.class");
        }
        Path src = temp.resolve("src");
        Files.createDirectories(src);
        Files.copy(fixtureJar, src.resolve("fixture.jar"));
        Files.writeString(src.resolve("plugin.json"), "{\"id\":\"example.isolated\",\"version\":\"1.0.0\","
                + "\"apiVersion\":\"1.0\",\"entrypoint\":\"io.mcai.core.plugin.fixture.FixturePlugin\","
                + "\"permissions\":[\"READ_GAME_STATE\"],"
                + "\"files\":[{\"path\":\"fixture.jar\",\"sha256\":\""
                + PluginStore.sha256Public(Files.readAllBytes(fixtureJar)) + "\"}]}");

        Path marker = temp.resolve("child-marker.txt");
        System.setProperty("mcai.test.marker", marker.toString());
        try {
            PluginStore store = new PluginStore(temp.resolve("plugins"));
            PluginIsolationConfig isolation = PluginIsolationConfig.of(apiJar, coreJar, 64, id -> id.equals("example.isolated"));
            PluginManager manager = new PluginManager();
            PluginHost host = new PluginHost(store, manager, new PluginLog(), isolation);
            PluginStore.InstalledPlugin installed = store.install(src);
            store.enable(installed.id());

            assertThrows(PluginException.class, () -> host.loadEnabled(), "grant is still required");
            store.grants().grant(installed.manifest(), installed.contentHash());

            host.loadEnabled();
            assertTrue(host.isLoaded("example.isolated"));
            assertEquals("LOADED", host.stateOf("example.isolated"));
            assertThrows(PluginException.class, () -> manager.stateOf("example.isolated"));

            host.startAll();
            assertEquals("STARTED", host.stateOf("example.isolated"));
            Thread.sleep(400);
            assertTrue(Files.readString(marker).contains("start:example.isolated"));

            host.unload("example.isolated");
            assertFalse(host.isLoaded("example.isolated"));
            assertTrue(Files.readString(marker).contains("stop:example.isolated"));
            host.close();
        } finally {
            System.clearProperty("mcai.test.marker");
        }
    }
}
