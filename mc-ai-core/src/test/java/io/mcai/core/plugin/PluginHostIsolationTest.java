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
import java.util.Map;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

class PluginHostIsolationTest {
    @TempDir
    Path temp;

    private static final List<String> API_CLASSES = List.of("McAiPlugin.class", "PluginApiVersion.class",
            "PluginCapability.class", "PluginContext.class", "PluginDependency.class", "PluginDescriptor.class",
            "PluginException.class", "PluginHostRpc.class", "PluginState.class", "PluginValidation.class");

    private static void writeJarEntry(java.util.zip.ZipOutputStream out, String name) throws IOException {
        try (InputStream in = PluginHostIsolationTest.class.getClassLoader().getResourceAsStream(name)) {
            if (in == null) throw new IllegalStateException("missing class: " + name);
            out.putNextEntry(new java.util.zip.ZipEntry(name));
            in.transferTo(out);
            out.closeEntry();
        }
    }

    private Path buildApiJar() throws IOException {
        Path apiJar = temp.resolve("mc-ai-api.jar");
        try (var out = new java.util.zip.ZipOutputStream(Files.newOutputStream(apiJar))) {
            for (String name : API_CLASSES) {
                writeJarEntry(out, "io/mcai/api/" + name);
            }
        }
        return apiJar;
    }

    private Path buildCoreJar() throws IOException {
        Path coreJar = temp.resolve("mc-ai-core.jar");
        try (var out = new java.util.zip.ZipOutputStream(Files.newOutputStream(coreJar))) {
            writeJarEntry(out, "io/mcai/core/plugin/PluginHostMain.class");
            writeJarEntry(out, "io/mcai/core/plugin/PluginHostMain$IsolatedContext.class");
        }
        return coreJar;
    }

    private Path buildPluginSource(String id, String fixtureClass, String permissions, String filePrefix) throws IOException {
        Path fixtureJar = temp.resolve(filePrefix + ".jar");
        try (var out = new java.util.zip.ZipOutputStream(Files.newOutputStream(fixtureJar))) {
            writeJarEntry(out, "io/mcai/core/plugin/fixture/" + fixtureClass + ".class");
        }
        Path src = temp.resolve("src-" + id);
        Files.createDirectories(src);
        Files.copy(fixtureJar, src.resolve("plugin.jar"));
        Files.writeString(src.resolve("plugin.json"), "{\"id\":\"" + id + "\",\"version\":\"1.0.0\","
                + "\"apiVersion\":\"1.0\",\"entrypoint\":\"io.mcai.core.plugin.fixture." + fixtureClass + "\","
                + "\"permissions\":" + permissions + ","
                + "\"files\":[{\"path\":\"plugin.jar\",\"sha256\":\""
                + PluginStore.sha256Public(Files.readAllBytes(fixtureJar)) + "\"}]}");
        return src;
    }

    @Test
    void isolatedPluginRunsInChildJvmThroughDefaultHost() throws Exception {
        Path apiJar = buildApiJar();
        Path coreJar = buildCoreJar();
        Path src = buildPluginSource("example.isolated", "FixturePlugin", "[\"READ_GAME_STATE\"]", "fixture");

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

    @Test
    void hostRpcIsPermissionGatedForIsolatedPlugins() throws Exception {
        Path apiJar = buildApiJar();
        Path coreJar = buildCoreJar();
        Path allowedSrc = buildPluginSource("example.rpc-allowed", "RpcFixturePlugin",
                "[\"READ_GAME_STATE\"]", "rpc-allowed");
        Path deniedSrc = buildPluginSource("example.rpc-denied", "RpcFixturePlugin",
                "[\"ACCESS_FILES\"]", "rpc-denied");

        Path marker = temp.resolve("rpc-marker.txt");
        System.setProperty("mcai.test.marker", marker.toString());
        try {
            PluginStore store = new PluginStore(temp.resolve("plugins"));
            PluginManager manager = new PluginManager();
            PluginRpcBroker.Backend backend = (pluginId, method, args) ->
                    Map.of("method", method, "key", String.valueOf(args.get("key")), "plugin", pluginId);
            PluginIsolationConfig isolation = PluginIsolationConfig.of(apiJar, coreJar, 64,
                    id -> id.startsWith("example.rpc"), backend);
            PluginHost host = new PluginHost(store, manager, new PluginLog(), isolation);

            PluginStore.InstalledPlugin allowed = store.install(allowedSrc);
            PluginStore.InstalledPlugin denied = store.install(deniedSrc);
            store.grants().grant(allowed.manifest(), allowed.contentHash());
            store.grants().grant(denied.manifest(), denied.contentHash());
            store.enable(allowed.id());
            store.enable(denied.id());
            host.loadEnabled();
            host.startAll();

            long deadline = System.currentTimeMillis() + 8000;
            while (System.currentTimeMillis() < deadline) {
                if (Files.exists(marker)) {
                    String content = Files.readString(marker);
                    if (content.contains("example.rpc-allowed") && content.contains("example.rpc-denied")) {
                        break;
                    }
                }
                Thread.sleep(50);
            }
            String content = Files.readString(marker);
            assertTrue(content.contains("\"ok\":true"), "allowed plugin should get ok result: " + content);
            assertTrue(content.contains("alpha"), "allowed plugin should receive backend value: " + content);
            assertTrue(content.contains("\"error\":\"DENIED\""), "denied plugin should get DENIED: " + content);
            assertFalse(host.log().query("example.rpc-denied", 20).isEmpty());
            host.close();
        } finally {
            System.clearProperty("mcai.test.marker");
        }
    }
}
