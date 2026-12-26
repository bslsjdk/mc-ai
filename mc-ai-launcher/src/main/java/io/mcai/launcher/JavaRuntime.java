package io.mcai.launcher;

import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.TimeUnit;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

/** A local Java runtime that can be selected to launch Minecraft. */
public record JavaInfo(Path binary, int major, String versionLine, boolean managed) {
    private static final Pattern VERSION = Pattern.compile("version \"([^\"]+)\"");

    /** Runs {@code java -version} and parses the output; returns null when the binary is unusable. */
    public static JavaInfo inspect(Path binary, boolean managed) {
        if (binary == null || !Files.isExecutable(binary)) {
            return null;
        }
        try {
            Process process = new ProcessBuilder(binary.toString(), "-version")
                    .redirectErrorStream(true).start();
            String output;
            try (InputStream in = process.getInputStream()) {
                output = new String(in.readAllBytes(), StandardCharsets.UTF_8);
            }
            if (!process.waitFor(10, TimeUnit.SECONDS)) {
                process.destroyForcibly();
                return null;
            }
            if (process.exitValue() != 0) {
                return null;
            }
            String line = output.lines().findFirst().orElse("").trim();
            int major = parseMajor(output);
            if (major < 0) {
                return null;
            }
            return new JavaInfo(binary, major, line, managed);
        } catch (IOException e) {
            return null;
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
            return null;
        }
    }

    public static int parseMajor(String versionOutput) {
        Matcher matcher = VERSION.matcher(versionOutput == null ? "" : versionOutput);
        if (!matcher.find()) {
            return -1;
        }
        String version = matcher.group(1);
        try {
            if (version.startsWith("1.")) {
                int dot = version.indexOf('.', 2);
                String minor = dot < 0 ? version.substring(2) : version.substring(2, dot);
                return Integer.parseInt(minor.replaceAll("[^0-9].*$", ""));
            }
            int cut = 0;
            while (cut < version.length() && Character.isDigit(version.charAt(cut))) {
                cut++;
            }
            return Integer.parseInt(version.substring(0, cut));
        } catch (NumberFormatException e) {
            return -1;
        }
    }

    /** Finds Java from JAVA_HOME, then from PATH. Returns an empty list when none is found. */
    public static List<JavaInfo> detectSystem() {
        List<JavaInfo> found = new ArrayList<>();
        String javaHome = System.getenv("JAVA_HOME");
        if (javaHome != null && !javaHome.isBlank()) {
            Path candidate = Path.of(javaHome, "bin", executable("java"));
            JavaInfo info = inspect(candidate, false);
            if (info != null) {
                found.add(info);
            }
        }
        String path = System.getenv("PATH");
        if (path != null) {
            for (String dir : path.split(Pattern.quote(java.io.File.pathSeparator))) {
                if (dir.isBlank()) {
                    continue;
                }
                Path candidate = Path.of(dir, executable("java"));
                JavaInfo info = inspect(candidate, false);
                if (info != null && found.stream().noneMatch(j -> j.binary().toAbsolutePath().normalize()
                        .equals(candidate.toAbsolutePath().normalize()))) {
                    found.add(info);
                    break;
                }
            }
        }
        return found;
    }

    private static String executable(String name) {
        String os = System.getProperty("os.name", "").toLowerCase(java.util.Locale.ROOT);
        return os.contains("win") ? name + ".exe" : name;
    }
}
