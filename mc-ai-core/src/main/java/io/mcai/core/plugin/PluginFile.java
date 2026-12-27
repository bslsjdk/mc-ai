package io.mcai.core.plugin;

import java.util.regex.Pattern;

/** One file shipped by a plugin, identified by its relative path and SHA-256 digest. */
public record PluginFile(String path, String sha256) {
    private static final Pattern SHA256 = Pattern.compile("^[0-9a-f]{64}$");

    public PluginFile {
        if (path == null || path.isBlank()) {
            throw new IllegalArgumentException("path must not be blank");
        }
        if (path.startsWith("/") || path.startsWith("\\") || path.contains("..") || path.contains("\\")) {
            throw new IllegalArgumentException("path must be a safe relative path: " + path);
        }
        if (sha256 == null || !SHA256.matcher(sha256).matches()) {
            throw new IllegalArgumentException("sha256 must be 64 lowercase hex characters");
        }
    }
}
