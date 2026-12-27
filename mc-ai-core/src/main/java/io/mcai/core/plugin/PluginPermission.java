package io.mcai.core.plugin;

/** Permissions a plugin must declare and the user must grant before the plugin may run. */
public enum PluginPermission {
    /** Read player / world / entity state. */
    READ_GAME_STATE(false),
    /** Write input and execute game actions. */
    CONTROL_PLAYER(true),
    /** Access files under the plugin's granted data directories. */
    ACCESS_FILES(true),
    /** Download resources or capability packs. */
    DOWNLOAD_RESOURCES(true),
    /** Modify mc-ai configuration. */
    MODIFY_CONFIG(true),
    /** Install or update other plugins. */
    INSTALL_PLUGINS(true),
    /** Execute system commands or processes. */
    EXECUTE_SYSTEM(true);

    private final boolean dangerous;

    PluginPermission(boolean dangerous) {
        this.dangerous = dangerous;
    }

    /** Dangerous permissions require an explicit user confirmation. */
    public boolean dangerous() {
        return dangerous;
    }
}
