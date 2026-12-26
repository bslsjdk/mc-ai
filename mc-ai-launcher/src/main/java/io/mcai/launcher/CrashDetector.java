package io.mcai.launcher;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;

/** Detects a crashed client from its exit code and log markers. */
public final class CrashDetector {
    private static final List<String> MARKERS = List.of(
            "---- Minecraft Crash Report ----",
            "A fatal error has been detected by the Java Runtime Environment",
            "Exception in thread \"main\"",
            "java.lang.OutOfMemoryError");

    private CrashDetector() {
    }

    public static String detect(Path logFile, int exitCode) throws IOException {
        if (Files.isRegularFile(logFile)) {
            String text = Files.readString(logFile, StandardCharsets.UTF_8);
            for (String marker : MARKERS) {
                if (text.contains(marker)) {
                    return "crash marker: " + marker;
                }
            }
        }
        // 143 = SIGTERM, 130 = SIGINT: an explicitly stopped client is not a crash.
        if (exitCode == 0 || exitCode == 143 || exitCode == 130) {
            return null;
        }
        return "non-zero exit code: " + exitCode;
    }
}
