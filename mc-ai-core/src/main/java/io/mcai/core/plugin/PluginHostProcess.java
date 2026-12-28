package io.mcai.core.plugin;

import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;
import java.time.Duration;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.concurrent.TimeUnit;

/**
 * Starts an installed plugin in a separate JVM with a bounded heap, direct-memory cap and ready
 * timeout. The child JVM loads only {@code mc-ai-api} plus the plugin's own jars, inherits no
 * host environment variables and communicates through a line-oriented protocol on stdin/stdout.
 *
 * <p>Important: a separate JVM is fault/resource isolation and API-level permission gating via
 * {@link PluginRpcBroker}, NOT a security sandbox. Untrusted plugin code can still access the
 * filesystem, network and native processes with the host user's privileges. See
 * docs/PLUGIN-SECURITY-BOUNDARY.md before running untrusted plugins.
 */
public final class PluginHostProcess implements AutoCloseable {
    private static final Duration STOP_TIMEOUT = Duration.ofSeconds(5);

    private final String pluginId;
    private final Process process;
    private final Thread stdoutReader;
    private final Thread stderrReader;
    private final List<String> childLines = new ArrayList<>();
    private final Object writeLock = new Object();
    private final PluginRpcBroker broker;
    private volatile boolean stopped;
    private volatile boolean stopRequested;

    private PluginHostProcess(String pluginId, Process process, PluginRpcBroker broker) {
        this.pluginId = pluginId;
        this.process = process;
        this.broker = broker;
        this.stdoutReader = new Thread(() -> drain(process.getInputStream(), true), "plugin-" + pluginId + "-out");
        this.stderrReader = new Thread(() -> drain(process.getErrorStream(), false), "plugin-" + pluginId + "-err");
        this.stdoutReader.setDaemon(true);
        this.stderrReader.setDaemon(true);
        this.stdoutReader.start();
        this.stderrReader.start();
    }

    /** Launches a plugin entrypoint in a child JVM; throws when it exits before ready. */
    public static PluginHostProcess start(PluginStore.InstalledPlugin installed, String apiJar, int heapMb, long readyMs)
            throws IOException, InterruptedException {
        return start(installed, apiJar, null, heapMb, readyMs, null);
    }

    /** Launches with an optional extra jar on the child classpath (for host bootstrap classes). */
    public static PluginHostProcess start(PluginStore.InstalledPlugin installed, String apiJar, String bootstrapJar,
                                          int heapMb, long readyMs)
            throws IOException, InterruptedException {
        return start(installed, apiJar, bootstrapJar, heapMb, readyMs, null);
    }

    /** Launches with a permission-gating broker for plugin RPC calls back into the host. */
    public static PluginHostProcess start(PluginStore.InstalledPlugin installed, String apiJar, String bootstrapJar,
                                          int heapMb, long readyMs, PluginRpcBroker broker)
            throws IOException, InterruptedException {
        if (heapMb < 32 || heapMb > 512) {
            throw new IllegalArgumentException("Plugin heap must be between 32 and 512 MB");
        }
        if (apiJar == null || !java.nio.file.Files.isRegularFile(java.nio.file.Path.of(apiJar))) {
            throw new IllegalStateException("mc-ai-api jar is required for isolated plugin host");
        }
        List<String> classpath = new ArrayList<>();
        classpath.add(apiJar);
        if (bootstrapJar != null && java.nio.file.Files.isRegularFile(java.nio.file.Path.of(bootstrapJar))) {
            classpath.add(bootstrapJar);
        }
        for (PluginFile file : installed.manifest().files()) {
            if (file.path().endsWith(".jar")) {
                classpath.add(installed.dir().resolve(file.path()).toAbsolutePath().toString());
            }
        }
        String javaExecutable = java.nio.file.Path.of(System.getProperty("java.home"), "bin", "java").toString();
        List<String> command = new ArrayList<>(List.of(
                javaExecutable, "-Xmx" + heapMb + "m", "-XX:MaxDirectMemorySize=" + heapMb + "m",
                "-cp", String.join(java.io.File.pathSeparator, classpath),
                PluginHostMain.class.getName(),
                installed.manifest().entrypoint(), installed.id(), installed.version()));
        String marker = System.getProperty("mcai.test.marker");
        if (marker != null && !marker.isBlank()) {
            command.add(1, "-Dmcai.test.marker=" + marker);
        }
        ProcessBuilder builder = new ProcessBuilder(command).redirectErrorStream(false);
        // Never inherit host credentials or configuration; untrusted plugin code must not see them.
        builder.environment().clear();
        Process process = builder.start();
        PluginHostProcess host = new PluginHostProcess(installed.id(), process, broker);
        long deadline = System.nanoTime() + TimeUnit.MILLISECONDS.toNanos(readyMs);
        while (System.nanoTime() < deadline) {
            String failure = host.consumeFailure();
            if (!process.isAlive()) {
                host.close();
                throw new IllegalStateException("Plugin '" + installed.id() + "' host exited early: "
                        + host.lastMessage());
            }
            if (failure != null) {
                host.close();
                throw new IllegalStateException("Plugin '" + installed.id() + "' host failed: " + failure);
            }
            if (host.consumeReady()) {
                return host;
            }
            Thread.sleep(20);
        }
        host.close();
        throw new IllegalStateException("Plugin '" + installed.id() + "' host did not become ready in " + readyMs + "ms");
    }

    public String pluginId() {
        return pluginId;
    }

    public boolean alive() {
        return !stopped && process.isAlive();
    }

    /** Sends one line command to the plugin child; returns immediately. */
    public void send(String line) throws IOException {
        if (stopRequested || !alive()) {
            throw new IllegalStateException("Plugin '" + pluginId + "' host is not running");
        }
        writeLine(line);
    }

    private void writeLine(String line) throws IOException {
        synchronized (writeLock) {
            OutputStream out = process.getOutputStream();
            out.write((line + "\n").getBytes(StandardCharsets.UTF_8));
            out.flush();
        }
    }

    public String lastMessage() {
        synchronized (childLines) {
            return childLines.isEmpty() ? "" : childLines.get(childLines.size() - 1);
        }
    }

    private boolean consumeReady() {
        synchronized (childLines) {
            boolean ready = childLines.remove("READY");
            if (ready) {
                childLines.clear();
            }
            return ready;
        }
    }

    private String consumeFailure() {
        synchronized (childLines) {
            for (String line : childLines) {
                if (line.startsWith("ERROR ")) {
                    return line.substring(6);
                }
            }
            return null;
        }
    }

    private void serveRpc(String line) {
        String[] parts = line.split("\t", 4);
        if (parts.length < 4) {
            return;
        }
        String reply;
        if (broker == null) {
            reply = "{\"ok\":false,\"error\":\"DENIED\",\"message\":\"no host RPC broker configured\"}";
        } else {
            reply = broker.handle(parts[2], parts[3]);
        }
        try {
            writeLine("RPC_RESULT\t" + parts[1] + "\t" + reply.replace('\n', ' '));
        } catch (IOException ignored) {
            // child already gone
        }
    }

    private void drain(InputStream in, boolean isStdout) {
        try (java.io.BufferedReader reader = new java.io.BufferedReader(
                new java.io.InputStreamReader(in, StandardCharsets.UTF_8))) {
            String line;
            while ((line = reader.readLine()) != null) {
                if (isStdout && line.startsWith("RPC\t")) {
                    serveRpc(line);
                    continue;
                }
                synchronized (childLines) {
                    childLines.add(line);
                    while (childLines.size() > 64) {
                        childLines.remove(0);
                    }
                }
            }
        } catch (IOException ignored) {
            // child closed the stream
        }
    }

    @Override
    public void close() {
        if (stopped) {
            return;
        }
        stopped = true;
        stopRequested = true;
        if (process.isAlive()) {
            try {
                synchronized (writeLock) {
                    OutputStream out = process.getOutputStream();
                    out.write("STOP\n".getBytes(StandardCharsets.UTF_8));
                    out.flush();
                }
            } catch (IOException ignored) {
                // child already gone
            }
        }
        try {
            if (!process.waitFor(STOP_TIMEOUT.toMillis(), TimeUnit.MILLISECONDS)) {
                process.destroyForcibly();
            }
            process.waitFor(1, TimeUnit.SECONDS);
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
            process.destroyForcibly();
        }
    }

    /** Descriptor of a running isolated process, for the tool surface. */
    public Map<String, Object> status() {
        return Map.of("pluginId", pluginId, "isolated", true, "alive", alive(),
                "heapLimitMb", "bounded-by-host-process", "lastMessage", lastMessage());
    }
}
