package io.mcai.core.plugin;

import io.mcai.api.McAiPlugin;
import io.mcai.api.PluginContext;
import io.mcai.api.PluginException;
import io.mcai.api.PluginHostRpc;

import java.io.BufferedReader;
import java.io.InputStreamReader;
import java.nio.charset.StandardCharsets;
import java.io.PrintStream;
import java.util.Optional;
import java.util.concurrent.atomic.AtomicInteger;

/**
 * Entry point of the isolated plugin host JVM. Loads exactly one plugin entrypoint, prints READY
 * and executes newline-delimited lifecycle commands until STOP or EOF. It has no access to the
 * host's classes, game state or credentials; host capabilities are reached only through
 * permission-gated RPC lines on stdin/stdout.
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
            java.lang.reflect.Constructor<?> constructor = type.getDeclaredConstructor();
            constructor.setAccessible(true);
            McAiPlugin plugin = (McAiPlugin) constructor.newInstance();
            BufferedReader in = new BufferedReader(new InputStreamReader(System.in, StandardCharsets.UTF_8));
            IsolatedContext context = new IsolatedContext(id, version, in, System.out);
            String startedVersion = null;
            System.out.println("READY");
            System.out.flush();
            String line;
            while ((line = in.readLine()) != null) {
                if (line.startsWith("RPC_RESULT\t")) {
                    continue;
                }
                switch (line.trim()) {
                    case "START" -> {
                        if (startedVersion == null) {
                            try {
                                plugin.onStart(context);
                            } catch (PluginException failure) {
                                System.out.println("ERROR " + failure.getClass().getSimpleName() + ": " + failure.getMessage());
                                System.out.flush();
                                continue;
                            }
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
                        System.out.flush();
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

    private static final class IsolatedContext implements PluginContext {
        private final String pluginId;
        private final String version;
        private final BufferedReader in;
        private final PrintStream out;
        private final AtomicInteger rpcIds = new AtomicInteger();
        private final PluginHostRpc rpc;

        IsolatedContext(String pluginId, String version, BufferedReader in, PrintStream out) {
            this.pluginId = pluginId;
            this.version = version;
            this.in = in;
            this.out = out;
            this.rpc = this::callHost;
        }

        @Override
        public String pluginId() {
            return pluginId;
        }

        @Override
        public <T> void registerService(Class<T> serviceType, T service) {
            // Isolated plugins cannot publish services into the host process.
        }

        @Override
        public <T> Optional<T> findService(Class<T> serviceType) {
            if (serviceType == PluginHostRpc.class) {
                return Optional.of(serviceType.cast(rpc));
            }
            return Optional.empty();
        }

        private String callHost(String method, String argsJson) {
            if (method == null || method.isBlank()) {
                throw new PluginException(pluginId, "RPC method must not be blank", null);
            }
            String safeArgs = argsJson == null || argsJson.isBlank() ? "{}" : argsJson.replace('\n', ' ').replace('\r', ' ');
            String id = String.valueOf(rpcIds.incrementAndGet());
            out.println("RPC\t" + id + "\t" + method + "\t" + safeArgs);
            out.flush();
            try {
                String line;
                while ((line = in.readLine()) != null) {
                    if (line.startsWith("RPC_RESULT\t")) {
                        String[] parts = line.split("\t", 3);
                        if (parts.length == 3 && parts[1].equals(id)) {
                            return parts[2];
                        }
                        continue;
                    }
                    if (line.trim().equals("STOP")) {
                        throw new PluginException(pluginId, "plugin host stopped during RPC", null);
                    }
                }
            } catch (java.io.IOException failure) {
                throw new PluginException(pluginId, "RPC transport failed: " + failure.getMessage(), failure);
            }
            throw new PluginException(pluginId, "plugin host closed during RPC", null);
        }
    }
}
