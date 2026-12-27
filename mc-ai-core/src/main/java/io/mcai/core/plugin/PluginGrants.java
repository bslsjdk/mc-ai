package io.mcai.core.plugin;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.time.Instant;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.LinkedHashSet;
import java.util.List;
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
            Object root = Json.parse(Files.readString(file, StandardCharsets.UTF_8));
            if (!(root instanceof Map<?, ?> rootMap)) {
                return;
            }
            Object grantsValue = rootMap.get("grants");
            if (!(grantsValue instanceof List<?> array)) {
                return;
            }
            for (Object element : array) {
                if (!(element instanceof Map<?, ?> raw)) {
                    continue;
                }
                String pluginId = String.valueOf(raw.get("pluginId"));
                String version = String.valueOf(raw.get("version"));
                String contentHash = String.valueOf(raw.get("contentHash"));
                String grantedAt = String.valueOf(raw.get("grantedAt"));
                Set<PluginPermission> permissions = new LinkedHashSet<>();
                if (raw.get("permissions") instanceof List<?> permissionList) {
                    for (Object permission : permissionList) {
                        permissions.add(PluginPermission.valueOf(String.valueOf(permission)));
                    }
                }
                grants.put(pluginId, new Grant(pluginId, version, contentHash, permissions, grantedAt));
            }
        } catch (IOException | RuntimeException e) {
            grants.clear();
        }
    }

    private void save() {
        List<Object> array = new ArrayList<>();
        for (Grant grant : grants.values()) {
            Map<String, Object> object = new LinkedHashMap<>();
            object.put("pluginId", grant.pluginId());
            object.put("version", grant.version());
            object.put("contentHash", grant.contentHash());
            List<Object> permissions = new ArrayList<>();
            for (PluginPermission permission : grant.permissions()) {
                permissions.add(permission.name());
            }
            object.put("permissions", permissions);
            object.put("grantedAt", grant.grantedAt());
            array.add(object);
        }
        Map<String, Object> root = new LinkedHashMap<>();
        root.put("grants", array);
        try {
            Files.createDirectories(file.getParent());
            Files.writeString(file, Json.write(root), StandardCharsets.UTF_8);
        } catch (IOException e) {
            throw new IllegalStateException("Failed to persist plugin grants: " + e.getMessage(), e);
        }
    }
}
