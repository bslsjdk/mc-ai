package io.mcai.launcher;

import java.util.Locale;

/**
 * Asset download policy (resource minimization v1).
 *
 * <p>Required: asset index, textures/fonts/icons/sounds.json/resource metadata/log config.
 * Optional: sound samples ({@code minecraft/sounds/**}) and non-English language files
 * ({@code minecraft/lang/**} other than {@code en_*}); these are never needed by an AI-driven
 * client for world/player logic and are skipped by default. {@code FULL} keeps the old behavior
 * for optional image/render experiments.
 */
public enum AssetPolicy {
    FULL,
    NO_AUDIO,
    MINIMAL;

    public static AssetPolicy parse(String value) {
        if (value == null || value.isBlank()) return MINIMAL;
        return switch (value.toLowerCase(Locale.ROOT)) {
            case "full" -> FULL;
            case "no-audio", "no_audio" -> NO_AUDIO;
            case "minimal", "min", "default" -> MINIMAL;
            default -> throw new LauncherException("INVALID_ARGUMENT", "unknown asset policy: " + value
                    + " (use full|no-audio|minimal)");
        };
    }

    public boolean keep(String logicalPath) {
        if (logicalPath == null) return false;
        if (this == FULL) return true;
        if (logicalPath.startsWith("minecraft/sounds/")) return false;
        if (this == NO_AUDIO) return true;
        if (logicalPath.startsWith("minecraft/lang/")) {
            String file = logicalPath.substring("minecraft/lang/".length());
            return file.startsWith("en_") || file.equals("en_us.json");
        }
        return true;
    }
}
