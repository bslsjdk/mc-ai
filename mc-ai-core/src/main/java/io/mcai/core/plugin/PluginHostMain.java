package io.mcai.core.plugin;

import io.mcai.api.McAiPlugin;
import io.mcai.api.PluginContext;

import java.io.BufferedReader;
import java.io.InputStreamReader;
import java.lang.reflect.Constructor;
import java.nio.charset.StandardCharsets;
import java.util.Optional;

/**
 * Entry point of the isolated plugin host JVM. Loads exactly one plugin entrypoint, prints READY
 * and executes newline-delimited lifecycle commands until STOP or EOF. It has no access to the
 * host's classes, game state or credentials.
 */
public final class PluginHostMain {
    private PluginHostMain() {
    }

    public static void main(String[] args) {
        if (args.length < 3) {
            System.out.println("ERROR usage: <entrypoint> <id> <version>");
            return;
        }
        String entrypoint = args[0], id = args[1], version = args[2];
        try {
            Class<?> type = Class.forName(entrypoint);
            if (!McAiPlugin.class.isAssignableFrom(type)) {
                throw new IllegalStateException("Entrypoint does not implement McAiPlugin: " + entrypoint);
            }
            Constructor<?> constructor = type.getDeclaredConstructor();
            constructor.setAccessible(true);
            McAiPlugin plugin = (McAiPlugin) constructor.newInstance();
            PluginContext context = new IsolatedContext(id);
            BufferedReader in = new BufferedReader(new InputStreamReader(System.in, StandardCharsets.UTF_8));
            String startedVersion = null;
            System.out.println("READY");
            String line;
            while ((line = in.readLine()) != null) {
                switch (line.trim()) {
                    case "START" -> {
                        if (startedVersion == null) {
                            plugin.onStart(context);
                            startedVersion = version;
                        }
                        System.out.println("STARTED " + startedVersion);
                    }
                    case "STOP" -> {
                        if (startedVersion != null) {
                            plugin.onStop(context);
                            startedVersion = null;
                        }
                        System.out.println("STOPPED");
                        return;
                    }
                    case "PING" -> System.out.println("PONG " + id + "@" + version);
                    default -> System.out.println("ERROR unknown command");
                }
                System.out.flush();
            }
            if (startedVersion != null) {
                plugin.onStop(context);
            }
        } catch (Throwable failure) {
            System.out.println("ERROR " + failure.getClass().getSimpleName() + ": " + failure.getMessage());
            System.out.flush();
        }
    }

    private record IsolatedContext(String pluginId) implements PluginContext {
        @Override
        public <T> void registerService(Class<T> serviceType, T service) {
            // Isolated plugins cannot publish services into the host process.
        }

        @Override
        public <T> Optional<T> findService(Class<T> serviceType) {
            return Optional.empty();
        }
    }
}
