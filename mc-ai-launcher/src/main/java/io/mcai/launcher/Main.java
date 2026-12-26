package io.mcai.launcher;

import java.io.IOException;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/** Command-line entry point for the mc-ai launcher (stage 2 minimal launcher). */
public final class Main {
    private Main() {
    }

    public static void main(String[] args) {
        if (args.length == 0 || args[0].equals("help") || args[0].equals("--help")) {
            usage();
            return;
        }
        try {
            int code = run(args);
            if (code != 0) {
                System.exit(code);
            }
        } catch (LauncherException e) {
            System.err.println("ERROR " + e.code() + ": " + e.getMessage());
            System.exit(2);
        } catch (Exception e) {
            System.err.println("ERROR INTERNAL_ERROR: " + e);
            System.exit(3);
        }
    }

    static int run(String[] args) throws IOException, InterruptedException {
        String command = args[0];
        Map<String, List<String>> options = options(args);
        switch (command) {
            case "install" -> {
                Path root = root(options);
                String version = required(options, "version");
                VersionInstaller installer = new VersionInstaller(root, Platform.current(), new HttpDownloader(),
                        line -> System.out.println("[install] " + line));
                VersionInstaller.InstalledVersion installed = installer.install(version, flag(options, "server"));
                System.out.println("installed " + installed.id() + " at " + installed.versionDir());
                return 0;
            }
            case "versions" -> {
                VersionInstaller installer = new VersionInstaller(root(options), Platform.current(), new HttpDownloader(), null);
                for (String id : installer.listInstalled()) {
                    System.out.println(id);
                }
                return 0;
            }
            case "java-list" -> {
                JavaRuntimeManager manager = new JavaRuntimeManager(root(options), new HttpDownloader(), Platform.current());
                for (JavaInfo java : manager.list()) {
                    System.out.println(java.major() + "\t" + (java.managed() ? "managed" : "system") + "\t"
                            + java.binary() + "\t" + java.versionLine());
                }
                return 0;
            }
            case "java-install" -> {
                int major = Integer.parseInt(required(options, "major"));
                JavaRuntimeManager manager = new JavaRuntimeManager(root(options), new HttpDownloader(), Platform.current());
                JavaInfo java = manager.install(major);
                System.out.println("installed java " + java.major() + " at " + java.binary());
                return 0;
            }
            case "profile-create" -> {
                ProfileStore store = new ProfileStore(root(options));
                store.saveProfile(new ProfileStore.Profile(required(options, "name"), required(options, "version"),
                        Path.of(required(options, "game-dir")),
                        options.containsKey("java") ? Path.of(first(options, "java")) : null,
                        Integer.parseInt(value(options, "memory", "512")),
                        options.getOrDefault("jvm-arg", List.of()),
                        options.containsKey("server") ? first(options, "server") : null));
                System.out.println("saved profile " + required(options, "name"));
                return 0;
            }
            case "profile-list" -> {
                ProfileStore store = new ProfileStore(root(options));
                for (ProfileStore.Profile profile : store.profiles()) {
                    System.out.println(profile.name() + "\t" + profile.version() + "\t" + profile.gameDir()
                            + "\tmemory=" + profile.memoryMb() + "\tserver=" + profile.server());
                }
                return 0;
            }
            case "server-add" -> {
                ProfileStore store = new ProfileStore(root(options));
                store.addServer(required(options, "name"), required(options, "host"),
                        Integer.parseInt(value(options, "port", "25565")));
                System.out.println("saved server " + required(options, "name"));
                return 0;
            }
            case "server-list" -> {
                ProfileStore store = new ProfileStore(root(options));
                for (ProfileStore.Server server : store.servers()) {
                    System.out.println(server.name() + "\t" + server.host() + ":" + server.port());
                }
                return 0;
            }
            case "launch" -> {
                return launch(options);
            }
            case "stop" -> {
                boolean stopped = LauncherService.stop(Path.of(required(options, "session")));
                System.out.println(stopped ? "stopped" : "not running");
                return 0;
            }
            case "status" -> {
                System.out.println(LauncherService.status(Path.of(required(options, "session"))));
                return 0;
            }
            case "logs" -> {
                for (String line : LauncherService.logs(Path.of(required(options, "log")),
                        Integer.parseInt(value(options, "lines", "50")))) {
                    System.out.println(line);
                }
                return 0;
            }
            default -> {
                System.err.println("unknown command: " + command);
                usage();
                return 2;
            }
        }
    }

    private static int launch(Map<String, List<String>> options) throws IOException, InterruptedException {
        Path root = root(options);
        String version = required(options, "version");
        Path gameDir = Path.of(required(options, "game-dir"));
        String name = required(options, "name");
        if (!flag(options, "offline")) {
            throw new LauncherException("AUTH_NOT_IMPLEMENTED",
                    "only offline accounts are supported in the stage 2 launcher; pass --offline for local testing");
        }
        List<String> gameArgs = new ArrayList<>(options.getOrDefault("game-arg", List.of()));
        if (options.containsKey("quick-play-singleplayer")) {
            gameArgs.add("--quickPlaySingleplayer");
            gameArgs.add(first(options, "quick-play-singleplayer"));
        }
        if (options.containsKey("server")) {
            gameArgs.add("--quickPlayMultiplayer");
            gameArgs.add(first(options, "server"));
        }
        LaunchOptions launchOptions = new LaunchOptions(root, version, gameDir, Account.offline(name),
                options.containsKey("java") ? Path.of(first(options, "java")) : null,
                Integer.parseInt(value(options, "memory", "512")),
                options.getOrDefault("jvm-arg", List.of()),
                gameArgs,
                options.containsKey("log") ? Path.of(first(options, "log")) : null,
                options.containsKey("session") ? Path.of(first(options, "session")) : null);
        LauncherService service = new LauncherService(root);
        LauncherService.Launched launched = service.launch(launchOptions);
        System.out.println("started pid=" + launched.process().pid() + " log=" + launched.session().logFile());
        System.out.flush();
        int exit = launched.waitFor();
        String crash = CrashDetector.detect(launched.session().logFile(), exit);
        System.out.println("client exited code=" + exit + (crash == null ? "" : " crash=" + crash));
        return crash == null ? 0 : 1;
    }

    private static Map<String, List<String>> options(String[] args) {
        Map<String, List<String>> map = new LinkedHashMap<>();
        for (int i = 1; i < args.length; i++) {
            String arg = args[i];
            if (!arg.startsWith("--")) {
                throw new LauncherException("INVALID_ARGUMENT", "unexpected argument: " + arg);
            }
            String key = arg.substring(2);
            List<String> values = map.computeIfAbsent(key, k -> new ArrayList<>());
            if (i + 1 < args.length && !args[i + 1].startsWith("--")) {
                values.add(args[++i]);
            } else {
                values.add("true");
            }
        }
        return map;
    }

    private static Path root(Map<String, List<String>> options) {
        return Path.of(required(options, "root")).toAbsolutePath().normalize();
    }

    private static String required(Map<String, List<String>> options, String key) {
        List<String> values = options.get(key);
        if (values == null || values.isEmpty()) {
            throw new LauncherException("INVALID_ARGUMENT", "missing --" + key);
        }
        return values.get(0);
    }

    private static String first(Map<String, List<String>> options, String key) {
        return options.get(key).get(0);
    }

    private static String value(Map<String, List<String>> options, String key, String fallback) {
        return options.containsKey(key) ? first(options, key) : fallback;
    }

    private static boolean flag(Map<String, List<String>> options, String key) {
        return options.containsKey(key) && !options.get(key).get(0).equalsIgnoreCase("false");
    }

    private static void usage() {
        System.out.println("""
                mc-ai launcher (stage 2)
                commands:
                  install --root DIR --version ID [--server]
                  versions --root DIR
                  java-list --root DIR
                  java-install --root DIR --major N
                  profile-create --root DIR --name N --version ID --game-dir DIR [--memory MB] [--server HOST:PORT]
                  profile-list --root DIR
                  server-add --root DIR --name N --host HOST [--port P]
                  server-list --root DIR
                  launch --root DIR --version ID --game-dir DIR --name PLAYER --offline [--memory MB]
                         [--java PATH] [--quick-play-singleplayer WORLD] [--server HOST:PORT]
                         [--log FILE] [--session FILE] [--jvm-arg ARG]... [--game-arg ARG]...
                  stop --session FILE
                  status --session FILE
                  logs --log FILE [--lines N]
                """);
    }
}
