package io.mcai.launcher;

import com.google.gson.Gson;
import com.google.gson.GsonBuilder;
import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;

/** Small JSON helpers shared by the launcher modules. */
public final class Json {
    private static final Gson PRETTY = new GsonBuilder().setPrettyPrinting().disableHtmlEscaping().create();
    private static final Gson COMPACT = new GsonBuilder().disableHtmlEscaping().create();

    private Json() {
    }

    public static JsonObject parseObject(String text) {
        JsonElement element = JsonParser.parseString(text);
        if (!element.isJsonObject()) {
            throw new LauncherException("INVALID_JSON", "expected a JSON object");
        }
        return element.getAsJsonObject();
    }

    public static JsonArray parseArray(String text) {
        JsonElement element = JsonParser.parseString(text);
        if (!element.isJsonArray()) {
            throw new LauncherException("INVALID_JSON", "expected a JSON array");
        }
        return element.getAsJsonArray();
    }

    public static String pretty(JsonElement element) {
        return PRETTY.toJson(element);
    }

    public static String compact(JsonElement element) {
        return COMPACT.toJson(element);
    }
}
