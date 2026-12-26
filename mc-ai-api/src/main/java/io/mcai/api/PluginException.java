package io.mcai.api;

/** Validation, dependency or lifecycle failure reported by the plugin kernel. */
public class PluginException extends RuntimeException {
    private static final long serialVersionUID = 1L;
    private final String pluginId;

    public PluginException(String message) {
        this(null, message, null);
    }

    public PluginException(String message, Throwable cause) {
        this(null, message, cause);
    }

    public PluginException(String pluginId, String message, Throwable cause) {
        super(message, cause);
        this.pluginId = pluginId;
    }

    /** Plugin id associated with the failure, or null for a global validation error. */
    public String pluginId() {
        return pluginId;
    }
}
