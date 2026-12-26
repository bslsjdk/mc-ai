package io.mcai.launcher;

import com.google.gson.JsonElement;
import com.google.gson.JsonObject;

import java.util.LinkedHashMap;
import java.util.Map;

/** Mojang asset index: logical name to content-addressed object. */
public record AssetIndex(Map<String, AssetObject> objects) {
    public record AssetObject(String hash, long size) {
    }

    public static AssetIndex parse(String json) {
        JsonObject root = Json.parseObject(json);
        JsonObject objects = root.getAsJsonObject("objects");
        Map<String, AssetObject> result = new LinkedHashMap<>();
        for (Map.Entry<String, JsonElement> entry : objects.entrySet()) {
            JsonObject object = entry.getValue().getAsJsonObject();
            result.put(entry.getKey(), new AssetObject(object.get("hash").getAsString(),
                    object.has("size") ? object.get("size").getAsLong() : -1));
        }
        return new AssetIndex(Map.copyOf(result));
    }
}
