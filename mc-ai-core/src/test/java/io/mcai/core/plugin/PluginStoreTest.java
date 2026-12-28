package io.mcai.core.plugin;

import io.mcai.api.PluginDependency;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.security.MessageDigest;
import java.util.HexFormat;
import java.util.List;
import java.util.Set;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

class PluginStoreTest {
    @TempDir
    Path temp;

    private static String sha256(byte[] data) {
        try {
            return HexFormat.of().formatHex(MessageDigest.getInstance("SHA-256").digest(data));
        } catch (Exception e) {
            throw new IllegalStateException(e);
        }
    }

    private Path source(String id, String version, String jarContent, String... dependencies) throws IOException {
        Path dir = temp.resolve("src-" + id + "-" + version);
        Files.createDirectories(dir);
        byte[] jar = jarContent.getBytes(StandardCharsets.UTF_8);
        Files.write(dir.resolve("plugin.jar"), jar);
        String deps = "";
        if (dependencies.length > 0) {
            StringBuilder sb = new StringBuilder(",\"dependencies\":[");
            for (int i = 0; i < dependencies.length; i++) {
                if (i > 0) sb.append(',');
                sb.append("\"").append(dependencies[i]).append("\"");
            }
            deps = sb.append("]").toString();
        }
        String json = "{\"id\":\"" + id + "\",\"version\":\"" + version + "\",\"apiVersion\":\"1.0\","
                + "\"entrypoint\":\"io.example.Plugin\",\"permissions\":[\"READ_GAME_STATE\"],"
                + "\"capabilities\":[\"visual\"],\"files\":[{\"path\":\"plugin.jar\",\"sha256\":\""
                + sha256(jar) + "\"}]" + deps + "}";
        Files.writeString(dir.resolve("plugin.json"), json);
        return dir;
    }

    @Test
    void installEnableDisableUninstall() throws IOException {
        PluginStore store = new PluginStore(temp.resolve("plugins"));
        PluginStore.InstalledPlugin installed = store.install(source("example.visual", "1.0.0", "jar-v1"));
        assertEquals("example.visual", installed.id());
        assertEquals("1.0.0", installed.version());
        assertTrue(store.find("example.visual").isPresent());
        assertFalse(store.isEnabled("example.visual"));

        store.enable("example.visual");
        assertTrue(store.isEnabled("example.visual"));
        store.disable("example.visual");
        assertFalse(store.isEnabled("example.visual"));

        store.uninstall("example.visual");
        assertTrue(store.find("example.visual").isEmpty());
        assertTrue(store.installed().isEmpty());
    }

    @Test
    void installRejectsHashMismatchAndLeavesNoPartialPlugin() throws IOException {
        PluginStore store = new PluginStore(temp.resolve("plugins"));
        Path src = source("example.bad", "1.0.0", "jar-v1");
        Files.writeString(src.resolve("plugin.jar"), "tampered");
        assertThrows(IllegalStateException.class, () -> store.install(src));
        assertTrue(store.installed().isEmpty());
        assertFalse(Files.exists(temp.resolve("plugins").resolve("example.bad")));
    }

    @Test
    void installRejectsMissingDependencyAndDuplicateInstall() throws IOException {
        PluginStore store = new PluginStore(temp.resolve("plugins"));
        assertThrows(IllegalStateException.class, () -> store.install(source("example.child", "1.0.0", "j", "example.base")));
        store.install(source("example.base", "1.0.0", "base"));
        store.install(source("example.child", "1.0.0", "child", "example.base"));
        assertThrows(IllegalStateException.class, () -> store.install(source("example.base", "1.0.0", "base")));
    }

    @Test
    void uninstallRefusesWhenDependentInstalled() throws IOException {
        PluginStore store = new PluginStore(temp.resolve("plugins"));
        store.install(source("example.base", "1.0.0", "base"));
        store.install(source("example.child", "1.0.0", "child", "example.base"));
        assertThrows(IllegalStateException.class, () -> store.uninstall("example.base"));
        store.uninstall("example.child");
        store.uninstall("example.base");
    }

    @Test
    void updateReplacesOldVersionAndRequiresNewer() throws IOException {
        PluginStore store = new PluginStore(temp.resolve("plugins"));
        store.install(source("example.visual", "1.0.0", "jar-v1"));
        store.enable("example.visual");
        assertThrows(IllegalStateException.class,
                () -> store.update(source("example.visual", "0.9.0", "jar-v0")));
        PluginStore.InstalledPlugin updated = store.update(source("example.visual", "1.1.0", "jar-v2"));
        assertEquals("1.1.0", updated.version());
        assertEquals(1, store.installed().size());
        assertFalse(Files.exists(temp.resolve("plugins").resolve("example.visual").resolve("1.0.0")));
        assertTrue(store.isEnabled("example.visual"));
    }

    @Test
    void manifestParsingAndValidation() {
        PluginManifest manifest = PluginManifestParser.parse("{\"id\":\"example.visual\",\"version\":\"1.0.0\","
                + "\"apiVersion\":\"1.0\",\"entrypoint\":\"io.example.Plugin\",\"permissions\":[\"READ_GAME_STATE\"],"
                + "\"files\":[{\"path\":\"plugin.jar\",\"sha256\":\"" + "0".repeat(64) + "\"}]}");
        assertEquals(Set.of(PluginPermission.READ_GAME_STATE), manifest.permissions());
        assertEquals(List.of(), manifest.dependencies());
        assertThrows(IllegalArgumentException.class, () -> PluginManifestParser.parse("{\"id\":\"Bad Id\",\"version\":\"1.0.0\","
                + "\"apiVersion\":\"1.0\",\"entrypoint\":\"io.example.Plugin\",\"files\":[{\"path\":\"a.jar\",\"sha256\":\""
                + "0".repeat(64) + "\"}]}"));
        assertThrows(IllegalArgumentException.class, () -> PluginManifestParser.parse("{\"id\":\"example.a\",\"version\":\"1.0.0\","
                + "\"apiVersion\":\"1.0\",\"entrypoint\":\"io.example.Plugin\",\"permissions\":[\"NOPE\"],\"files\":[{\"path\":\"a.jar\","
                + "\"sha256\":\"" + "0".repeat(64) + "\"}]}"));
        assertThrows(IllegalArgumentException.class, () -> PluginManifestParser.parse("{\"id\":\"example.a\",\"version\":\"1.0.0\","
                + "\"apiVersion\":\"2.0\",\"entrypoint\":\"io.example.Plugin\",\"files\":[{\"path\":\"a.jar\",\"sha256\":\""
                + "0".repeat(64) + "\"}]}"));
    }

    @Test
    void grantsRequireReconfirmAfterChange() throws IOException {
        PluginStore store = new PluginStore(temp.resolve("plugins"));
        PluginStore.InstalledPlugin installed = store.install(source("example.visual", "1.0.0", "jar-v1"));
        PluginGrants grants = store.grants();
        assertFalse(grants.isGranted(installed.manifest(), installed.contentHash()));
        grants.grant(installed.manifest(), installed.contentHash());
        assertTrue(grants.isGranted(installed.manifest(), installed.contentHash()));

        PluginStore.InstalledPlugin updated = store.update(source("example.visual", "1.1.0", "jar-v2"));
        assertFalse(grants.isGranted(updated.manifest(), updated.contentHash()), "new version needs a new grant");
        grants.grant(updated.manifest(), updated.contentHash());
        assertTrue(grants.isGranted(updated.manifest(), updated.contentHash()));
    }
}
