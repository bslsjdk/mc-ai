package io.mcai.core.plugin;

import java.util.LinkedHashMap;
import java.util.Map;
import java.util.Set;

/**
 * Host-side permission gate for calls an isolated plugin makes through {@link
 * io.mcai.api.PluginHostRpc}. Every capability maps to a required permission; calls without a
 * matching permission grant or with an unknown capability are denied and logged. The actual game
 * or runtime data comes from an injected {@link Backend}, never from the transport.
 */
public final class PluginRpcBroker {
    /** Host data/control source; returns a JSON-serializable value. */
    public interface Backend {
        Object call(String pluginId, String method, Map<String, Object> args) throws Exception;
    }

    /** Capability -> required permission. */
    public static final Map<String, PluginPermission> CAPABILITIES = Map.of(
            "game.read_state", PluginPermission.READ_GAME_STATE,
            "game.control_player", PluginPermission.CONTROL_PLAYER,
            "files.read", PluginPermission.ACCESS_FILES,
            "config.modify", PluginPermission.MODIFY_CONFIG,
            "system.execute", PluginPermission.EXECUTE_SYSTEM);

    private final String pluginId;
    private final Set<PluginPermission> granted;
    private final PluginLog log;
    private final Backend backend;

    public PluginRpcBroker(String pluginId, Set<PluginPermission> granted, PluginLog log, Backend backend) {
        this.pluginId = pluginId;
        this.granted = Set.copyOf(granted);
        this.log = log;
        this.backend = backend;
    }

    public String pluginId() {
        return pluginId;
    }

    /** Handles one RPC line; always returns JSON text with {@code ok} and either value or error. */
    public String handle(String method, String argsJson) {
        Map<String, Object> args;
        try {
            Object parsed = Json.parse(argsJson == null || argsJson.isBlank() ? "{}" : argsJson);
            if (!(parsed instanceof Map<?, ?> map)) {
                return fail("INVALID_ARGS", "arguments must be a JSON object");
            }
            args = new LinkedHashMap<>();
            for (Map.Entry<?, ?> entry : map.entrySet()) {
                args.put(String.valueOf(entry.getKey()), entry.getValue());
            }
        } catch (IllegalArgumentException badArgs) {
            return fail("INVALID_ARGS", "arguments are not valid JSON");
        }
        PluginPermission required = CAPABILITIES.get(method);
        if (required == null) {
            log.record(pluginId, "ERROR", "RPC denied: unknown capability " + method);
            return fail("DENIED", "unknown capability: " + method);
        }
        if (!granted.contains(required)) {
            log.record(pluginId, "ERROR", "RPC denied: " + method + " requires " + required);
            return fail("DENIED", "permission not granted: " + required);
        }
        if (backend == null) {
            return fail("UNAVAILABLE", "no host backend is configured for " + method);
        }
        try {
            Object value = backend.call(pluginId, method, args);
            log.record(pluginId, "INFO", "RPC allowed: " + method);
            Map<String, Object> result = new LinkedHashMap<>();
            result.put("ok", true);
            result.put("value", value);
            return Json.write(result);
        } catch (Exception failure) {
            log.record(pluginId, "ERROR", "RPC failed: " + method + ": " + safeMessage(failure));
            return fail("FAILED", safeMessage(failure));
        }
    }

    private static String fail(String code, String message) {
        Map<String, Object> result = new LinkedHashMap<>();
        result.put("ok", false);
        result.put("error", code);
        result.put("message", message);
        return Json.write(result);
    }

    private static String safeMessage(Throwable failure) {
        return failure.getMessage() == null || failure.getMessage().isEmpty()
                ? failure.getClass().getSimpleName() : failure.getMessage();
    }
}
