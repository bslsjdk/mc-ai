package io.mcai.core.plugin;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.time.Instant;
import java.util.LinkedHashMap;
import java.util.LinkedHashSet;
import java.util.Map;
import java.util.Set;

/**
 * Persistent permission grants per plugin. A grant records the plugin id, version, content hash
 * and granted permissions; a changed version/hash/permission set no longer matches and the
 * plugin must be confirmed again.
 */
public final class PluginGrants {
    private final Path file;
    private final Map<String, Grant> grants = new LinkedHashMap<>();

    public record Grant(String pluginId, String version, String contentHash,
                        Set<PluginPermission> permissions, String grantedAt) {
        public Grant {
            permissions = Set.copyOf(permissions);
        }
    }

    public PluginGrants(Path file) {
        this.file = file;
        load();
    }

    public synchronized void grant(PluginManifest manifest, String contentHash) {
        grants.put(manifest.id(), new Grant(manifest.id(), manifest.version(), contentHash,
                manifest.permissions(), Instant.now().toString()));
        save();
    }

    /** True when a grant exists for the same id, version, content hash and covers every permission. */
    public synchronized boolean isGranted(PluginManifest manifest, String contentHash) {
        Grant grant = grants.get(manifest.id());
        return grant != null
                && grant.version().equals(manifest.version())
                && grant.contentHash().equals(contentHash)
                && grant.permissions().containsAll(manifest.permissions());
    }

    public synchronized void revoke(String pluginId) {
        if (grants.remove(pluginId) != null) {
            save();
        }
    }

    public synchronized Grant get(String pluginId) {
        return grants.get(pluginId);
    }

    private void load() {
        if (!Files.isRegularFile(file)) {
            return;
        }
        try {
            JsonElement root = JsonParser.parseString(Files.readString(file, StandardCharsets.UTF_8));
            if (!root.isJsonObject()) {
                return;
            }
            JsonArray array = root.getAsJsonObject().getAsJsonArray("grants");
            if (array == null) {
                return;
            }
            for (JsonElement element : array) {
                JsonObject object = element.getAsJsonObject();
                Set<PluginPermission> permissions = new LinkedHashSet<>();
                for (JsonElement permission : object.getAsJsonArray("permissions")) {
                    permissions.add(PluginPermission.valueOf(permission.getAsString()));
                }
                Grant grant = new Grant(object.get("pluginId").getAsString(), object.get("version").getAsString(),
                        object.get("contentHash").getAsString(), permissions, object.get("grantedAt").getAsString());
                grants.put(grant.pluginId(), grant);
            }
        } catch (IOException | RuntimeException e) {
            grants.clear();
        }
    }

    private void save() {
        JsonObject root = new JsonObject();
        JsonArray array = new JsonArray();
        for (Grant grant : grants.values()) {
            JsonObject object = new JsonObject();
            object.addProperty("pluginId", grant.pluginId());
            object.addProperty("version", grant.version());
            object.addProperty("contentHash", grant.contentHash());
            JsonArray permissions = new JsonArray();
            for (PluginPermission permission : grant.permissions()) {
                permissions.add(permission.name());
            }
            object.add("permissions", permissions);
            object.addProperty("grantedAt", grant.grantedAt());
            array.add(object);
        }
        root.add("grants", array);
        try {
            Files.createDirectories(file.getParent());
            Files.writeString(file, root.toString(), StandardCharsets.UTF_8);
        } catch (IOException e) {
            throw new IllegalStateException("Failed to persist plugin grants: " + e.getMessage(), e);
        }
    }
}
