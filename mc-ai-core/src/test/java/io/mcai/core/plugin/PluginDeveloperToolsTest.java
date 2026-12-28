package io.mcai.core.plugin;

import io.mcai.api.PluginException;
import io.mcai.core.PluginManager;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;
import java.util.Map;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

class PluginDeveloperToolsTest {
    @TempDir
    Path temp;

    @Test
    @SuppressWarnings("unchecked")
    void createBuildTestInstallEnableDisableUninstall() throws Exception {
        PluginStore store = new PluginStore(temp.resolve("plugins"));
        PluginManager manager = new PluginManager();
        PluginHost host = new PluginHost(store, manager);
        PluginOperations operations = new PluginOperations(store, host);
        PluginToolSurface surface = new PluginToolSurface(operations, manager);

        Path project = temp.resolve("demo-plugin");
        Map<String, Object> created = surface.createProject(project, "example.demo", "1.0.0",
                "io.example.demo", "DemoPlugin", List.of("READ_GAME_STATE"));
        assertEquals("io.example.demo.DemoPlugin", created.get("entrypoint"));
        assertTrue(Files.exists(project.resolve("src/main/java/io/example/demo/DemoPlugin.java")));
        assertTrue(Files.exists(project.resolve("src/test/java/io/example/demo/DemoPluginTest.java")));

        // Before build, check reports hash mismatch and test/install refuse.
        Map<String, Object> beforeCheck = surface.check(project);
        assertEquals(false, beforeCheck.get("valid"));
        assertTrue(String.valueOf(beforeCheck.get("issues")).contains("missing file"));
        assertThrows(IllegalStateException.class, () -> surface.test(project));

        Map<String, Object> built = surface.build(project);
        String hash = String.valueOf(built.get("sha256"));
        assertEquals(64, hash.length());

        Map<String, Object> tested = surface.test(project);
        assertEquals(true, tested.get("passed"), "output: " + tested.get("output"));

        Map<String, Object> checked = surface.check(project);
        assertEquals(true, checked.get("valid"), "issues: " + checked.get("issues"));

        // Build is visible to the MCP tool surface too.
        PluginDeveloperTools tools = surface.developerTools();
        assertTrue(tools.check(project).get("valid").equals(true));

        Map<String, Object> installed = operations.install(project);
        assertEquals("example.demo", installed.get("id"));
        assertThrows(PluginException.class, () -> operations.enable("example.demo"), "grant required");
        Map<String, Object> pending = surface.requestGrant("example.demo");
        assertEquals("PENDING_USER_CONFIRMATION", pending.get("status"));
        surface.confirmGrant("example.demo", String.valueOf(installed.get("contentHash")));
        operations.enable("example.demo");
        assertTrue(host.isLoaded("example.demo"));
        assertEquals("STARTED", host.stateOf("example.demo"));
        // Generated plugin has no dependencies and no explicit start assertions; verify list state too.
        List<Map<String, Object>> listed = operations.list();
        assertEquals("STARTED", listed.get(0).get("state"));
        assertTrue((Boolean) listed.get(0).get("granted"));

        operations.disable("example.demo");
        assertFalse(host.isLoaded("example.demo"));
        assertTrue(store.find("example.demo").isPresent());
        operations.uninstall("example.demo");
        assertTrue(store.find("example.demo").isEmpty());
        host.close();
    }
}
