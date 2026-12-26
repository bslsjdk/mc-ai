package io.mcai.launcher;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;

import java.util.Map;

/** Evaluates Minecraft manifest rule arrays (allow/disallow by OS and feature). */
public final class Rules {
    private Rules() {
    }

    public static boolean allowed(JsonArray rules, Platform platform, Map<String, Boolean> features) {
        if (rules == null || rules.isEmpty()) {
            return true;
        }
        boolean allowed = false;
        for (JsonElement element : rules) {
            if (!element.isJsonObject()) {
                continue;
            }
            JsonObject rule = element.getAsJsonObject();
            if (!matches(rule, platform, features)) {
                continue;
            }
            String action = string(rule, "action");
            allowed = "allow".equals(action);
        }
        return allowed;
    }

    private static boolean matches(JsonObject rule, Platform platform, Map<String, Boolean> features) {
        if (rule.has("os") && rule.get("os").isJsonObject()) {
            JsonObject os = rule.getAsJsonObject("os");
            String name = string(os, "name");
            if (name != null && !name.equals(platform.os())) {
                return false;
            }
            String arch = string(os, "arch");
            if (arch != null && !archMatches(arch, platform.arch())) {
                return false;
            }
            String version = string(os, "version");
            if (version != null && !System.getProperty("os.version", "").matches(version)) {
                return false;
            }
        }
        if (rule.has("features") && rule.get("features").isJsonObject()) {
            JsonObject required = rule.getAsJsonObject("features");
            for (String key : required.keySet()) {
                boolean expected = required.get(key).getAsBoolean();
                if (features.getOrDefault(key, false) != expected) {
                    return false;
                }
            }
        }
        return true;
    }

    private static boolean archMatches(String ruleArch, String platformArch) {
        if (ruleArch.equals(platformArch)) {
            return true;
        }
        if (ruleArch.equals("x86") && platformArch.equals("x86")) {
            return true;
        }
        if (ruleArch.equals("x86_64") && platformArch.equals("x86_64")) {
            return true;
        }
        if (ruleArch.equals("arm64") && platformArch.equals("arm64")) {
            return true;
        }
        return false;
    }

    private static String string(JsonObject object, String key) {
        JsonElement value = object.get(key);
        return value != null && value.isJsonPrimitive() ? value.getAsString() : null;
    }
}
