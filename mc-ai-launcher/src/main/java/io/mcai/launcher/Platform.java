package io.mcai.launcher;

import java.util.Locale;

/** Current OS/architecture in the terms used by the Minecraft version manifest. */
public record Platform(String os, String arch) {
    public static Platform current() {
        String name = System.getProperty("os.name", "").toLowerCase(Locale.ROOT);
        String os;
        if (name.contains("win")) {
            os = "windows";
        } else if (name.contains("mac") || name.contains("darwin")) {
            os = "osx";
        } else {
            os = "linux";
        }
        String rawArch = System.getProperty("os.arch", "").toLowerCase(Locale.ROOT);
        String arch;
        if (rawArch.equals("amd64") || rawArch.equals("x86_64")) {
            arch = "x86_64";
        } else if (rawArch.equals("aarch64") || rawArch.equals("arm64")) {
            arch = "arm64";
        } else if (rawArch.equals("x86") || rawArch.equals("i386") || rawArch.equals("i686")) {
            arch = "x86";
        } else {
            arch = rawArch;
        }
        return new Platform(os, arch);
    }
}
