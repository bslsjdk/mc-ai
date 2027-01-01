package io.mcai.task;

import com.google.gson.JsonObject;
import io.geopath3d.api.MovementMode;
import io.geopath3d.api.goal.GoalSpec;
import io.geopath3d.program.ProgramState;
import io.mcai.bridge.protocol.BridgeClient;
import io.mcai.bridge.protocol.BridgeEndpoint;
import io.mcai.bridge.protocol.PlayerState;
import io.mcai.geopath.BridgeWorldStateSource;
import io.mcai.geopath.GeoPathTaskBridgeHost;
import io.mcai.geopath.GeoPathTaskSession;

import java.io.IOException;
import java.nio.file.Path;
import java.util.HashMap;
import java.util.Map;
import java.util.Objects;
import java.util.concurrent.BlockingQueue;
import java.util.concurrent.LinkedBlockingQueue;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicLong;

/** Resident task service: bridge reader + single player_state-driven tick loop + loopback HTTP/MCP. */
public final class TaskServiceMain {
    private static final Object EOF = new Object();
    private static final long IDLE_POLL_MS = 50L;

    private TaskServiceMain() {
    }

    public static void main(String[] args) {
        try {
            int code = run(args);
            if (code != 0) System.exit(code);
        } catch (Exception e) {
            System.err.println("MC_AI_TASK_SERVICE_ERROR " + e);
            System.exit(2);
        }
    }

    static int run(String[] args) throws Exception {
        Map<String, String> opts = parse(args);
        Path bridgeEndpointFile = Path.of(required(opts, "endpoint"));
        Path apiEndpointFile = Path.of(required(opts, "api-endpoint"));
        int maxHistory = Integer.parseInt(opts.getOrDefault("max-history", "32"));
        int maxTasks = Integer.parseInt(opts.getOrDefault("max-tasks", "64"));
        long idemTtl = Long.parseLong(opts.getOrDefault("idempotency-ttl-ms", "600000"));
        long defaultTimeout = Long.parseLong(opts.getOrDefault("default-timeout-ms", "120000"));
        int maxStepTicks = Integer.parseInt(opts.getOrDefault("max-step-ticks", "0"));
        boolean allowTestCommands = "true".equals(opts.get("allow-test-commands"));

        BridgeEndpoint endpoint = BridgeEndpoint.read(bridgeEndpointFile);
        BridgeClient client = BridgeClient.connect(endpoint);
        BridgeWorldStateSource source = new BridgeWorldStateSource();
        // Bounded queue: reader blocks when full (backpressure, no silent message drops).
        BlockingQueue<Object> incoming = new LinkedBlockingQueue<>(4096);
        Thread reader = new Thread(() -> {
            try {
                while (true) {
                    JsonObject msg = client.read();
                    if (msg == null) {
                        incoming.offer(EOF);
                        return;
                    }
                    incoming.put(msg);
                }
            } catch (IOException | RuntimeException e) {
                incoming.offer(EOF);
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
                incoming.offer(EOF);
            }
        }, "mcai-task-bridge-reader");
        reader.setDaemon(true);
        reader.start();

        // Wait for first player_state and world messages to size the local block window.
        PlayerState first = null;
        JsonObject firstPlayerMsg = null;
        long deadline = System.currentTimeMillis() + 30_000L;
        while (first == null && System.currentTimeMillis() < deadline) {
            Object item = incoming.poll(IDLE_POLL_MS, TimeUnit.MILLISECONDS);
            if (item == null) continue;
            if (item == EOF) {
                System.err.println("MC_AI_TASK_SERVICE_ERROR bridge closed before first player_state");
                client.close();
                return 1;
            }
            JsonObject msg = (JsonObject) item;
            String type = msg.has("type") ? msg.get("type").getAsString() : "";
            source.apply(msg);
            if ("player_state".equals(type)) {
                first = PlayerState.from(msg);
                firstPlayerMsg = msg;
            }
        }
        if (first == null) {
            System.err.println("MC_AI_TASK_SERVICE_ERROR no player_state from bridge");
            client.close();
            return 1;
        }
        int bx = (int) Math.floor(first.x());
        int by = (int) Math.floor(first.y());
        int bz = (int) Math.floor(first.z());
        String clientId = client.hello().has("clientId") && client.hello().get("clientId").isJsonPrimitive()
                ? client.hello().get("clientId").getAsString() : "client-" + endpoint.port();
        AtomicLong sessionSeq = new AtomicLong(1);
        String sessionId = "session-" + sessionSeq.get();
        DirectTickHost host = new DirectTickHost(client, source, bx - 16, by - 2, bz - 16,
                bx + 16, by + 2, bz + 16, clientId, sessionId);
        host.applyMessage(firstPlayerMsg);
        java.util.concurrent.atomic.AtomicLong blockReqSeq = new java.util.concurrent.atomic.AtomicLong();
        String pendingBlockReq = "";
        if (host.lastState() != null && host.lastState().controllable()) {
            int px = (int) Math.floor(host.lastState().x());
            int py = (int) Math.floor(host.lastState().y());
            int pz = (int) Math.floor(host.lastState().z());
            host.replaceWindow(px - 16, py - 2, pz - 16, px + 16, py + 2, pz + 16);
            pendingBlockReq = requestBlocks(client, blockReqSeq, px - 16, py - 2, pz - 16, px + 16, py + 2, pz + 16);
        }
        boolean snapshotSeen = false;
        long initialDeadline = System.currentTimeMillis() + 60_000L;
        while (!snapshotSeen) {
            if (System.currentTimeMillis() > initialDeadline) {
                System.err.println("MC_AI_TASK_SERVICE_ERROR no blocks_snapshot after controllable (blocks not ready)");
                client.close();
                return 1;
            }
            Object item = incoming.poll(IDLE_POLL_MS, TimeUnit.MILLISECONDS);
            if (item == null) continue;
            if (item == EOF) {
                System.err.println("MC_AI_TASK_SERVICE_ERROR bridge closed before blocks_snapshot");
                client.close();
                return 1;
            }
            JsonObject msg = (JsonObject) item;
            host.applyMessage(msg);
            String type = msg.has("type") ? msg.get("type").getAsString() : "";
            if ("blocks_error".equals(type)) {
                System.err.println("MC_AI_TASK_SERVICE_BLOCKS_ERROR " + msg);
                pendingBlockReq = "";
            } else if ("blocks_snapshot".equals(type)) {
                String rid = msg.has("requestId") && msg.get("requestId").isJsonPrimitive() ? msg.get("requestId").getAsString() : "";
                if (!pendingBlockReq.isEmpty() && rid.equals(pendingBlockReq)) {
                    snapshotSeen = true;
                    host.setBlocksReady(true);
                    pendingBlockReq = "";
                }
            } else if ("player_state".equals(type)) {
                PlayerState ps = host.lastState();
                if (ps != null && ps.controllable() && pendingBlockReq.isEmpty()) {
                    int px = (int) Math.floor(ps.x());
                    int py = (int) Math.floor(ps.y());
                    int pz = (int) Math.floor(ps.z());
                    host.replaceWindow(px - 16, py - 2, pz - 16, px + 16, py + 2, pz + 16);
                    pendingBlockReq = requestBlocks(client, blockReqSeq, px - 16, py - 2, pz - 16, px + 16, py + 2, pz + 16);
                }
            }
        }
        BlockingQueue<JsonObject> actionOutbox = new LinkedBlockingQueue<>(4096);
        java.util.function.Consumer<JsonObject> actionSender = msg -> {
            if (!actionOutbox.offer(msg)) {
                // Never silently drop a command: surface as ACTION_QUEUE_FULL so the action fails explicitly.
                throw new TaskException(TaskErrorCode.ACTION_QUEUE_FULL, "action outbox full");
            }
        };
        TaskManager manager = new TaskManager(new TaskProgramParser(), host, maxHistory, maxTasks,
                idemTtl, defaultTimeout, maxStepTicks, actionSender);
        BlockingQueue<String> testCommands = new LinkedBlockingQueue<>();
        TaskMcpEndpoint api = new TaskMcpEndpoint(manager, testCommands::offer, allowTestCommands);
        api.start();
        api.writeEndpointFile(apiEndpointFile);
        Runtime.getRuntime().addShutdownHook(new Thread(() -> {
            try {
                manager.shutdown(System.currentTimeMillis());
            } finally {
                api.close();
                try {
                    client.close();
                } catch (IOException ignored) {
                    // best effort
                }
            }
        }, "mcai-task-shutdown"));
        System.out.println("MC_AI_TASK_SERVICE_READY url=" + api.url() + " mcp=" + api.mcpUrl()
                + " rpc=" + api.rpcUrl() + " endpoint=" + apiEndpointFile);
        System.out.flush();

        String lastWorld = host.worldToken();
        String lastDimension = host.dimension();
        boolean bridgeUp = true;
        long lastBlockReqAt = 0L;
        while (bridgeUp) {
            Object item;
            try {
                item = incoming.poll(IDLE_POLL_MS, TimeUnit.MILLISECONDS);
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
                break;
            }
            long now = System.currentTimeMillis();
            String cmd;
            while (bridgeUp && (cmd = testCommands.poll()) != null) {
                try {
                    client.send(BridgeClient.message(cmd));
                } catch (IOException e) {
                    item = EOF;
                    break;
                }
            }
            JsonObject outMsg;
            while (bridgeUp && (outMsg = actionOutbox.poll()) != null) {
                try {
                    client.send(outMsg);
                } catch (IOException e) {
                    item = EOF;
                    break;
                }
            }
            if (item == EOF) {
                manager.onClientDisconnected(now);
                System.err.println("MC_AI_TASK_SERVICE_BRIDGE_DISCONNECTED (HTTP still queryable; no auto reconnect)");
                bridgeUp = false;
                break;
            }
            if (item != null) {
                JsonObject msg = (JsonObject) item;
                host.applyMessage(msg);
                manager.onBridgeMessage(msg, now);
                String type = msg.has("type") ? msg.get("type").getAsString() : "";
                if ("blocks_snapshot".equals(type)) {
                    String rid = msg.has("requestId") && msg.get("requestId").isJsonPrimitive() ? msg.get("requestId").getAsString() : "";
                    if (rid.isEmpty() || rid.equals(pendingBlockReq)) {
                        host.setBlocksReady(true);
                        pendingBlockReq = "";
                    }
                }
                if ("player_state".equals(type)) {
                    PlayerState ps = host.lastState();
                    if (ps != null) {
                        String world = host.worldToken();
                        String dim = host.dimension();
                        boolean worldChanged = !Objects.equals(lastWorld, world);
                        boolean dimChanged = !Objects.equals(lastDimension, dim);
                        if (dimChanged) {
                            lastWorld = world;
                            lastDimension = dim;
                            host.setSessionId("session-" + sessionSeq.incrementAndGet());
                            host.setBlocksReady(false);
                            manager.onDimensionChanged(now);
                            manager.onSessionStarted(host.clientId(), host.sessionId(), host.worldToken(), host.dimension());
                            int px = (int) Math.floor(ps.x());
                            int py = (int) Math.floor(ps.y());
                            int pz = (int) Math.floor(ps.z());
                            host.replaceWindow(px - 16, py - 2, pz - 16, px + 16, py + 2, pz + 16);
                            pendingBlockReq = requestBlocks(client, blockReqSeq, px - 16, py - 2, pz - 16, px + 16, py + 2, pz + 16);
                            lastBlockReqAt = now;
                        } else if (worldChanged) {
                            lastWorld = world;
                            host.setSessionId("session-" + sessionSeq.incrementAndGet());
                            host.setBlocksReady(false);
                            manager.onWorldChanged(now);
                            manager.onSessionStarted(host.clientId(), host.sessionId(), host.worldToken(), host.dimension());
                            int px = (int) Math.floor(ps.x());
                            int py = (int) Math.floor(ps.y());
                            int pz = (int) Math.floor(ps.z());
                            host.replaceWindow(px - 16, py - 2, pz - 16, px + 16, py + 2, pz + 16);
                            pendingBlockReq = requestBlocks(client, blockReqSeq, px - 16, py - 2, pz - 16, px + 16, py + 2, pz + 16);
                            lastBlockReqAt = now;
                        }
                        if (ps.controllable() && !host.blocksReady() && (pendingBlockReq.isEmpty() || now - lastBlockReqAt > 3000L)) {
                            int px = (int) Math.floor(ps.x());
                            int py = (int) Math.floor(ps.y());
                            int pz = (int) Math.floor(ps.z());
                            host.replaceWindow(px - 16, py - 2, pz - 16, px + 16, py + 2, pz + 16);
                            pendingBlockReq = requestBlocks(client, blockReqSeq, px - 16, py - 2, pz - 16, px + 16, py + 2, pz + 16);
                            lastBlockReqAt = now;
                        }
                        // Exactly one session tick per real player_state message.
                        manager.tick(now);
                    }
                } else {
                    // Non-player messages only mutate world source; idle wall-clock check below.
                    manager.checkTimeouts(now);
                }
            } else {
                // Idle: wall-clock deadline check only, never advances the interpreter.
                manager.checkTimeouts(now);
            }
        }
        // Bridge is gone: keep HTTP queryable; no reconnect, no restore. Main waits until terminated.
        Object lock = new Object();
        synchronized (lock) {
            try {
                lock.wait();
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
            }
        }
        api.close();
        return 0;
    }

    private static String requestBlocks(BridgeClient client, java.util.concurrent.atomic.AtomicLong seq,
                                     int minX, int minY, int minZ, int maxX, int maxY, int maxZ) {
        String id = "task-service-blocks-" + seq.incrementAndGet();
        try {
            JsonObject request = BridgeClient.message("request_blocks");
            request.addProperty("requestId", id);
            request.addProperty("minX", minX);
            request.addProperty("minY", minY);
            request.addProperty("minZ", minZ);
            request.addProperty("maxX", maxX);
            request.addProperty("maxY", maxY);
            request.addProperty("maxZ", maxZ);
            client.send(request);
        } catch (IOException e) {
            System.err.println("MC_AI_TASK_SERVICE_REQUEST_BLOCKS_FAILED " + e.getMessage());
        }
        return id;
    }

    private static Map<String, String> parse(String[] args) {
        Map<String, String> out = new HashMap<>();
        for (int i = 0; i < args.length; i++) {
            String a = args[i];
            if (a.startsWith("--")) {
                String key = a.substring(2);
                if (key.contains("=")) {
                    int eq = key.indexOf('=');
                    out.put(key.substring(0, eq), key.substring(eq + 1));
                } else if (i + 1 < args.length && !args[i + 1].startsWith("--")) {
                    out.put(key, args[++i]);
                } else {
                    out.put(key, "true");
                }
            }
        }
        return out;
    }

    private static String required(Map<String, String> opts, String key) {
        String v = opts.get(key);
        if (v == null || v.isBlank()) throw new IllegalArgumentException("missing --" + key);
        return v;
    }

    /** Direct adapter over B's tick-driven GeoPathTaskBridgeHost (Stage 6 interface). */
    static final class DirectTickHost implements TaskManager.TaskHost {
        private GeoPathTaskBridgeHost host;
        private final BridgeClient client;
        private final BridgeWorldStateSource source;
        private final String clientId;
        private String sessionId;
        private volatile boolean blocksReady = true;

        DirectTickHost(BridgeClient client, BridgeWorldStateSource source, int minX, int minY, int minZ,
                       int maxX, int maxY, int maxZ, String clientId, String sessionId) {
            this.client = client;
            this.source = source;
            this.host = new GeoPathTaskBridgeHost(client, source, minX, minY, minZ, maxX, maxY, maxZ, true);
            this.clientId = clientId;
            this.sessionId = sessionId;
        }

        void replaceWindow(int minX, int minY, int minZ, int maxX, int maxY, int maxZ) {
            this.host = new GeoPathTaskBridgeHost(client, source, minX, minY, minZ, maxX, maxY, maxZ, true);
        }

        @Override
        public String note() {
            return host.note();
        }

        void applyMessage(JsonObject msg) {
            host.applyMessage(msg);
        }

        void setSessionId(String sessionId) {
            this.sessionId = sessionId;
        }

        void setBlocksReady(boolean ready) {
            this.blocksReady = ready;
        }

        @Override
        public boolean blocksReady() {
            return blocksReady;
        }

        @Override
        public PlayerState lastState() {
            return host.lastState();
        }

        @Override
        public String clientId() {
            return clientId;
        }

        @Override
        public String sessionId() {
            return sessionId;
        }

        @Override
        public String worldToken() {
            Object id = host.worldIdentity();
            return id == null ? "" : id.toString();
        }

        @Override
        public String dimension() {
            String d = host.worldDimension();
            return d == null ? "" : d;
        }

        @Override
        public GeoPathTaskSession.MoveStatus move(GoalSpec goal, long tick) {
            return host.move(goal, tick);
        }

        @Override
        public GeoPathTaskSession.MoveStatus move(GoalSpec goal, MovementMode mode, long tick) {
            return host.move(goal, mode, tick);
        }

        @Override
        public void lookAt(float yawDegrees, float pitchDegrees) {
            host.lookAt(yawDegrees, pitchDegrees);
        }

        @Override
        public boolean lookSettled(float yawDegrees, float pitchDegrees) {
            return host.lookSettled(yawDegrees, pitchDegrees);
        }

        @Override
        public void releaseInput() {
            host.releaseInput();
        }

        @Override
        public ProgramState state() {
            return host.state();
        }
    }
}
