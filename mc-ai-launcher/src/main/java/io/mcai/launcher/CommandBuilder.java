package io.mcai.launcher;

import java.io.File;
import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

/** Builds the exact java command line for a vanilla client from the version json. */
public final class CommandBuilder {
    private static final Pattern PLACEHOLDER = Pattern.compile("\\$\\{([a-zA-Z0-9_]+)}");
    private static final String LAUNCHER_NAME = "mc-ai";
    private static final String LAUNCHER_VERSION = "0.1.0";

    public record LaunchContext(JavaInfo java, Path root, String versionId, VersionJson version, Path gameDir,
                                Path assetsDir, Path nativesDir, Path logConfig, Account account, int memoryMb,
                                List<String> extraJvmArgs, List<String> extraGameArgs, boolean headless) {
    }

    private CommandBuilder() {
    }

    public static List<String> classpath(Path root, VersionJson version, Path clientJar, Platform platform) {
        List<String> entries = new ArrayList<>();
        Path libraries = root.resolve("libraries");
        for (VersionJson.Library library : version.libraries()) {
            if (!Rules.allowed(library.rules(), platform, Map.of())) {
                continue;
            }
            VersionJson.Download artifact = library.artifact();
            if (artifact != null && artifact.path() != null) {
                entries.add(libraries.resolve(artifact.path()).toAbsolutePath().toString());
            }
        }
        entries.add(clientJar.toAbsolutePath().toString());
        return entries;
    }

    public static List<String> build(LaunchContext context) throws IOException {
        if (context.java() == null) {
            throw new LauncherException("JAVA_NOT_FOUND", "no Java runtime selected");
        }
        Files.createDirectories(context.gameDir());
        Files.createDirectories(context.nativesDir());
        VersionJson version = context.version();
        Path clientJar = context.root().resolve("versions").resolve(context.versionId())
                .resolve(context.versionId() + ".jar");
        String classpath = String.join(File.pathSeparator, classpath(context.root(), version, clientJar,
                Platform.current()));
        Map<String, String> placeholders = new HashMap<>();
        placeholders.put("auth_player_name", context.account().username());
        placeholders.put("version_name", context.versionId());
        placeholders.put("game_directory", context.gameDir().toAbsolutePath().toString());
        placeholders.put("assets_root", context.assetsDir().toAbsolutePath().toString());
        placeholders.put("assets_index_name", version.assets());
        placeholders.put("auth_uuid", context.account().uuid());
        placeholders.put("auth_access_token", context.account().accessToken());
        placeholders.put("user_type", context.account().userType());
        placeholders.put("version_type", version.type());
        placeholders.put("user_properties", "{}");
        placeholders.put("clientid", "");
        placeholders.put("auth_xuid", "");
        placeholders.put("natives_directory", context.nativesDir().toAbsolutePath().toString());
        placeholders.put("launcher_name", LAUNCHER_NAME);
        placeholders.put("launcher_version", LAUNCHER_VERSION);
        placeholders.put("classpath", classpath);
        placeholders.put("classpath_separator", File.pathSeparator);
        placeholders.put("library_directory", context.root().resolve("libraries").toAbsolutePath().toString());
        placeholders.put("path", context.logConfig() == null ? "" : context.logConfig().toAbsolutePath().toString());

        List<String> command = new ArrayList<>();
        command.add(context.java().binary().toAbsolutePath().toString());
        for (VersionJson.Argument argument : version.jvmArgs()) {
            if (!Rules.allowed(argument.rules(), Platform.current(), Map.of())) {
                continue;
            }
            for (String value : argument.values()) {
                command.add(substitute(value, placeholders));
            }
        }
        if (version.logging() != null && context.logConfig() != null) {
            command.add(substitute(version.logging().argument(), placeholders));
        }
        if (context.memoryMb() > 0) {
            command.add("-Xms" + context.memoryMb() + "m");
            command.add("-Xmx" + context.memoryMb() + "m");
        }
        boolean headlessFlagSpecified = false;
        for (String arg : context.extraJvmArgs()) {
            if (arg.startsWith("-Dmcai.agent.headless=")) headlessFlagSpecified = true;
        }
        if (context.headless() && !headlessFlagSpecified) {
            command.add("-Dmcai.agent.headless=true");
        } else if (!context.headless() && !headlessFlagSpecified) {
            command.add("-Dmcai.agent.headless=false");
        }
        command.addAll(context.extraJvmArgs());
        command.add(version.mainClass());
        for (VersionJson.Argument argument : version.gameArgs()) {
            if (!Rules.allowed(argument.rules(), Platform.current(), Map.of())) {
                continue;
            }
            for (String value : argument.values()) {
                command.add(substitute(value, placeholders));
            }
        }
        command.addAll(context.extraGameArgs());
        return command;
    }

    static String substitute(String value, Map<String, String> placeholders) {
        Matcher matcher = PLACEHOLDER.matcher(value);
        StringBuilder out = new StringBuilder();
        while (matcher.find()) {
            String replacement = placeholders.get(matcher.group(1));
            matcher.appendReplacement(out, Matcher.quoteReplacement(replacement == null ? "" : replacement));
        }
        matcher.appendTail(out);
        return out.toString();
    }
}
