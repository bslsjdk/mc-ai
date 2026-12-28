package io.mcai.core.plugin;

import org.junit.jupiter.api.Test;

import java.util.Map;
import java.util.Set;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

class PluginRpcBrokerTest {
    @Test
    void allowedCallUsesBackendAndDeniedCallsNeverReachIt() {
        PluginLog log = new PluginLog();
        int[] calls = {0};
        PluginRpcBroker broker = new PluginRpcBroker("example.rpc", Set.of(PluginPermission.READ_GAME_STATE), log,
                (pluginId, method, args) -> {
                    calls[0]++;
                    return Map.of("plugin", pluginId, "method", method, "key", String.valueOf(args.get("key")));
                });

        String allowed = broker.handle("game.read_state", "{\"key\":\"alpha\"}");
        assertTrue(allowed.contains("\"ok\":true"));
        assertTrue(allowed.contains("\"alpha\""));
        assertTrue(allowed.contains("game.read_state"));
        assertEquals(1, calls[0]);

        String denied = broker.handle("game.control_player", "{}");
        assertTrue(denied.contains("\"error\":\"DENIED\""));
        assertEquals(1, calls[0], "denied call must not reach the backend");

        String unknown = broker.handle("game.explode", "{}");
        assertTrue(unknown.contains("\"error\":\"DENIED\""));
        String invalid = broker.handle("game.read_state", "not-json");
        assertTrue(invalid.contains("\"error\":\"INVALID_ARGS\""));
        assertFalse(log.query("example.rpc", 10).isEmpty());
    }

    @Test
    void unavailableBackendReturnsStructuredError() {
        PluginRpcBroker broker = new PluginRpcBroker("example.rpc", Set.of(PluginPermission.READ_GAME_STATE),
                new PluginLog(), null);
        String result = broker.handle("game.read_state", "{}");
        assertTrue(result.contains("\"error\":\"UNAVAILABLE\""));
    }
}
