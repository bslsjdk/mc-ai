package io.mcai.bridge.protocol.unified;

import com.google.gson.JsonArray;
import com.google.gson.JsonObject;

import java.util.ArrayList;
import java.util.List;

/** One capability declaration in a capabilities_snapshot. */
public record CapabilityInfo(String id, String availability, String detail, List<String> degradations,
                             ApiError error) {
    public CapabilityInfo {
        if (id == null || id.isBlank()) throw new IllegalArgumentException("capability id required");
        if (availability == null || availability.isBlank()) throw new IllegalArgumentException("availability required");
        if (detail == null) detail = "";
        degradations = degradations == null ? List.of() : List.copyOf(degradations);
        if ("AVAILABLE".equals(availability) && error != null) {
            throw new IllegalArgumentException("AVAILABLE capability must not carry an error");
        }
        if (!"AVAILABLE".equals(availability) && error == null) {
            throw new IllegalArgumentException("unavailable capability requires an error/reason");
        }
    }

    public JsonObject toJson() {
        JsonObject object = new JsonObject();
        object.addProperty("id", id);
        object.addProperty("availability", availability);
        object.addProperty("detail", detail);
        JsonArray array = new JsonArray();
        for (String degradation : degradations) array.add(degradation);
        object.add("degradations", array);
        if (error != null) object.add("error", error.toJson());
        return object;
    }

    public static CapabilityInfo from(JsonObject object) {
        List<String> degradations = new ArrayList<>();
        if (object.has("degradations")) {
            for (var element : object.getAsJsonArray("degradations")) degradations.add(element.getAsString());
        }
        return new CapabilityInfo(object.get("id").getAsString(), object.get("availability").getAsString(),
                object.has("detail") ? object.get("detail").getAsString() : "", degradations,
                object.has("error") && object.get("error").isJsonObject()
                        ? ApiError.from(object.getAsJsonObject("error")) : null);
    }
}
