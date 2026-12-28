package io.mcai.core.plugin;

import java.time.Instant;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Deque;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/**
 * Bounded per-plugin log buffer. Entries are captured from plugin lifecycle events and loader
 * failures so external agents can diagnose a plugin by id; credentials are never stored here.
 */
public final class PluginLog {
    private static final int MAX_ENTRIES = 256;

    private final Deque<Map<String, Object>> entries = new ArrayDeque<>();

    public synchronized void record(String pluginId, String level, String message) {
        if (pluginId == null || pluginId.isBlank() || level == null || message == null) {
            return;
        }
        Map<String, Object> entry = new LinkedHashMap<>();
        entry.put("pluginId", pluginId);
        entry.put("level", level);
        entry.put("message", message.length() > 1024 ? message.substring(0, 1024) : message);
        entry.put("at", Instant.now().toString());
        entries.addLast(entry);
        while (entries.size() > MAX_ENTRIES) {
            entries.removeFirst();
        }
    }

    public synchronized List<Map<String, Object>> query(String pluginId, int limit) {
        int count = Math.max(0, Math.min(MAX_ENTRIES, limit));
        List<Map<String, Object>> result = new ArrayList<>();
        List<Map<String, Object>> snapshot = new ArrayList<>(entries);
        for (int i = snapshot.size() - 1; i >= 0 && result.size() < count; i--) {
            Map<String, Object> entry = snapshot.get(i);
            if (pluginId == null || pluginId.isBlank() || pluginId.equals(entry.get("pluginId"))) {
                result.add(entry);
            }
        }
        return result;
    }

    public synchronized void clear(String pluginId) {
        if (pluginId == null || pluginId.isBlank()) {
            entries.clear();
            return;
        }
        entries.removeIf(entry -> pluginId.equals(entry.get("pluginId")));
    }
}
