package io.mcai.core.plugin;

import java.io.IOException;
import java.time.Instant;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/**
 * User-facing permission grant confirmation flow. An external agent may only create a pending
 * request via {@link #request(PluginStore.InstalledPlugin)}; the UI layer must explicitly
 * {@link #approve(PluginStore, String)} or {@link #deny(String)} it. Requests expire and the
 * pending table is bounded so abandoned prompts cannot pile up.
 */
public final class PluginGrantRequests {
    public static final int MAX_PENDING = 64;
    public static final long DEFAULT_TTL_MILLIS = 10 * 60_000L;

    private record Request(String id, String pluginId, String version, String contentHash,
                           java.util.List<String> permissions, java.util.List<String> dangerousPermissions,
                           String status, long createdAt, long expiresAt) {
        Map<String, Object> view() {
            Map<String, Object> map = new LinkedHashMap<>();
            map.put("requestId", id);
            map.put("pluginId", pluginId);
            map.put("version", version);
            map.put("contentHash", contentHash);
            map.put("permissions", permissions);
            map.put("dangerousPermissions", dangerousPermissions);
            map.put("status", status);
            map.put("createdAt", Instant.ofEpochMilli(createdAt).toString());
            map.put("expiresAt", Instant.ofEpochMilli(expiresAt).toString());
            return map;
        }
    }

    private final long ttlMillis;
    private final Map<String, Request> requests = new LinkedHashMap<>();
    private long sequence;

    public PluginGrantRequests() {
        this(DEFAULT_TTL_MILLIS);
    }

    /** TTL override for tests. */
    public PluginGrantRequests(long ttlMillis) {
        this.ttlMillis = ttlMillis;
    }

    public synchronized Map<String, Object> request(PluginStore.InstalledPlugin installed) {
        purgeExpired();
        String pluginId = installed.id();
        for (Request existing : requests.values()) {
            if (existing.pluginId().equals(pluginId) && existing.status().equals("PENDING")) {
                return existing.view();
            }
        }
        if (countPending() >= MAX_PENDING) {
            evictOldestFinished();
        }
        long now = System.currentTimeMillis();
        Request request = new Request("g" + (++sequence), pluginId, installed.version(), installed.contentHash(),
                installed.manifest().permissions().stream().map(Enum::name).toList(),
                installed.manifest().permissions().stream().filter(PluginPermission::dangerous).map(Enum::name).toList(),
                "PENDING", now, now + ttlMillis);
        requests.put(request.id(), request);
        return request.view();
    }

    /** Marks a pending request approved and writes the grant only if the installed hash still matches. */
    public synchronized Map<String, Object> approve(PluginStore store, String requestId) throws IOException {
        Request request = requirePending(requestId);
        PluginStore.InstalledPlugin installed = store.find(request.pluginId())
                .orElseThrow(() -> new IllegalStateException("Plugin '" + request.pluginId() + "' is no longer installed"));
        if (!installed.contentHash().equals(request.contentHash())) {
            requests.put(requestId, withStatus(request, "STALE"));
            throw new IllegalStateException("Plugin content changed since the grant request; please request again");
        }
        store.grants().grant(installed.manifest(), installed.contentHash());
        Request approved = withStatus(request, "APPROVED");
        requests.put(requestId, approved);
        return approved.view();
    }

    public synchronized Map<String, Object> deny(String requestId) {
        Request request = requirePending(requestId);
        Request denied = withStatus(request, "DENIED");
        requests.put(requestId, denied);
        return denied.view();
    }

    public synchronized List<Map<String, Object>> pending() {
        purgeExpired();
        List<Map<String, Object>> result = new ArrayList<>();
        for (Request request : requests.values()) {
            if (request.status().equals("PENDING")) {
                result.add(request.view());
            }
        }
        return result;
    }

    public synchronized List<Map<String, Object>> all() {
        purgeExpired();
        List<Map<String, Object>> result = new ArrayList<>();
        for (Request request : requests.values()) {
            result.add(request.view());
        }
        return result;
    }

    private Request requirePending(String requestId) {
        purgeExpired();
        Request request = requests.get(requestId);
        if (request == null) {
            throw new IllegalArgumentException("Unknown grant request: " + requestId);
        }
        if (!request.status().equals("PENDING")) {
            throw new IllegalStateException("Grant request " + requestId + " is already " + request.status());
        }
        return request;
    }

    private void purgeExpired() {
        long now = System.currentTimeMillis();
        for (Map.Entry<String, Request> entry : requests.entrySet()) {
            Request request = entry.getValue();
            if (request.status().equals("PENDING") && request.expiresAt() <= now) {
                entry.setValue(withStatus(request, "EXPIRED"));
            }
        }
    }

    private int countPending() {
        int count = 0;
        for (Request request : requests.values()) {
            if (request.status().equals("PENDING")) {
                count++;
            }
        }
        return count;
    }

    private void evictOldestFinished() {
        String oldest = null;
        for (Map.Entry<String, Request> entry : requests.entrySet()) {
            if (!entry.getValue().status().equals("PENDING")) {
                oldest = entry.getKey();
                break;
            }
        }
        if (oldest != null) {
            requests.remove(oldest);
        }
    }

    private static Request withStatus(Request request, String status) {
        return new Request(request.id(), request.pluginId(), request.version(), request.contentHash(),
                request.permissions(), request.dangerousPermissions(), status, request.createdAt(), request.expiresAt());
    }
}
