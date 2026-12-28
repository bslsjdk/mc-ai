package io.mcai.core.plugin;

import io.mcai.core.PluginManager;

import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;

/**
 * Small command-line driver over {@link PluginDeveloperTools} and the plugin store, used for
 * scaffolding/building/installing plugins in automated environments. Install + grant approve is an
 * explicit operator/UI action here; the CLI only exposes grant approval when {@code --approve} is
 * passed by the operator.
 */
public final class PluginDevCli {
    private PluginDevCli() {
    }

    public static void main(String[] args) {
        try {
            if (args.length < 1) {
                usage();
                System.exit(2);
                return;
            }
            switch (args[0]) {
                case "create-project" -> createProject(args);
                case "build" -> build(args);
                case "test" -> test(args);
                case "check" -> check(args);
                case "install" -> install(args);
                case "enable" -> enable(args);
                default -> {
                    usage();
                    System.exit(2);
                }
            }
        } catch (Exception failure) {
            System.err.println("error: " + failure.getMessage());
            System.exit(1);
        }
    }

    private static void usage() {
        System.err.println("usage: create-project <dir> <id> <version> <package> <class> [permissions...]");
        System.err.println("       build|test|check <projectDir>");
        System.err.println("       install <pluginsDir> <projectDir> [--approve]");
        System.err.println("       enable <pluginsDir> <pluginId>");
    }

    private static PluginToolSurface surface(Path pluginsDir) {
        PluginStore store = new PluginStore(pluginsDir);
        PluginManager manager = new PluginManager();
        PluginHost host = new PluginHost(store, manager);
        return new PluginToolSurface(new PluginOperations(store, host), manager);
    }

    private static void createProject(String[] args) throws Exception {
        if (args.length < 6) {
            throw new IllegalArgumentException("create-project needs dir, id, version, package, class");
        }
        List<String> permissions = new ArrayList<>();
        for (int i = 6; i < args.length; i++) {
            permissions.add(args[i]);
        }
        PluginToolSurface surface = surface(Path.of(args[1]).resolve(".cli-plugins"));
        Map<String, Object> result = surface.createProject(Path.of(args[1]), args[2], args[3], args[4], args[5], permissions);
        System.out.println("CREATED " + result.get("entrypoint"));
    }

    private static void build(String[] args) throws Exception {
        Map<String, Object> result = surface(Path.of(args[1]).resolve(".cli-plugins")).build(Path.of(args[1]));
        System.out.println("BUILT " + result.get("jar") + " " + result.get("sha256"));
    }

    private static void test(String[] args) throws Exception {
        Map<String, Object> result = surface(Path.of(args[1]).resolve(".cli-plugins")).test(Path.of(args[1]));
        System.out.println("TESTED passed=" + result.get("passed") + " output=" + result.get("output"));
        if (!Boolean.TRUE.equals(result.get("passed"))) {
            System.exit(1);
        }
    }

    private static void check(String[] args) throws Exception {
        Map<String, Object> result = surface(Path.of(args[1]).resolve(".cli-plugins")).check(Path.of(args[1]));
        System.out.println("CHECK valid=" + result.get("valid") + " issues=" + result.get("issues"));
        if (!Boolean.TRUE.equals(result.get("valid"))) {
            System.exit(1);
        }
    }

    private static void install(String[] args) throws Exception {
        if (args.length < 3) {
            throw new IllegalArgumentException("install needs pluginsDir and projectDir");
        }
        boolean approve = false;
        for (int i = 3; i < args.length; i++) {
            if ("--approve".equals(args[i])) approve = true;
        }
        Path pluginsDir = Path.of(args[1]);
        PluginToolSurface surface = surface(pluginsDir);
        Map<String, Object> installed = surface.operations().install(Path.of(args[2]));
        System.out.println("INSTALLED " + installed.get("id"));
        Map<String, Object> request = surface.requestGrant(String.valueOf(installed.get("id")));
        if (approve) {
            surface.approveGrant(String.valueOf(request.get("requestId")));
            System.out.println("GRANTED " + installed.get("id"));
        } else {
            System.out.println("PENDING " + request.get("requestId"));
        }
        surface.operations().enable(String.valueOf(installed.get("id")));
        System.out.println("ENABLED " + installed.get("id"));
    }

    private static void enable(String[] args) throws Exception {
        if (args.length < 3) {
            throw new IllegalArgumentException("enable needs pluginsDir and pluginId");
        }
        PluginToolSurface surface = surface(Path.of(args[1]));
        surface.operations().enable(args[2]);
        System.out.println("ENABLED " + args[2]);
    }
}
