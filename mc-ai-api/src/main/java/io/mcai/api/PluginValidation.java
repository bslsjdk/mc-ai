package io.mcai.api;

import java.util.regex.Pattern;

/** Shared validation rules for plugin identifiers and versions. */
final class PluginValidation {
    private static final Pattern PLUGIN_ID =
            Pattern.compile("^[a-z][a-z0-9]*(?:[._-][a-z0-9]+)*$");
    private static final Pattern PLUGIN_VERSION =
            Pattern.compile("^\\d+\\.\\d+\\.\\d+(?:[-+][0-9A-Za-z.-]+)?$");
    private static final int MAX_PLUGIN_ID_LENGTH = 64;

    private PluginValidation() {
    }

    static String requirePluginId(String id, String field) {
        if (id == null) {
            throw new IllegalArgumentException(field + " must not be null");
        }
        if (id.isEmpty() || id.length() > MAX_PLUGIN_ID_LENGTH) {
            throw new IllegalArgumentException(field + " must be 1.." + MAX_PLUGIN_ID_LENGTH + " characters");
        }
        if (!PLUGIN_ID.matcher(id).matches()) {
            throw new IllegalArgumentException(field + " has invalid format: '" + id + "'");
        }
        return id;
    }

    static String requireVersion(String version) {
        if (version == null) {
            throw new IllegalArgumentException("version must not be null");
        }
        if (!PLUGIN_VERSION.matcher(version).matches()) {
            throw new IllegalArgumentException("Invalid plugin version '" + version + "', expected MAJOR.MINOR.PATCH");
        }
        return version;
    }
}
