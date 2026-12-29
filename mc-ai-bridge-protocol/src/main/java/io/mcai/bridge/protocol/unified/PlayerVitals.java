package io.mcai.bridge.protocol.unified;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;

import java.util.ArrayList;
import java.util.List;

/** Optional additive survival fields on player_state (absent means unknown, never zero). */
public record PlayerVitals(float health, float maxHealth, int foodLevel, float saturation,
                           int airSupply, int maxAirSupply, List<StatusEffect> effects) {
    public PlayerVitals {
        effects = effects == null ? List.of() : List.copyOf(effects);
    }

    public record StatusEffect(String effect, int amplifier, int duration) {
        public StatusEffect {
            effect = effect == null ? "" : effect;
        }
    }

    public static PlayerVitals from(JsonObject state) {
        if (state == null || !state.has("health")) return null;
        List<StatusEffect> effects = new ArrayList<>();
        if (state.has("effects") && state.get("effects").isJsonArray()) {
            for (JsonElement element : state.getAsJsonArray("effects")) {
                if (!element.isJsonObject()) continue;
                JsonObject effect = element.getAsJsonObject();
                String effectId = effect.has("effect") ? effect.get("effect").getAsString()
                        : (effect.has("id") ? effect.get("id").getAsString() : "");
                effects.add(new StatusEffect(effectId,
                        effect.has("amplifier") ? effect.get("amplifier").getAsInt() : 0,
                        effect.has("duration") ? effect.get("duration").getAsInt() : 0));
            }
        }
        return new PlayerVitals(state.get("health").getAsFloat(),
                state.has("maxHealth") ? state.get("maxHealth").getAsFloat() : 20.0f,
                state.has("foodLevel") ? state.get("foodLevel").getAsInt() : 0,
                state.has("saturation") ? state.get("saturation").getAsFloat() : 0.0f,
                state.has("airSupply") ? state.get("airSupply").getAsInt() : 300,
                state.has("maxAirSupply") ? state.get("maxAirSupply").getAsInt() : 300,
                effects);
    }

    public JsonObject toJson() {
        JsonObject object = new JsonObject();
        object.addProperty("health", health);
        object.addProperty("maxHealth", maxHealth);
        object.addProperty("foodLevel", foodLevel);
        object.addProperty("saturation", saturation);
        object.addProperty("airSupply", airSupply);
        object.addProperty("maxAirSupply", maxAirSupply);
        JsonArray array = new JsonArray();
        for (StatusEffect effect : effects) {
            JsonObject entry = new JsonObject();
            entry.addProperty("effect", effect.effect());
            entry.addProperty("amplifier", effect.amplifier());
            entry.addProperty("duration", effect.duration());
            array.add(entry);
        }
        object.add("effects", array);
        return object;
    }
}
