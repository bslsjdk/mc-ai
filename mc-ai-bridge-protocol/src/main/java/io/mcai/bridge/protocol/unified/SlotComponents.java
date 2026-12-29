package io.mcai.bridge.protocol.unified;

import com.google.gson.JsonElement;
import com.google.gson.JsonObject;

import java.util.LinkedHashMap;
import java.util.Map;

/** Optional additive item components on inventory/container snapshot slot entries. */
public record SlotComponents(Map<String, Integer> enchantments, Integer damage, Integer maxDamage,
                             String customName) {
    public SlotComponents {
        enchantments = enchantments == null ? Map.of() : Map.copyOf(enchantments);
        customName = customName == null ? "" : customName;
        if (damage != null && damage < 0) throw new IllegalArgumentException("damage must be >= 0");
        if (maxDamage != null && maxDamage < 0) throw new IllegalArgumentException("maxDamage must be >= 0");
    }

    /** Reads the optional {@code components} object of one snapshot slot entry; null when absent. */
    public static SlotComponents fromSlot(JsonObject slot) {
        if (slot == null || !slot.has("components") || !slot.get("components").isJsonObject()) return null;
        return from(slot.getAsJsonObject("components"));
    }

    public static SlotComponents from(JsonObject components) {
        if (components == null) return null;
        Map<String, Integer> enchantments = new LinkedHashMap<>();
        if (components.has("enchantments") && components.get("enchantments").isJsonObject()) {
            for (Map.Entry<String, JsonElement> entry
                    : components.getAsJsonObject("enchantments").entrySet()) {
                enchantments.put(entry.getKey(), entry.getValue().getAsInt());
            }
        }
        Integer damage = components.has("damage") ? components.get("damage").getAsInt() : null;
        Integer maxDamage = components.has("maxDamage") ? components.get("maxDamage").getAsInt() : null;
        String customName = components.has("customName") && !components.get("customName").isJsonNull()
                ? components.get("customName").getAsString() : null;
        return new SlotComponents(enchantments, damage, maxDamage, customName);
    }

    public JsonObject toJson() {
        JsonObject object = new JsonObject();
        JsonObject enchants = new JsonObject();
        enchantments.forEach(enchants::addProperty);
        object.add("enchantments", enchants);
        if (damage != null) object.addProperty("damage", damage);
        if (maxDamage != null) object.addProperty("maxDamage", maxDamage);
        if (!customName.isEmpty()) object.addProperty("customName", customName);
        return object;
    }
}
