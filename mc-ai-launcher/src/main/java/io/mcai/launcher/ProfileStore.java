package io.mcai.launcher;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;

/** Persistent launcher configuration: game profiles and saved server addresses. */
public final class ProfileStore {
    public record Profile(String name, String version, Path gameDir, Path javaPath, int memoryMb,
                          List<String> jvmArgs, String server) {
    }

    public record Server(String name, String host, int port) {
    }

    private final Path file;

    public ProfileStore(Path root) {
        this.file = root.toAbsolutePath().normalize().resolve("mc-ai-config.json");
    }

    public Path file() {
        return file;
    }

    public synchronized void saveProfile(Profile profile) throws IOException {
        JsonObject root = load();
        JsonObject profiles = root.has("profiles") ? root.getAsJsonObject("profiles") : new JsonObject();
        JsonObject object = new JsonObject();
        object.addProperty("version", profile.version());
        object.addProperty("gameDir", profile.gameDir().toString());
        if (profile.javaPath() != null) {
            object.addProperty("javaPath", profile.javaPath().toString());
        }
        object.addProperty("memoryMb", profile.memoryMb());
        JsonArray args = new JsonArray();
        for (String arg : profile.jvmArgs()) {
            args.add(arg);
        }
        object.add("jvmArgs", args);
        if (profile.server() != null) {
            object.addProperty("server", profile.server());
        }
        profiles.add(profile.name(), object);
        root.add("profiles", profiles);
        write(root);
    }

    public synchronized List<Profile> profiles() throws IOException {
        JsonObject root = load();
        List<Profile> result = new ArrayList<>();
        if (!root.has("profiles")) {
            return result;
        }
        for (var entry : root.getAsJsonObject("profiles").entrySet()) {
            JsonObject object = entry.getValue().getAsJsonObject();
            List<String> args = new ArrayList<>();
            if (object.has("jvmArgs")) {
                for (JsonElement arg : object.getAsJsonArray("jvmArgs")) {
                    args.add(arg.getAsString());
                }
            }
            result.add(new Profile(entry.getKey(), string(object, "version"),
                    Path.of(string(object, "gameDir")),
                    object.has("javaPath") ? Path.of(string(object, "javaPath")) : null,
                    object.has("memoryMb") ? object.get("memoryMb").getAsInt() : 512,
                    List.copyOf(args), string(object, "server")));
        }
        result.sort((a, b) -> a.name().compareTo(b.name()));
        return result;
    }

    public synchronized void addServer(String name, String host, int port) throws IOException {
        JsonObject root = load();
        JsonArray servers = root.has("servers") ? root.getAsJsonArray("servers") : new JsonArray();
        JsonObject server = new JsonObject();
        server.addProperty("name", name);
        server.addProperty("host", host);
        server.addProperty("port", port);
        servers.add(server);
        root.add("servers", servers);
        write(root);
    }

    public synchronized List<Server> servers() throws IOException {
        JsonObject root = load();
        List<Server> result = new ArrayList<>();
        if (!root.has("servers")) {
            return result;
        }
        for (JsonElement element : root.getAsJsonArray("servers")) {
            JsonObject server = element.getAsJsonObject();
            result.add(new Server(string(server, "name"), string(server, "host"),
                    server.has("port") ? server.get("port").getAsInt() : 25565));
        }
        return result;
    }

    private JsonObject load() throws IOException {
        if (!Files.isRegularFile(file)) {
            return new JsonObject();
        }
        return Json.parseObject(Files.readString(file, StandardCharsets.UTF_8));
    }

    private void write(JsonObject root) throws IOException {
        Files.createDirectories(file.getParent());
        Files.writeString(file, Json.pretty(root), StandardCharsets.UTF_8);
    }

    private static String string(JsonObject object, String key) {
        return object.has(key) && !object.get(key).isJsonNull() ? object.get(key).getAsString() : null;
    }
}
