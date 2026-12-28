package io.mcai.bridge.protocol.unified;

import com.google.gson.JsonObject;

/** Optional additive player_state experience/food fields (absent means unknown, never zero). */
public record PlayerExperience(int experienceLevel, float experienceProgress, int totalExperience,
                               Integer foodLevel, Float saturation) {
    public PlayerExperience {
        if (experienceProgress < 0.0f || experienceProgress > 1.0f) {
            throw new IllegalArgumentException("experienceProgress must be 0..1");
        }
        if (experienceLevel < 0 || totalExperience < 0) {
            throw new IllegalArgumentException("experience values must be >= 0");
        }
    }

    public static PlayerExperience from(JsonObject state) {
        if (state == null || !state.has("experienceLevel") || !state.has("experienceProgress")
                || !state.has("totalExperience")) {
            return null;
        }
        JsonObject object = state;
        return new PlayerExperience(object.get("experienceLevel").getAsInt(),
                object.get("experienceProgress").getAsFloat(),
                object.get("totalExperience").getAsInt(),
                object.has("foodLevel") ? object.get("foodLevel").getAsInt() : null,
                object.has("saturation") ? object.get("saturation").getAsFloat() : null);
    }

    public JsonObject toJson() {
        JsonObject object = new JsonObject();
        object.addProperty("experienceLevel", experienceLevel);
        object.addProperty("experienceProgress", experienceProgress);
        object.addProperty("totalExperience", totalExperience);
        if (foodLevel != null) object.addProperty("foodLevel", foodLevel);
        if (saturation != null) object.addProperty("saturation", saturation);
        return object;
    }
}
