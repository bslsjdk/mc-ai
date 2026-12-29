package io.mcai.bridge.protocol.unified;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;

import java.util.ArrayList;
import java.util.List;

/** Optional enchanting-table menu option reported in container_snapshot.enchantOptions. */
public record EnchantOption(int slot, int levelCost, String enchantmentId, int level) {
    public EnchantOption {
        if (slot < 0 || levelCost < 0 || level < 0) throw new IllegalArgumentException("enchant option values must be >= 0");
        enchantmentId = enchantmentId == null ? "" : enchantmentId;
    }

    public JsonObject toJson() {
        JsonObject object = new JsonObject();
        object.addProperty("slot", slot);
        object.addProperty("levelCost", levelCost);
        object.addProperty("enchantmentId", enchantmentId);
        object.addProperty("level", level);
        return object;
    }

    public static EnchantOption from(JsonObject object) {
        return new EnchantOption(object.get("slot").getAsInt(), object.get("levelCost").getAsInt(),
                object.has("enchantmentId") ? object.get("enchantmentId").getAsString() : "",
                object.has("level") ? object.get("level").getAsInt() : 0);
    }

    /** Reads optional top-level enchantOptions from a container snapshot; empty when absent. */
    public static List<EnchantOption> listFrom(JsonObject containerSnapshot) {
        List<EnchantOption> options = new ArrayList<>();
        if (containerSnapshot == null || !containerSnapshot.has("enchantOptions")
                || !containerSnapshot.get("enchantOptions").isJsonArray()) {
            return options;
        }
        for (JsonElement element : containerSnapshot.getAsJsonArray("enchantOptions")) {
            if (element.isJsonObject()) options.add(from(element.getAsJsonObject()));
        }
        return List.copyOf(options);
    }
}
