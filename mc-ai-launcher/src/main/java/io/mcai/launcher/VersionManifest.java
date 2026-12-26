package io.mcai.launcher;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;

import java.util.ArrayList;
import java.util.List;

/** Mojang version manifest (version_manifest_v2.json). */
public record VersionManifest(Latest latest, List<Entry> versions) {
    public record Latest(String release, String snapshot) {
    }

    public record Entry(String id, String type, String url, String sha1, String releaseTime) {
    }

    public static VersionManifest parse(String json) {
        JsonObject root = Json.parseObject(json);
        JsonObject latest = root.getAsJsonObject("latest");
        Latest latestInfo = new Latest(string(latest, "release"), string(latest, "snapshot"));
        List<Entry> entries = new ArrayList<>();
        JsonArray versions = root.getAsJsonArray("versions");
        for (JsonElement element : versions) {
            JsonObject v = element.getAsJsonObject();
            entries.add(new Entry(string(v, "id"), string(v, "type"), string(v, "url"), string(v, "sha1"),
                    string(v, "releaseTime")));
        }
        return new VersionManifest(latestInfo, List.copyOf(entries));
    }

    public Entry find(String id) {
        for (Entry entry : versions) {
            if (entry.id().equals(id)) {
                return entry;
            }
        }
        return null;
    }

    private static String string(JsonObject object, String key) {
        JsonElement value = object.get(key);
        return value == null || value.isJsonNull() ? null : value.getAsString();
    }
}
