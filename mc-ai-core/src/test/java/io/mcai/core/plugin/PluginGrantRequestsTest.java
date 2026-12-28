package io.mcai.core.plugin;

import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Map;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

class PluginGrantRequestsTest {
    @TempDir
    Path temp;

    private Path source(String id, String version, String content) throws Exception {
        Path dir = temp.resolve("src-" + id + "-" + version);
        Files.createDirectories(dir);
        byte[] jar = content.getBytes(StandardCharsets.UTF_8);
        Files.write(dir.resolve("plugin.jar"), jar);
        Files.writeString(dir.resolve("plugin.json"), "{\"id\":\"" + id + "\",\"version\":\"" + version + "\","
                + "\"apiVersion\":\"1.0\",\"entrypoint\":\"io.example.Missing\","
                + "\"permissions\":[\"READ_GAME_STATE\",\"CONTROL_PLAYER\"],"
                + "\"files\":[{\"path\":\"plugin.jar\",\"sha256\":\""
                + PluginStore.sha256Public(jar) + "\"}]}");
        return dir;
    }

    @Test
    void approveDenyAndExpiry() throws Exception {
        PluginStore store = new PluginStore(temp.resolve("plugins"));
        PluginStore.InstalledPlugin installed = store.install(source("example.grant", "1.0.0", "v1"));
        PluginGrantRequests requests = new PluginGrantRequests(50);

        Map<String, Object> pending = requests.request(installed);
        assertEquals("PENDING", pending.get("status"));
        assertEquals(1, requests.pending().size());
        // Same plugin while pending returns the same request id.
        assertEquals(pending.get("requestId"), requests.request(installed).get("requestId"));

        Map<String, Object> approved = requests.approve(store, String.valueOf(pending.get("requestId")));
        assertEquals("APPROVED", approved.get("status"));
        assertTrue(store.grants().isGranted(installed.manifest(), installed.contentHash()));
        assertTrue(requests.pending().isEmpty());
        assertThrows(IllegalStateException.class, () -> requests.approve(store, String.valueOf(pending.get("requestId"))));

        PluginGrantRequests shortTtl = new PluginGrantRequests(1);
        Map<String, Object> expiring = shortTtl.request(installed);
        Thread.sleep(20);
        assertTrue(shortTtl.pending().isEmpty());
        assertThrows(IllegalStateException.class, () -> shortTtl.approve(store, String.valueOf(expiring.get("requestId"))));
    }

    @Test
    void denyPreventsApprovalAndStaleHashRejected() throws Exception {
        PluginStore store = new PluginStore(temp.resolve("plugins"));
        PluginStore.InstalledPlugin installed = store.install(source("example.deny", "1.0.0", "v1"));
        PluginGrantRequests requests = new PluginGrantRequests();
        Map<String, Object> pending = requests.request(installed);
        String id = String.valueOf(pending.get("requestId"));
        Map<String, Object> denied = requests.deny(id);
        assertEquals("DENIED", denied.get("status"));
        assertThrows(IllegalStateException.class, () -> requests.approve(store, id));
        assertFalse(store.grants().isGranted(installed.manifest(), installed.contentHash()));

        Map<String, Object> second = requests.request(installed);
        store.update(source("example.deny", "1.0.1", "v2"));
        assertThrows(IllegalStateException.class, () -> requests.approve(store, String.valueOf(second.get("requestId"))));
        assertFalse(store.grants().isGranted(store.find("example.deny").orElseThrow().manifest(),
                store.find("example.deny").orElseThrow().contentHash()));
    }
}
