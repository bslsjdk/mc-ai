package io.mcai.launcher;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;

import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/** Parsed client version json (1.21.1 style arguments/libraries/downloads). */
public final class VersionJson {
    public record Download(String path, String sha1, long size, String url) {
    }

    public record Library(String name, Download artifact, JsonArray rules) {
    }

    public record Argument(JsonArray rules, List<String> values) {
    }

    public record LogConfig(String id, Download file, String argument) {
    }

    private final String id;
    private final String type;
    private final String mainClass;
    private final String assets;
    private final Download assetIndex;
    private final Map<String, Download> downloads;
    private final List<Library> libraries;
    private final List<Argument> jvmArgs;
    private final List<Argument> gameArgs;
    private final int javaMajor;
    private final LogConfig logging;

    private VersionJson(String id, String type, String mainClass, String assets, Download assetIndex,
                        Map<String, Download> downloads, List<Library> libraries, List<Argument> jvmArgs,
                        List<Argument> gameArgs, int javaMajor, LogConfig logging) {
        this.id = id;
        this.type = type;
        this.mainClass = mainClass;
        this.assets = assets;
        this.assetIndex = assetIndex;
        this.downloads = downloads;
        this.libraries = libraries;
        this.jvmArgs = jvmArgs;
        this.gameArgs = gameArgs;
        this.javaMajor = javaMajor;
        this.logging = logging;
    }

    public static VersionJson parse(String json) {
        JsonObject root = Json.parseObject(json);
        Map<String, Download> downloads = new LinkedHashMap<>();
        JsonObject dl = root.getAsJsonObject("downloads");
        if (dl != null) {
            for (String key : dl.keySet()) {
                downloads.put(key, download(dl.getAsJsonObject(key), null));
            }
        }
        Download assetIndex = download(root.getAsJsonObject("assetIndex"), null);
        List<Library> libraries = new ArrayList<>();
        JsonArray libs = root.getAsJsonArray("libraries");
        if (libs != null) {
            for (JsonElement element : libs) {
                JsonObject lib = element.getAsJsonObject();
                JsonObject libDownloads = lib.getAsJsonObject("downloads");
                Download artifact = libDownloads == null ? null
                        : download(libDownloads.getAsJsonObject("artifact"), null);
                libraries.add(new Library(lib.get("name").getAsString(), artifact,
                        lib.has("rules") ? lib.getAsJsonArray("rules") : null));
            }
        }
        JsonObject args = root.getAsJsonObject("arguments");
        List<Argument> jvmArgs = args == null ? List.of() : arguments(args.getAsJsonArray("jvm"));
        List<Argument> gameArgs = args == null ? List.of() : arguments(args.getAsJsonArray("game"));
        int javaMajor = 21;
        JsonObject javaVersion = root.getAsJsonObject("javaVersion");
        if (javaVersion != null && javaVersion.has("majorVersion")) {
            javaMajor = javaVersion.get("majorVersion").getAsInt();
        }
        LogConfig logging = null;
        JsonObject loggingObject = root.getAsJsonObject("logging");
        if (loggingObject != null && loggingObject.has("client")) {
            JsonObject client = loggingObject.getAsJsonObject("client");
            JsonObject file = client.getAsJsonObject("file");
            logging = new LogConfig(file.get("id").getAsString(), download(file, null),
                    client.get("argument").getAsString());
        }
        return new VersionJson(
                root.get("id").getAsString(),
                root.get("type").getAsString(),
                root.get("mainClass").getAsString(),
                root.get("assets").getAsString(),
                assetIndex,
                Map.copyOf(downloads),
                List.copyOf(libraries),
                jvmArgs,
                gameArgs,
                javaMajor,
                logging);
    }

    private static List<Argument> arguments(JsonArray array) {
        if (array == null) {
            return List.of();
        }
        List<Argument> result = new ArrayList<>();
        for (JsonElement element : array) {
            if (element.isJsonPrimitive()) {
                result.add(new Argument(null, List.of(element.getAsString())));
            } else if (element.isJsonObject()) {
                JsonObject object = element.getAsJsonObject();
                JsonArray rules = object.has("rules") ? object.getAsJsonArray("rules") : null;
                JsonElement value = object.get("value");
                List<String> values = new ArrayList<>();
                if (value.isJsonPrimitive()) {
                    values.add(value.getAsString());
                } else {
                    for (JsonElement v : value.getAsJsonArray()) {
                        values.add(v.getAsString());
                    }
                }
                result.add(new Argument(rules, List.copyOf(values)));
            }
        }
        return List.copyOf(result);
    }

    private static Download download(JsonObject object, String path) {
        if (object == null) {
            return null;
        }
        String actualPath = path != null ? path : string(object, "path");
        long size = object.has("size") ? object.get("size").getAsLong() : -1;
        return new Download(actualPath, string(object, "sha1"), size, string(object, "url"));
    }

    private static String string(JsonObject object, String key) {
        JsonElement value = object.get(key);
        return value == null || value.isJsonNull() ? null : value.getAsString();
    }

    public String id() {
        return id;
    }

    public String type() {
        return type;
    }

    public String mainClass() {
        return mainClass;
    }

    public String assets() {
        return assets;
    }

    public Download assetIndex() {
        return assetIndex;
    }

    public Map<String, Download> downloads() {
        return downloads;
    }

    public List<Library> libraries() {
        return libraries;
    }

    public List<Argument> jvmArgs() {
        return jvmArgs;
    }

    public List<Argument> gameArgs() {
        return gameArgs;
    }

    public int javaMajor() {
        return javaMajor;
    }

    public LogConfig logging() {
        return logging;
    }
}
