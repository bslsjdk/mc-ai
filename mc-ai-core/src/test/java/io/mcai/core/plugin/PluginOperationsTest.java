package io.mcai.core.plugin;

import io.mcai.api.PluginException;
import io.mcai.core.PluginManager;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.security.MessageDigest;
import java.util.HexFormat;
import java.util.List;
import java.util.Map;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

class PluginOperationsTest {
    @TempDir
    Path temp;

    private static String sha256(byte[] data) {
        try {
            return HexFormat.of().formatHex(MessageDigest.getInstance("SHA-256").digest(data));
        } catch (Exception e) {
            throw new IllegalStateException(e);
        }
    }

    private Path source(String id, String version, String content, String... dependencies) throws IOException {
        Path dir = temp.resolve("src-" + id + "-" + version);
        Files.createDirectories(dir);
        byte[] jar = content.getBytes(StandardCharsets.UTF_8);
        Files.write(dir.resolve("plugin.jar"), jar);
        StringBuilder deps = new StringBuilder();
        if (dependencies.length > 0) {
            deps.append(",\"dependencies\":[");
            for (int i = 0; i < dependencies.length; i++) {
                if (i > 0) deps.append(',');
                deps.append('"').append(dependencies[i]).append('"');
            }
            deps.append(']');
        }
        Files.writeString(dir.resolve("plugin.json"), "{\"id\":\"" + id + "\",\"version\":\"" + version
                + "\",\"apiVersion\":\"1.0\",\"entrypoint\":\"io.example.Missing\",\"permissions\":"
                + "[\"READ_GAME_STATE\"],\"files\":[{\"path\":\"plugin.jar\",\"sha256\":\"" + sha256(jar)
                + "\"}]" + deps + "}");
        return dir;
    }

    @Test
    void listInstallUpdateEnableDisableUninstall() throws IOException {
        PluginStore store = new PluginStore(temp.resolve("plugins"));
        PluginHost host = new PluginHost(store, new PluginManager());
        PluginOperations ops = new PluginOperations(store, host);

        assertTrue(ops.list().isEmpty());
        Map<String, Object> installed = ops.install(source("example.visual", "1.0.0", "v1"));
        assertEquals("example.visual", installed.get("id"));
        assertEquals(1, ops.list().size());
        assertFalse((Boolean) ops.list().get(0).get("granted"));

        // Enabling requires a permission grant for the exact installed version/hash first.
        assertThrows(PluginException.class, () -> ops.enable("example.visual"));
        store.grants().grant(store.find("example.visual").orElseThrow().manifest(),
                store.find("example.visual").orElseThrow().contentHash());
        // The fixture entrypoint (io.example.Missing) cannot be instantiated; enable() still
        // records the enabled flag and surfaces the load failure to the caller.
        assertThrows(PluginException.class, () -> ops.enable("example.visual"));
        Map<String, Object> afterEnable = ops.list().get(0);
        assertTrue((Boolean) afterEnable.get("enabled"));
        assertEquals("NOT_LOADED", afterEnable.get("state"));

        ops.disable("example.visual");
        assertFalse((Boolean) ops.list().get(0).get("enabled"));

        ops.update(source("example.visual", "1.1.0", "v2"));
        assertEquals("1.1.0", ops.list().get(0).get("version"));

        ops.uninstall("example.visual");
        assertTrue(ops.list().isEmpty());
    }

    @Test
    void uninstallIsRefusedWhileDependentInstalled() throws IOException {
        PluginStore store = new PluginStore(temp.resolve("plugins"));
        PluginOperations ops = new PluginOperations(store, new PluginHost(store, new PluginManager()));
        ops.install(source("example.base", "1.0.0", "base"));
        ops.install(source("example.child", "1.0.0", "child", "example.base"));
        assertThrows(IllegalStateException.class, () -> ops.uninstall("example.base"));
        ops.uninstall("example.child");
        ops.uninstall("example.base");
    }
}
