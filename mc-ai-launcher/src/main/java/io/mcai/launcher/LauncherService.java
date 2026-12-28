package io.mcai.launcher;

import com.google.gson.JsonObject;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.time.Instant;
import java.util.ArrayList;
import java.util.List;
import java.util.Optional;
import java.util.concurrent.TimeUnit;

/** Starts, tracks and stops vanilla client processes and exposes their logs/status. */
public final class LauncherService {
    public record Session(long pid, Path logFile, Path gameDir, String version, String startedAt) {
    }

    public record Launched(Process process, Session session, List<String> command) {
        public int waitFor() throws InterruptedException {
            return process.waitFor();
        }
    }

    private final Path root;
    private final Platform platform;
    private final HttpDownloader http;

    public LauncherService(Path root) {
        this(root, Platform.current(), new HttpDownloader());
    }

    public LauncherService(Path root, Platform platform, HttpDownloader http) {
        this.root = root.toAbsolutePath().normalize();
        this.platform = platform;
        this.http = http;
    }

    public Launched launch(LaunchOptions options) throws IOException {
        VersionInstaller installer = new VersionInstaller(root, platform, http, null);
        VersionInstaller.InstalledVersion installed = installer.installed(options.versionId());
        VersionJson version = installer.loadInstalledVersion(options.versionId());

        JavaInfo java;
        if (options.javaPath() != null) {
            java = JavaRuntime.inspect(options.javaPath(), false);
        } else {
            java = new JavaRuntimeManager(root, http, platform).select(version.javaMajor());
        }
        if (java == null) {
            throw new LauncherException("JAVA_NOT_FOUND", "no Java " + version.javaMajor() + " runtime; install one or pass --java");
        }

        Path gameDir = options.gameDir().toAbsolutePath().normalize();
        Path assetsDir = root.resolve("assets");
        Path nativesDir = root.resolve("versions").resolve(options.versionId()).resolve("natives");
        Path logFile = options.logFile() == null ? gameDir.resolve("mcai-launch.log")
                : options.logFile().toAbsolutePath().normalize();
        Path sessionFile = options.sessionFile() == null ? gameDir.resolve("mcai-session.json")
                : options.sessionFile().toAbsolutePath().normalize();
        Files.createDirectories(gameDir);
        Files.createDirectories(nativesDir);
        if (logFile.getParent() != null) {
            Files.createDirectories(logFile.getParent());
        }
        if (sessionFile.getParent() != null) {
            Files.createDirectories(sessionFile.getParent());
        }

        CommandBuilder.LaunchContext context = new CommandBuilder.LaunchContext(java, root, options.versionId(),
                version, gameDir, assetsDir, nativesDir, installed.logConfig(), options.account(),
                options.memoryMb(), options.jvmArgs(), options.gameArgs(), options.headless());
        List<String> command = CommandBuilder.build(context);

        ProcessBuilder builder = new ProcessBuilder(command);
        builder.directory(gameDir.toFile());
        builder.redirectErrorStream(true);
        builder.redirectOutput(logFile.toFile());
        Process process = builder.start();
        Session session = new Session(process.pid(), logFile, gameDir, options.versionId(), Instant.now().toString());
        writeSession(sessionFile, session);
        Runtime.getRuntime().addShutdownHook(new Thread(() -> {
            if (process.isAlive()) {
                process.destroy();
            }
        }, "mcai-client-shutdown"));
        return new Launched(process, session, List.copyOf(command));
    }

    private static void writeSession(Path sessionFile, Session session) throws IOException {
        JsonObject object = new JsonObject();
        object.addProperty("pid", session.pid());
        object.addProperty("logFile", session.logFile().toString());
        object.addProperty("gameDir", session.gameDir().toString());
        object.addProperty("version", session.version());
        object.addProperty("startedAt", session.startedAt());
        Files.writeString(sessionFile, Json.pretty(object), StandardCharsets.UTF_8);
    }

    public static Session readSession(Path sessionFile) throws IOException {
        if (!Files.isRegularFile(sessionFile)) {
            throw new LauncherException("SESSION_NOT_FOUND", "session file missing: " + sessionFile);
        }
        JsonObject object = Json.parseObject(Files.readString(sessionFile, StandardCharsets.UTF_8));
        return new Session(object.get("pid").getAsLong(), Path.of(object.get("logFile").getAsString()),
                Path.of(object.get("gameDir").getAsString()), object.get("version").getAsString(),
                object.get("startedAt").getAsString());
    }

    /** Stops the client recorded in a session file; returns true when a live process was signalled. */
    public static boolean stop(Path sessionFile) throws IOException {
        Session session = readSession(sessionFile);
        Optional<ProcessHandle> handle = ProcessHandle.of(session.pid());
        if (handle.isEmpty() || !handle.get().isAlive()) {
            return false;
        }
        ProcessHandle process = handle.get();
        process.destroy();
        try {
            process.onExit().get(5, TimeUnit.SECONDS);
        } catch (Exception e) {
            if (process.isAlive()) {
                process.destroyForcibly();
            }
        }
        return true;
    }

    public static String status(Path sessionFile) throws IOException {
        Session session = readSession(sessionFile);
        boolean alive = ProcessHandle.of(session.pid()).map(ProcessHandle::isAlive).orElse(false);
        JsonObject object = new JsonObject();
        object.addProperty("pid", session.pid());
        object.addProperty("alive", alive);
        object.addProperty("version", session.version());
        object.addProperty("gameDir", session.gameDir().toString());
        object.addProperty("logFile", session.logFile().toString());
        object.addProperty("startedAt", session.startedAt());
        object.addProperty("logExists", Files.isRegularFile(session.logFile()));
        return Json.pretty(object);
    }

    public static List<String> logs(Path logFile, int lines) throws IOException {
        return LogTail.tail(logFile, lines);
    }

    public static List<String> commandSummary(List<String> command) {
        List<String> summary = new ArrayList<>();
        for (String part : command) {
            if (part.equals("-cp") || part.equals("--accessToken") || part.equals("--auth_access_token")) {
                summary.add(part);
                summary.add("<redacted>");
            } else {
                summary.add(part);
            }
        }
        return summary;
    }
}
