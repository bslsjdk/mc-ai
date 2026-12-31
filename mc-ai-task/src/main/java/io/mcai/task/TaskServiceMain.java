package io.mcai.task;

import com.google.gson.JsonObject;
import io.mcai.bridge.protocol.BridgeClient;
import io.mcai.bridge.protocol.BridgeEndpoint;
import io.mcai.bridge.protocol.PlayerState;
import io.mcai.geopath.BridgeWorldStateSource;
import io.geopath3d.api.MovementMode;
import io.geopath3d.api.goal.GoalSpec;
import io.geopath3d.program.ProgramState;
import io.mcai.geopath.GeoPathTaskBridgeHost;
import io.mcai.geopath.GeoPathTaskSession;

import java.nio.file.Path;
import java.util.HashMap;
import java.util.Map;

/** Resident task service: one bridge + one tick loop + loopback HTTP/MCP endpoint. */
public final class TaskServiceMain {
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

        BridgeEndpoint endpoint = BridgeEndpoint.read(bridgeEndpointFile);
        BridgeClient client = BridgeClient.connect(endpoint);
        BridgeWorldStateSource source = new BridgeWorldStateSource();
        // Wait for first player_state and world_state to size the local block window.
        PlayerState first = null;
        long deadline = System.currentTimeMillis() + 30_000L;
        Map<String, JsonObject> pending = new HashMap<>();
        while (first == null && System.currentTimeMillis() < deadline) {
            JsonObject msg = client.poll();
            if (msg == null) {
                Thread.sleep(10);
                continue;
            }
            String type = msg.has("type") ? msg.get("type").getAsString() : "";
            if ("world_state".equals(type) || "shape_entry".equals(type) || "blocks_snapshot".equals(type)
                    || "block_delta".equals(type) || "chunk_event".equals(type) || "chunk_state".equals(type)
                    || "resync_begin".equals(type) || "resync_end".equals(type)) {
                source.apply(msg);
            }
            if ("player_state".equals(type)) {
                first = PlayerState.from(msg);
                pending.put("player_state", msg);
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
        DirectTickHost host = new DirectTickHost(client, source, bx - 24, by - 8, bz - 24,
                bx + 24, by + 8, bz + 24);
        if (pending.containsKey("player_state")) {
            host.applyMessage(pending.get("player_state"));
        }
        TaskManager manager = new TaskManager(new TaskProgramParser(), host, maxHistory, maxTasks,
                idemTtl, defaultTimeout, maxStepTicks);
        TaskMcpEndpoint api = new TaskMcpEndpoint(manager);
        api.start();
        api.writeEndpointFile(apiEndpointFile);
        System.out.println("MC_AI_TASK_SERVICE_READY url=" + api.url() + " mcp=" + api.mcpUrl()
                + " rpc=" + api.rpcUrl() + " endpoint=" + apiEndpointFile);
        System.out.flush();

        String lastWorld = host.worldToken();
        String lastDimension = host.dimension();
        boolean wasControllable = true;
        long tickSleepMs = 50L;
        while (true) {
            boolean disconnected = false;
            try {
                JsonObject msg;
                while ((msg = client.poll()) != null) {
                    host.applyMessage(msg);
                    String type = msg.has("type") ? msg.get("type").getAsString() : "";
                    if ("player_state".equals(type)) {
                        PlayerState ps = host.lastState();
                        if (ps != null) {
                            String world = host.worldToken();
                            String dim = host.dimension();
                            if (!java.util.Objects.equals(lastWorld, world)) {
                                lastWorld = world;
                                manager.onWorldChanged(System.currentTimeMillis());
                            }
                            if (!java.util.Objects.equals(lastDimension, dim)) {
                                lastDimension = dim;
                                manager.onDimensionChanged(System.currentTimeMillis());
                            }
                            if (!ps.controllable() && wasControllable) {
                                manager.onPlayerTakeover(System.currentTimeMillis());
                            } else if (ps.controllable() && !wasControllable) {
                                manager.onSessionStarted(host.clientId(), host.sessionId(), world, dim);
                            }
                            wasControllable = ps.controllable();
                        }
                    }
                    manager.tick(System.currentTimeMillis());
                }
            } catch (java.io.IOException e) {
                disconnected = true;
            }
            if (disconnected) {
                manager.onClientDisconnected(System.currentTimeMillis());
                System.err.println("MC_AI_TASK_SERVICE_BRIDGE_DISCONNECTED (HTTP still queryable; no auto reconnect)");
                break;
            }
            long start = System.currentTimeMillis();
            manager.tick(start);
            Thread.sleep(tickSleepMs);
        }
        // Keep service alive for queries after bridge loss; do not auto reconnect or restore tasks.
        Object lock = new Object();
        synchronized (lock) {
            lock.wait();
        }
        return 0;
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
        private final GeoPathTaskBridgeHost host;

        DirectTickHost(BridgeClient client, BridgeWorldStateSource source, int minX, int minY, int minZ,
                       int maxX, int maxY, int maxZ) {
            this.host = new GeoPathTaskBridgeHost(client, source, minX, minY, minZ, maxX, maxY, maxZ, true);
        }

        void applyMessage(JsonObject msg) {
            host.applyMessage(msg);
        }

        @Override
        public PlayerState lastState() {
            return host.lastState();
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
