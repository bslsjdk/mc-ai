package io.mcai.bridge.protocol;

import com.google.gson.JsonObject;
import com.google.gson.JsonParser;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;

/** Loopback endpoint written by the agent: port, one-time token and pid. */
public record BridgeEndpoint(int port, String token, long pid, String protocolVersion) {
    public static void write(Path file, BridgeEndpoint endpoint) throws IOException {
        JsonObject object = new JsonObject();
        object.addProperty("port", endpoint.port());
        object.addProperty("token", endpoint.token());
        object.addProperty("pid", endpoint.pid());
        object.addProperty("protocolVersion", endpoint.protocolVersion());
        if (file.toAbsolutePath().getParent() != null) {
            Files.createDirectories(file.toAbsolutePath().getParent());
        }
        Files.writeString(file, object.toString(), StandardCharsets.UTF_8);
    }

    public static BridgeEndpoint read(Path file) throws IOException {
        return parse(Files.readString(file, StandardCharsets.UTF_8));
    }

    public static BridgeEndpoint parse(String json) {
        JsonObject object = JsonParser.parseString(json).getAsJsonObject();
        return new BridgeEndpoint(object.get("port").getAsInt(), object.get("token").getAsString(),
                object.has("pid") ? object.get("pid").getAsLong() : -1,
                object.has("protocolVersion") ? object.get("protocolVersion").getAsString() : "");
    }
}
