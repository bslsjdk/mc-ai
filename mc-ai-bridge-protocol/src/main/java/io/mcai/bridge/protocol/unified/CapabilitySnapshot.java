package io.mcai.bridge.protocol.unified;

import com.google.gson.JsonArray;
import com.google.gson.JsonObject;

import java.util.ArrayList;
import java.util.List;

/** Response to request_capabilities: version/adapter identity plus capability declarations. */
public record CapabilitySnapshot(String version, String adapterId, String loader, List<CapabilityInfo> capabilities) {
    public CapabilitySnapshot {
        if (version == null || version.isBlank()) throw new IllegalArgumentException("version required");
        if (adapterId == null || adapterId.isBlank()) throw new IllegalArgumentException("adapterId required");
        if (loader == null || loader.isBlank()) throw new IllegalArgumentException("loader required");
        capabilities = capabilities == null ? List.of() : List.copyOf(capabilities);
    }

    public JsonObject toJson() {
        JsonObject object = new JsonObject();
        object.addProperty("type", UnifiedOperations.MESSAGE_CAPABILITY_SNAPSHOT);
        object.addProperty("version", version);
        object.addProperty("adapterId", adapterId);
        object.addProperty("loader", loader);
        JsonArray array = new JsonArray();
        for (CapabilityInfo capability : capabilities) array.add(capability.toJson());
        object.add("capabilities", array);
        return object;
    }

    public static CapabilitySnapshot from(JsonObject object) {
        List<CapabilityInfo> capabilities = new ArrayList<>();
        if (object.has("capabilities")) {
            for (var element : object.getAsJsonArray("capabilities")) {
                capabilities.add(CapabilityInfo.from(element.getAsJsonObject()));
            }
        }
        return new CapabilitySnapshot(object.get("version").getAsString(), object.get("adapterId").getAsString(),
                object.get("loader").getAsString(), capabilities);
    }
}
