package io.mcai.api;

/**
 * Optional host capability channel available to plugins through
 * {@code PluginContext.findService(PluginHostRpc.class)}. Calls are permission-gated on the host
 * side; arguments and results are JSON text so the API module stays dependency-free.
 */
public interface PluginHostRpc {
    /**
     * Calls a host capability such as {@code game.read_state} or {@code game.control_player}.
     *
     * @param method capability name
     * @param argsJson JSON object text with the call arguments (may be {@code "{}"})
     * @return JSON text result produced by the host
     * @throws PluginException when the call is unavailable or the transport fails
     */
    String call(String method, String argsJson);
}
