package io.mcai.core.plugin;

import io.mcai.api.PluginException;
import io.mcai.api.PluginState;
import io.mcai.core.PluginManager;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.security.MessageDigest;
import java.util.HexFormat;
import java.util.List;
import java.util.zip.ZipEntry;
import java.util.zip.ZipOutputStream;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

class PluginHostTest {
    @TempDir
    Path temp;

    private static String sha256(byte[] data) {
        try {
            return HexFormat.of().formatHex(MessageDigest.getInstance("SHA-256").digest(data));
        } catch (Exception e) {
            throw new IllegalStateException(e);
        }
    }

    private Path buildPluginSource() throws IOException {
        Path dir = temp.resolve("src-example.fixture-1.0.0");
        Files.createDirectories(dir);
        Path jar = dir.resolve("plugin.jar");
        String entry = "io/mcai/core/plugin/fixture/FixturePlugin.class";
        try (InputStream in = PluginHostTest.class.getClassLoader().getResourceAsStream(entry);
             ZipOutputStream out = new ZipOutputStream(Files.newOutputStream(jar))) {
            if (in == null) {
                throw new IllegalStateException("fixture class not found: " + entry);
            }
            out.putNextEntry(new ZipEntry(entry));
            in.transferTo(out);
            out.closeEntry();
        }
        byte[] bytes = Files.readAllBytes(jar);
        String json = "{\"id\":\"example.fixture\",\"version\":\"1.0.0\",\"apiVersion\":\"1.0\","
                + "\"entrypoint\":\"io.mcai.core.plugin.fixture.FixturePlugin\","
                + "\"permissions\":[\"READ_GAME_STATE\"],\"capabilities\":[\"CORE\",\"visual\"],"
                + "\"files\":[{\"path\":\"plugin.jar\",\"sha256\":\"" + sha256(bytes) + "\"}]}";
        Files.writeString(dir.resolve("plugin.json"), json);
        return dir;
    }

    @Test
    void loadStartStopRequiresGrantAndUsesIsolatedLoader() throws IOException {
        Path marker = temp.resolve("marker.txt");
        System.setProperty("mcai.test.marker", marker.toString());
        try {
            PluginStore store = new PluginStore(temp.resolve("plugins"));
            PluginManager manager = new PluginManager();
            PluginHost host = new PluginHost(store, manager);
            PluginStore.InstalledPlugin installed = store.install(buildPluginSource());
            store.enable("example.fixture");

            assertThrows(PluginException.class, () -> host.load("example.fixture"),
                    "loading without a permission grant must be rejected");

            store.grants().grant(installed.manifest(), installed.contentHash());
            host.loadEnabled();
            assertTrue(host.isLoaded("example.fixture"));
            host.startAll();
            assertEquals(PluginState.STARTED, manager.stateOf("example.fixture"));
            assertTrue(Files.readString(marker).contains("start:example.fixture"));

            host.stopAll();
            assertEquals(PluginState.STOPPED, manager.stateOf("example.fixture"));
            assertTrue(Files.readString(marker).contains("stop:example.fixture"));
            host.unload("example.fixture");
            assertFalse(host.isLoaded("example.fixture"));
            host.close();
        } finally {
            System.clearProperty("mcai.test.marker");
        }
    }

    @Test
    void entrypointMustImplementMcAiPlugin() throws IOException {
        Path dir = temp.resolve("src-bad-1.0.0");
        Files.createDirectories(dir);
        Path jar = dir.resolve("plugin.jar");
        try (ZipOutputStream out = new ZipOutputStream(Files.newOutputStream(jar))) {
            out.putNextEntry(new ZipEntry("io/mcai/core/plugin/fixture/FixturePlugin.class"));
            out.write(new byte[]{1, 2, 3});
            out.closeEntry();
        }
        byte[] bytes = Files.readAllBytes(jar);
        Files.writeString(dir.resolve("plugin.json"), "{\"id\":\"example.bad\",\"version\":\"1.0.0\","
                + "\"apiVersion\":\"1.0\",\"entrypoint\":\"io.example.Missing\","
                + "\"files\":[{\"path\":\"plugin.jar\",\"sha256\":\"" + sha256(bytes) + "\"}]}");
        PluginStore store = new PluginStore(temp.resolve("plugins"));
        PluginHost host = new PluginHost(store, new PluginManager());
        PluginStore.InstalledPlugin installed = store.install(dir);
        store.grants().grant(installed.manifest(), installed.contentHash());
        PluginException failure = assertThrows(PluginException.class, () -> host.load("example.bad"));
        assertTrue(failure.getMessage().contains("io.example.Missing"));
        assertFalse(host.isLoaded("example.bad"));
    }
}
