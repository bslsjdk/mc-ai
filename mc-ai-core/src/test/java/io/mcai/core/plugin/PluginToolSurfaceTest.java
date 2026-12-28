package io.mcai.core.plugin;

import io.mcai.api.PluginException;
import io.mcai.core.PluginManager;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;
import java.util.Map;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

class PluginToolSurfaceTest {
    @TempDir
    Path temp;

    private Path source(String id, String version, String... permissions) throws IOException {
        Path dir = temp.resolve("src-" + id + "-" + version);
        Files.createDirectories(dir);
        byte[] jar = "fixture".getBytes(StandardCharsets.UTF_8);
        Files.write(dir.resolve("plugin.jar"), jar);
        StringBuilder perms = new StringBuilder();
        for (int i = 0; i < permissions.length; i++) {
            if (i > 0) perms.append(',');
            perms.append('"').append(permissions[i]).append('"');
        }
        Files.writeString(dir.resolve("plugin.json"), "{\"id\":\"" + id + "\",\"version\":\"" + version
                + "\",\"apiVersion\":\"1.0\",\"entrypoint\":\"io.example.Missing\","
                + "\"permissions\":[" + perms + "],\"capabilities\":[\"visual\"],"
                + "\"files\":[{\"path\":\"plugin.jar\",\"sha256\":\""
                + PluginStore.sha256Public(jar) + "\"}]}");
        return dir;
    }

    @Test
    void capabilitiesVerifyGrantsAndErrors() throws IOException {
        PluginStore store = new PluginStore(temp.resolve("plugins"));
        PluginHost host = new PluginHost(store, new PluginManager());
        PluginOperations ops = new PluginOperations(store, host);
        PluginToolSurface surface = new PluginToolSurface(ops, new PluginManager());

        Map<String, Object> capabilities = surface.getCapabilities();
        assertEquals("1.0", capabilities.get("apiVersion"));
        assertTrue(((List<?>) capabilities.get("tools")).contains("plugin.get_capabilities"));
        assertTrue(((List<?>) capabilities.get("permissions")).contains("CONTROL_PLAYER"));

        Path src = source("example.visual", "1.0.0", "READ_GAME_STATE", "CONTROL_PLAYER");
        Map<String, Object> verified = surface.verify(src);
        assertEquals("example.visual", verified.get("id"));
        assertEquals(List.of("CONTROL_PLAYER"), verified.get("dangerousPermissions"));
        assertTrue(((List<?>) verified.get("missingDependencies")).isEmpty());

        Files.writeString(src.resolve("plugin.jar"), "tampered");
        assertThrows(IllegalStateException.class, () -> surface.verify(src));
        Files.write(src.resolve("plugin.jar"), "fixture".getBytes(StandardCharsets.UTF_8));

        Map<String, Object> installed = ops.install(src);
        String hash = String.valueOf(installed.get("contentHash"));
        Map<String, Object> pending = surface.requestGrant("example.visual");
        assertEquals("PENDING", pending.get("status"));
        assertFalse(store.grants().isGranted(store.find("example.visual").orElseThrow().manifest(), hash));
        assertThrows(PluginException.class, () -> surface.confirmGrant("example.visual", "bad-hash"));
        assertFalse(store.grants().isGranted(store.find("example.visual").orElseThrow().manifest(), hash));
        assertEquals(1, surface.getGrantRequests().size());
        String requestId = String.valueOf(pending.get("requestId"));
        Map<String, Object> confirmed = surface.approveGrant(requestId);
        assertEquals("APPROVED", confirmed.get("status"));
        assertTrue(store.grants().isGranted(store.find("example.visual").orElseThrow().manifest(), hash));
        assertTrue(surface.getGrantRequests().isEmpty());
        assertEquals(1, surface.getGrants().size());
        assertTrue((Boolean) surface.getGrants().get(0).get("granted"));

        // Enabling a fixture whose entrypoint is missing records an error in the bounded log.
        store.enable("example.visual");
        assertThrows(PluginException.class, () -> ops.enable("example.visual"));
        List<Map<String, Object>> errors = surface.getErrors("example.visual", 10);
        assertFalse(errors.isEmpty());
        assertEquals("example.visual", errors.get(0).get("pluginId"));
        assertTrue(String.valueOf(errors.get(0).get("message")).contains("io.example.Missing"));
        assertTrue(surface.getErrors("other.plugin", 10).isEmpty());
        host.close();
    }

    @Test
    void logIsBoundedAndOrderedNewestFirst() {
        PluginLog log = new PluginLog();
        for (int i = 0; i < 300; i++) {
            log.record("p.a", "INFO", "message-" + i);
        }
        log.record("p.b", "ERROR", "boom");
        List<Map<String, Object>> all = log.query(null, 300);
        assertEquals(256, all.size());
        assertEquals("boom", all.get(0).get("message"));
        assertEquals(1, log.query("p.b", 10).size());
        log.clear("p.b");
        assertTrue(log.query("p.b", 10).isEmpty());
    }
}
