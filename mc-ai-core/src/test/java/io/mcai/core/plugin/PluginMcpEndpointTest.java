package io.mcai.core.plugin;

import io.mcai.core.PluginManager;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

import java.net.URI;
import java.net.http.HttpClient;
import java.net.http.HttpRequest;
import java.net.http.HttpResponse;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;
import java.util.Map;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

class PluginMcpEndpointTest {
    @TempDir
    Path temp;

    private static String post(String url, String token, String body) throws Exception {
        HttpRequest request = HttpRequest.newBuilder(URI.create(url))
                .header("Authorization", "Bearer " + token)
                .header("Content-Type", "application/json")
                .POST(HttpRequest.BodyPublishers.ofString(body, StandardCharsets.UTF_8))
                .build();
        return HttpClient.newHttpClient().send(request, HttpResponse.BodyHandlers.ofString()).body();
    }

    @Test
    void jsonRpcToolsAndResourcesOverLoopback() throws Exception {
        PluginStore store = new PluginStore(temp.resolve("plugins"));
        PluginToolSurface surface = new PluginToolSurface(new PluginOperations(store, new PluginHost(store, new PluginManager())),
                new PluginManager());
        Path endpointFile = temp.resolve("mcp.json");
        try (PluginMcpEndpoint endpoint = PluginMcpEndpoint.start(surface, endpointFile)) {
            String saved = Files.readString(endpointFile);
            assertTrue(saved.contains(endpoint.url()));
            String token = endpoint.token();
            assertEquals(endpoint.url(), temp.resolve("mcp.json").getParent() == null ? endpoint.url() : endpoint.url());

            // Unauthorized request is refused.
            HttpRequest denied = HttpRequest.newBuilder(URI.create(endpoint.url()))
                    .POST(HttpRequest.BodyPublishers.ofString("{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}"))
                    .build();
            assertEquals(401, HttpClient.newHttpClient().send(denied, HttpResponse.BodyHandlers.ofString()).statusCode());

            String init = post(endpoint.url(), token,
                    "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{}}");
            assertTrue(init.contains("2025-03-26"));
            assertTrue(init.contains("mc-ai-plugin-host"));

            String list = post(endpoint.url(), token,
                    "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/list\",\"params\":{}}");
            for (String tool : PluginToolSurface.toolNames()) {
                assertTrue(list.contains(tool), "missing tool " + tool);
            }

            String capabilities = post(endpoint.url(), token,
                    "{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"tools/call\","
                            + "\"params\":{\"name\":\"plugin.get_capabilities\",\"arguments\":{}}}");
            assertTrue(capabilities.contains("CONTROL_PLAYER"));
            assertFalse(capabilities.contains("__mcpError"));

            String resources = post(endpoint.url(), token,
                    "{\"jsonrpc\":\"2.0\",\"id\":4,\"method\":\"resources/read\","
                            + "\"params\":{\"uri\":\"mcai://plugins/capabilities\"}}");
            assertTrue(resources.contains("mcai://plugins/capabilities"));

            String unknown = post(endpoint.url(), token,
                    "{\"jsonrpc\":\"2.0\",\"id\":5,\"method\":\"does.not.exist\",\"params\":{}}");
            assertTrue(unknown.contains("-32601"));

            String badTool = post(endpoint.url(), token,
                    "{\"jsonrpc\":\"2.0\",\"id\":6,\"method\":\"tools/call\","
                            + "\"params\":{\"name\":\"plugin.enable\",\"arguments\":{}}}");
            assertTrue(badTool.contains("\"isError\":true"));
            assertTrue(badTool.contains("pluginId is required"));
        }
    }
}
