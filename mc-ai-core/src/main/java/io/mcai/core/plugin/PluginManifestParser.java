package io.mcai.core.plugin;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.google.gson.JsonParseException;
import com.google.gson.JsonParser;
import io.mcai.api.PluginDependency;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Set;

/** Parses a plugin.json manifest into a validated {@link PluginManifest}. */
public final class PluginManifestParser {
    private PluginManifestParser() {
    }

    public static PluginManifest parse(Path manifestFile) throws IOException {
        return parse(Files.readString(manifestFile, StandardCharsets.UTF_8));
    }

    public static PluginManifest parse(String json) {
        JsonObject object;
        try {
            JsonElement root = JsonParser.parseString(json);
            if (!root.isJsonObject()) {
                throw new IllegalArgumentException("plugin.json must be a JSON object");
            }
            object = root.getAsJsonObject();
        } catch (JsonParseException e) {
            throw new IllegalArgumentException("plugin.json is not valid JSON: " + e.getMessage(), e);
        }
        String id = requiredString(object, "id");
        String version = requiredString(object, "version");
        String apiVersion = requiredString(object, "apiVersion");
        String entrypoint = requiredString(object, "entrypoint");
        Set<PluginPermission> permissions = new LinkedHashSet<>();
        for (String name : stringArray(object, "permissions")) {
            try {
                permissions.add(PluginPermission.valueOf(name));
            } catch (IllegalArgumentException e) {
                throw new IllegalArgumentException("Unknown permission: " + name, e);
            }
        }
        Set<String> capabilities = new LinkedHashSet<>(stringArray(object, "capabilities"));
        List<PluginDependency> dependencies = dependencies(object, "dependencies");
        List<PluginDependency> optionalDependencies = dependencies(object, "optionalDependencies");
        List<PluginFile> files = new ArrayList<>();
        JsonArray fileArray = optionalArray(object, "files");
        if (fileArray != null) {
            for (JsonElement element : fileArray) {
                if (!element.isJsonObject()) {
                    throw new IllegalArgumentException("files entries must be objects");
                }
                JsonObject file = element.getAsJsonObject();
                files.add(new PluginFile(requiredString(file, "path"), requiredString(file, "sha256")));
            }
        }
        return new PluginManifest(id, version, apiVersion, entrypoint, permissions, capabilities,
                dependencies, optionalDependencies, files);
    }

    private static String requiredString(JsonObject object, String key) {
        JsonElement element = object.get(key);
        if (element == null || !element.isJsonPrimitive() || !element.getAsJsonPrimitive().isString()) {
            throw new IllegalArgumentException("plugin.json field '" + key + "' must be a string");
        }
        String value = element.getAsString();
        if (value.isBlank()) {
            throw new IllegalArgumentException("plugin.json field '" + key + "' must not be blank");
        }
        return value;
    }

    private static List<String> stringArray(JsonObject object, String key) {
        JsonArray array = optionalArray(object, key);
        List<String> values = new ArrayList<>();
        if (array == null) {
            return values;
        }
        for (JsonElement element : array) {
            if (!element.isJsonPrimitive() || !element.getAsJsonPrimitive().isString()) {
                throw new IllegalArgumentException("plugin.json field '" + key + "' must contain strings");
            }
            values.add(element.getAsString());
        }
        return values;
    }

    private static List<PluginDependency> dependencies(JsonObject object, String key) {
        JsonArray array = optionalArray(object, key);
        List<PluginDependency> values = new ArrayList<>();
        if (array == null) {
            return values;
        }
        for (JsonElement element : array) {
            if (element.isJsonPrimitive() && element.getAsJsonPrimitive().isString()) {
                values.add(new PluginDependency(element.getAsString()));
            } else if (element.isJsonObject()) {
                values.add(new PluginDependency(requiredString(element.getAsJsonObject(), "id")));
            } else {
                throw new IllegalArgumentException("plugin.json field '" + key + "' must contain ids");
            }
        }
        return values;
    }

    private static JsonArray optionalArray(JsonObject object, String key) {
        JsonElement element = object.get(key);
        if (element == null || element.isJsonNull()) {
            return null;
        }
        if (!element.isJsonArray()) {
            throw new IllegalArgumentException("plugin.json field '" + key + "' must be an array");
        }
        return element.getAsJsonArray();
    }
}
