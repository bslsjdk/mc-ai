package io.mcai.launcher;

import java.util.ArrayList;
import java.util.List;

/** Optional client JVM profiles; standard is always the default. */
public final class JvmProfiles {
    public static final String STANDARD = "standard";
    public static final String COMBO = "combo";
    private static final List<String> COMBO_ARGS = List.of(
            "-XX:ActiveProcessorCount=2", "-XX:+UseSerialGC");

    private JvmProfiles() {
    }

    public static String normalize(String profile) {
        if (profile == null || profile.isBlank()) return STANDARD;
        String p = profile.trim().toLowerCase(java.util.Locale.ROOT);
        if (!STANDARD.equals(p) && !COMBO.equals(p)) {
            throw new LauncherException("INVALID_ARGUMENT", "unknown jvm profile: " + profile);
        }
        return p;
    }

    public static String resolve(String explicit, String env, boolean headless) {
        if (explicit != null && !explicit.isBlank()) return normalize(explicit);
        if (env != null && !env.isBlank()) return normalize(env);
        return headless ? COMBO : STANDARD;
    }

    public static List<String> argsFor(String profile) {
        String p = normalize(profile);
        return COMBO.equals(p) ? new ArrayList<>(COMBO_ARGS) : new ArrayList<>();
    }
}
