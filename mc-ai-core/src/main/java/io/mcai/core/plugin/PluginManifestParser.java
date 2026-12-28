package io.mcai.core.plugin;

import io.mcai.api.PluginDependency;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;

/** Parses a plugin.json manifest into a validated {@link PluginManifest}. */
public final class PluginManifestParser {
    private PluginManifestParser() {
    }

    public static PluginManifest parse(Path manifestFile) throws IOException {
        return parse(Files.readString(manifestFile, StandardCharsets.UTF_8));
    }

    public static PluginManifest parse(String json) {
        Map<String, Object> object = asObject(Json.parse(json), "plugin.json");
        String id = requiredString(object, "id");
        String version = requiredString(object, "version");
        String apiVersion = requiredString(object, "apiVersion");
        String entrypoint = requiredString(object, "entrypoint");
        Set<PluginPermission> permissions = new LinkedHashSet<>();
        for (Object value : optionalArray(object, "permissions")) {
            String name = asString(value, "permissions entry");
            try {
                permissions.add(PluginPermission.valueOf(name));
            } catch (IllegalArgumentException e) {
                throw new IllegalArgumentException("Unknown permission: " + name, e);
            }
        }
        Set<String> capabilities = new LinkedHashSet<>();
        for (Object value : optionalArray(object, "capabilities")) {
            capabilities.add(asString(value, "capabilities entry"));
        }
        List<PluginDependency> dependencies = dependencies(object, "dependencies");
        List<PluginDependency> optionalDependencies = dependencies(object, "optionalDependencies");
        List<PluginFile> files = new ArrayList<>();
        for (Object value : optionalArray(object, "files")) {
            Map<String, Object> file = asObject(value, "files entry");
            files.add(new PluginFile(requiredString(file, "path"), requiredString(file, "sha256")));
        }
        return new PluginManifest(id, version, apiVersion, entrypoint, permissions, capabilities,
                dependencies, optionalDependencies, files);
    }

    private static List<PluginDependency> dependencies(Map<String, Object> object, String key) {
        List<PluginDependency> values = new ArrayList<>();
        for (Object value : optionalArray(object, key)) {
            if (value instanceof String id) {
                values.add(new PluginDependency(id));
            } else if (value instanceof Map<?, ?>) {
                values.add(new PluginDependency(requiredString(asObject(value, key + " entry"), "id")));
            } else {
                throw new IllegalArgumentException("plugin.json field '" + key + "' must contain ids");
            }
        }
        return values;
    }

    private static String requiredString(Map<String, Object> object, String key) {
        Object value = object.get(key);
        if (!(value instanceof String text)) {
            throw new IllegalArgumentException("plugin.json field '" + key + "' must be a string");
        }
        if (text.isBlank()) {
            throw new IllegalArgumentException("plugin.json field '" + key + "' must not be blank");
        }
        return text;
    }

    private static List<Object> optionalArray(Map<String, Object> object, String key) {
        Object value = object.get(key);
        if (value == null) {
            return List.of();
        }
        if (!(value instanceof List<?> list)) {
            throw new IllegalArgumentException("plugin.json field '" + key + "' must be an array");
        }
        List<Object> copy = new ArrayList<>();
        for (Object entry : list) {
            copy.add(entry);
        }
        return copy;
    }

    private static Map<String, Object> asObject(Object value, String what) {
        if (!(value instanceof Map<?, ?> raw)) {
            throw new IllegalArgumentException(what + " must be a JSON object");
        }
        Map<String, Object> out = new java.util.LinkedHashMap<>();
        for (Map.Entry<?, ?> entry : raw.entrySet()) {
            out.put(String.valueOf(entry.getKey()), entry.getValue());
        }
        return out;
    }

    private static String asString(Object value, String what) {
        if (!(value instanceof String text)) {
            throw new IllegalArgumentException(what + " must be a string");
        }
        return text;
    }
}
