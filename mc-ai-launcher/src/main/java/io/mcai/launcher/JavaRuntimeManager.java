package io.mcai.launcher;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;

import java.io.IOException;
import java.io.InputStream;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Comparator;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.zip.ZipEntry;
import java.util.zip.ZipInputStream;

/** Lists, selects and installs Java runtimes managed under {@code <root>/java}. */
public final class JavaRuntimeManager {
    private static final String ADOPTIUM_ASSETS =
            "https://api.adoptium.net/v3/assets/latest/%d/hotspot?architecture=%s&image_type=jre&os=%s&vendor=eclipse";

    private final Path root;
    private final HttpDownloader http;
    private final Platform platform;

    public JavaRuntimeManager(Path root, HttpDownloader http, Platform platform) {
        this.root = root.toAbsolutePath().normalize();
        this.http = http;
        this.platform = platform;
    }

    public List<JavaInfo> list() throws IOException {
        List<JavaInfo> result = new ArrayList<>(JavaRuntime.detectSystem());
        Path javaRoot = root.resolve("java");
        if (Files.isDirectory(javaRoot)) {
            try (var stream = Files.list(javaRoot)) {
                stream.filter(Files::isDirectory)
                        .map(dir -> dir.resolve("bin").resolve(executable("java")))
                        .forEach(binary -> {
                            JavaInfo info = JavaRuntime.inspect(binary, true);
                            if (info != null) {
                                result.add(info);
                            }
                        });
            }
        }
        result.sort(Comparator.comparingInt(JavaInfo::major).reversed());
        return result;
    }

    /** Chooses a Java runtime with at least {@code requiredMajor}; managed runtimes are preferred. */
    public JavaInfo select(int requiredMajor) throws IOException {
        List<JavaInfo> all = list();
        return all.stream().filter(j -> j.major() == requiredMajor)
                .sorted(Comparator.comparing(JavaInfo::managed).reversed())
                .findFirst().orElse(null);
    }

    /** Downloads and installs an Eclipse Temurin JRE for the requested major version. */
    public JavaInfo install(int major) throws IOException {
        String arch = switch (platform.arch()) {
            case "x86_64" -> "x64";
            case "arm64" -> "aarch64";
            case "x86" -> "x32";
            default -> platform.arch();
        };
        String os = switch (platform.os()) {
            case "osx" -> "mac";
            default -> platform.os();
        };
        String url = String.format(ADOPTIUM_ASSETS, major, arch, os);
        JsonArray assets = Json.parseObject(http.getString(url)).getAsJsonArray();
        JsonElement first = assets.isEmpty() ? null : assets.get(0);
        if (first == null || !first.isJsonObject()) {
            throw new LauncherException("JAVA_NOT_FOUND", "no Adoptium runtime for " + os + "/" + arch + " major " + major);
        }
        JsonObject binary = first.getAsJsonObject().getAsJsonObject("binary");
        JsonObject pkg = binary.getAsJsonObject("package");
        String link = pkg.get("link").getAsString();
        String checksum = pkg.get("checksum").getAsString();
        String name = pkg.get("name").getAsString();

        Path downloads = root.resolve("java").resolve("downloads");
        Files.createDirectories(downloads);
        Path archive = downloads.resolve(name);
        http.download(link, archive, null, -1);
        String actual = Hash.sha256(archive);
        if (!actual.equalsIgnoreCase(checksum)) {
            Files.deleteIfExists(archive);
            throw new LauncherException("JAVA_CHECKSUM_MISMATCH",
                    "sha256 mismatch for " + name + ": expected " + checksum + ", got " + actual);
        }
        Path target = root.resolve("java").resolve("temurin-" + major + "-" + platform.os() + "-" + platform.arch());
        Files.createDirectories(target);
        if (name.endsWith(".zip")) {
            unzip(archive, target);
        } else {
            extractTarGz(archive, target);
        }
        Path javaBinary = target.resolve("bin").resolve(executable("java"));
        JavaInfo info = JavaRuntime.inspect(javaBinary, true);
        if (info == null) {
            throw new LauncherException("JAVA_INSTALL_FAILED", "installed runtime is not runnable: " + javaBinary);
        }
        return info;
    }

    private static void extractTarGz(Path archive, Path target) throws IOException {
        Process process = new ProcessBuilder("tar", "-xzf", archive.toString(), "-C", target.toString(),
                "--strip-components=1").redirectErrorStream(true).start();
        String output;
        try (InputStream in = process.getInputStream()) {
            output = new String(in.readAllBytes(), java.nio.charset.StandardCharsets.UTF_8);
        }
        try {
            if (!process.waitFor(120, java.util.concurrent.TimeUnit.SECONDS) || process.exitValue() != 0) {
                process.destroyForcibly();
                throw new IOException("tar failed: " + output);
            }
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
            throw new IOException("interrupted while extracting " + archive, e);
        }
    }

    private static void unzip(Path archive, Path target) throws IOException {
        try (ZipInputStream zip = new ZipInputStream(Files.newInputStream(archive))) {
            ZipEntry entry;
            boolean first = true;
            String prefix = null;
            while ((entry = zip.getNextEntry()) != null) {
                String entryName = entry.getName();
                if (first) {
                    int slash = entryName.indexOf('/');
                    prefix = slash > 0 ? entryName.substring(0, slash + 1) : "";
                    first = false;
                }
                if (entryName.equals(prefix) || !entryName.startsWith(prefix)) {
                    continue;
                }
                Path out = target.resolve(entryName.substring(prefix.length())).normalize();
                if (!out.startsWith(target)) {
                    throw new IOException("zip entry escapes target: " + entryName);
                }
                if (entry.isDirectory()) {
                    Files.createDirectories(out);
                } else {
                    Files.createDirectories(out.getParent());
                    java.io.OutputStream fileOut = Files.newOutputStream(out);
                    try (fileOut) {
                        byte[] buffer = new byte[64 * 1024];
                        int read;
                        while ((read = zip.read(buffer)) != -1) {
                            fileOut.write(buffer, 0, read);
                        }
                    }
                }
            }
        }
    }

    private static String executable(String name) {
        String os = System.getProperty("os.name", "").toLowerCase(Locale.ROOT);
        return os.contains("win") ? name + ".exe" : name;
    }
}
