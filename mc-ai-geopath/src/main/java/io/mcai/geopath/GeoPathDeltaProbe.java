package io.mcai.geopath;

import com.google.gson.JsonArray;
import com.google.gson.JsonObject;
import io.mcai.bridge.protocol.BridgeClient;
import io.mcai.bridge.protocol.BridgeEndpoint;
import io.mcai.bridge.protocol.PlayerState;

import java.net.SocketTimeoutException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.HashMap;
import java.util.Locale;
import java.util.Map;

/**
 * Real-server probe for block_delta: waits for a controllable player, takes a baseline block
 * snapshot, then verifies the block_delta produced by a server-side setblock matches a fresh
 * request_blocks snapshot, bumps environmentVersion and the chunk versions of the changed chunk
 * and its 8 neighbours.
 */
public final class GeoPathDeltaProbe {
    private GeoPathDeltaProbe() {
    }

    public static void main(String[] args) {
        try {
            int code = run(args);
            if (code != 0) {
                System.exit(code);
            }
        } catch (Exception e) {
            System.err.println("GEO_DELTA_PROBE_ERROR " + e);
            System.exit(2);
        }
    }

    static int run(String[] args) throws Exception {
        if (args.length < 1) {
            throw new IllegalArgumentException("usage: GeoPathDeltaProbe <endpoint.json> [timeoutSeconds]");
        }
        Path endpointFile = Path.of(args[0]);
        long budgetMs = (args.length > 1 ? Long.parseLong(args[1]) : 150) * 1000L;
        long endpointDeadline = System.currentTimeMillis() + budgetMs;
        while (!Files.isRegularFile(endpointFile)) {
            if (System.currentTimeMillis() > endpointDeadline) {
                throw new java.io.IOException("endpoint file not found: " + endpointFile);
            }
            Thread.sleep(200);
        }
        BridgeEndpoint endpoint = BridgeEndpoint.read(endpointFile);
        BridgeWorldStateSource source = new BridgeWorldStateSource();
        try (BridgeClient client = BridgeClient.connect(endpoint)) {
            System.out.println("GEO_DELTA_PROBE_HELLO " + client.hello());
            // Each phase has its own budget: a slow world join must not starve the block_delta,
            // fill and use verification phases.
            PlayerState start = waitForStart(client, source, System.currentTimeMillis() + budgetMs);
            if (start == null) {
                System.err.println("GEO_NAV_PROBE_FAILED player never became controllable");
                return 1;
            }
            long deadline = System.currentTimeMillis() + budgetMs;
            int bx = (int) Math.floor(start.x());
            int by = (int) Math.floor(start.y());
            int bz = (int) Math.floor(start.z());
            int minX = bx - 6, maxX = bx + 6;
            int minY = by - 2, maxY = by + 3;
            int minZ = bz - 6, maxZ = bz + 6;
            JsonObject request = blockRequest("d1", minX, minY, minZ, maxX, maxY, maxZ);
            client.send(request);
            boolean gotSnapshot = false;
            long blockDeadline = System.currentTimeMillis() + 30000L;
            while (System.currentTimeMillis() < blockDeadline) {
                JsonObject message = client.read();
                if (message == null) throw new java.io.IOException("bridge closed while waiting for blocks");
                source.apply(message);
                if ("blocks_snapshot".equals(message.get("type").getAsString())
                        && "d1".equals(message.get("requestId").getAsString())) {
                    gotSnapshot = true;
                    break;
                }
            }
            if (!gotSnapshot) {
                System.err.println("GEO_NAV_PROBE_FAILED no blocks_snapshot");
                return 1;
            }
            int targetX = bx + 2, targetY = by, targetZ = bz;
            long env0 = source.environmentVersion();
            Map<String, Long> baselineChunks = new HashMap<>();
            int targetCx = targetX >> 4, targetCz = targetZ >> 4;
            for (int dx = -1; dx <= 1; dx++) {
                for (int dz = -1; dz <= 1; dz++) {
                    int cx = targetCx + dx, cz = targetCz + dz;
                    baselineChunks.put(cx + "," + cz, source.chunkVersion(cx * 16, cz * 16));
                }
            }
            System.out.println("GEO_DELTA_TARGET " + targetX + " " + targetY + " " + targetZ);
            System.out.println("GEO_DELTA_BASELINE env=" + env0 + " chunk=" + targetCx + "," + targetCz);
            System.out.println("GEO_DELTA_READY");
            boolean deltaSeen = false;
            Integer deltaStateId = null;
            long deltaEnv = -1;
            JsonObject verify = null;
            while (System.currentTimeMillis() < deadline) {
                JsonObject message = client.read();
                if (message == null) throw new java.io.IOException("bridge closed while waiting for delta");
                source.apply(message);
                String type = message.get("type").getAsString();
                if ("block_delta".equals(type)) {
                    JsonArray pos = message.getAsJsonArray("pos");
                    int x = pos.get(0).getAsInt(), y = pos.get(1).getAsInt(), z = pos.get(2).getAsInt();
                    int stateId = message.get("stateId").getAsInt();
                    deltaEnv = message.has("environmentVersion")
                            ? message.get("environmentVersion").getAsLong() : -1;
                    System.out.println(String.format(Locale.ROOT,
                            "GEO_NAV_PROBE_DELTA pos=%d,%d,%d stateId=%d env=%d", x, y, z, stateId, deltaEnv));
                    if (x == targetX && y == targetY && z == targetZ && !deltaSeen) {
                        deltaSeen = true;
                        deltaStateId = stateId;
                        verify = blockRequest("d2", minX, minY, minZ, maxX, maxY, maxZ);
                        client.send(verify);
                    }
                } else if ("blocks_snapshot".equals(type) && deltaSeen
                        && "d2".equals(message.get("requestId").getAsString())) {
                    JsonArray states = message.getAsJsonArray("states");
                    int sizeX = message.get("sizeX").getAsInt();
                    int sizeY = message.get("sizeY").getAsInt();
                    int sizeZ = message.get("sizeZ").getAsInt();
                    int snapMinX = message.get("minX").getAsInt();
                    int snapMinY = message.get("minY").getAsInt();
                    int snapMinZ = message.get("minZ").getAsInt();
                    int index = ((targetY - snapMinY) * sizeZ + (targetZ - snapMinZ)) * sizeX
                            + (targetX - snapMinX);
                    int snapshotState = states.get(index).getAsInt();
                    long envNow = source.environmentVersion();
                    boolean stateMatches = deltaStateId != null && snapshotState == deltaStateId;
                    boolean envBumped = envNow > env0;
                    int bumped = 0;
                    StringBuilder chunkDetail = new StringBuilder();
                    for (Map.Entry<String, Long> entry : baselineChunks.entrySet()) {
                        String[] parts = entry.getKey().split(",");
                        int cx = Integer.parseInt(parts[0]);
                        int cz = Integer.parseInt(parts[1]);
                        long now = source.chunkVersion(cx * 16, cz * 16);
                        if (now > entry.getValue()) bumped++;
                        chunkDetail.append(entry.getKey()).append(':')
                                .append(entry.getValue()).append("->").append(now).append(' ');
                    }
                    System.out.println(String.format(Locale.ROOT,
                            "GEO_NAV_PROBE_DELTA_VERIFY stateMatches=%s snapshotState=%d deltaState=%s blockId=%s env=%d->%d bumpedChunks=%d %s",
                            stateMatches, snapshotState, deltaStateId,
                            source.blockIdAt(targetX, targetY, targetZ), env0, envNow, bumped, chunkDetail));
                    boolean ok = stateMatches && envBumped && bumped >= 9;
                    if (ok) {
                        System.out.println("GEO_NAV_PROBE_DELTA_OK");
                        System.out.flush();
                        int fillMinX = bx - 5, fillMinZ = bz + 2, fillMaxX = bx - 2, fillMaxZ = bz + 5;
                        int fillY = by - 1;
                        System.out.println("GEO_DELTA_FILL_TARGET " + fillMinX + " " + fillY + " " + fillMinZ
                                + " " + fillMaxX + " " + fillY + " " + fillMaxZ);
                        System.out.flush();
                        long fillEnv = envNow;
                        int fillDeltas = 0;
                        long fillDeadline = System.currentTimeMillis() + 20000L;
                        while (System.currentTimeMillis() < fillDeadline) {
                            JsonObject fillMessage = client.read();
                            if (fillMessage == null) {
                                throw new java.io.IOException("bridge closed while waiting for fill deltas");
                            }
                            source.apply(fillMessage);
                            if ("block_delta".equals(fillMessage.get("type").getAsString())) {
                                JsonArray fpos = fillMessage.getAsJsonArray("pos");
                                int fx = fpos.get(0).getAsInt(), fy = fpos.get(1).getAsInt(), fz = fpos.get(2).getAsInt();
                                if (fx >= fillMinX && fx <= fillMaxX && fy == fillY && fz >= fillMinZ && fz <= fillMaxZ) {
                                    fillDeltas++;
                                }
                            }
                            if (fillDeltas >= 2) {
                                break;
                            }
                        }
                        long fillEnvNow = source.environmentVersion();
                        System.out.println(String.format(Locale.ROOT,
                                "GEO_NAV_PROBE_FILL_VERIFY deltas=%d env=%d->%d", fillDeltas, fillEnv, fillEnvNow));
                        if (fillDeltas >= 2 && fillEnvNow > fillEnv) {
                            System.out.println("GEO_NAV_PROBE_FILL_OK");
                            System.out.flush();
                            int useX = bx + 3, useY = by - 1, useZ = bz;
                            JsonObject use = BridgeClient.message("action_use");
                            use.addProperty("hand", "main");
                            use.addProperty("x", useX);
                            use.addProperty("y", useY);
                            use.addProperty("z", useZ);
                            use.addProperty("face", "up");
                            use.addProperty("u", 0.5);
                            use.addProperty("v", 0.5);
                            client.send(use);
                            System.out.println("GEO_DELTA_USE_TARGET " + useX + " " + (useY + 1) + " " + useZ);
                            System.out.flush();
                            long useEnv = source.environmentVersion();
                            long useDeadline = System.currentTimeMillis() + 10000L;
                            boolean placed = false;
                            while (System.currentTimeMillis() < useDeadline) {
                                JsonObject useMessage;
                                try {
                                    useMessage = client.read();
                                } catch (SocketTimeoutException timeout) {
                                    continue;
                                }
                                if (useMessage == null) {
                                    throw new java.io.IOException("bridge closed while waiting for use result");
                                }
                                source.apply(useMessage);
                                if ("block_delta".equals(useMessage.get("type").getAsString())) {
                                    JsonArray upos = useMessage.getAsJsonArray("pos");
                                    int ux = upos.get(0).getAsInt(), uy = upos.get(1).getAsInt(), uz = upos.get(2).getAsInt();
                                    if (ux == useX && uy == useY + 1 && uz == useZ) {
                                        placed = true;
                                        break;
                                    }
                                }
                            }
                            System.out.println("GEO_NAV_PROBE_USE_VERIFY placed=" + placed
                                    + " env=" + useEnv + "->" + source.environmentVersion());
                            if (placed && source.environmentVersion() > useEnv) {
                                System.out.println("GEO_NAV_PROBE_USE_OK");
                                System.out.println("GEO_NAV_PROBE_OK");
                                return 0;
                            }
                            System.err.println("GEO_NAV_PROBE_FAILED action_use not verified");
                            return 1;
                        }
                        System.err.println("GEO_NAV_PROBE_FAILED fill deltas missing");
                        return 1;
                    }
                    System.err.println("GEO_NAV_PROBE_FAILED delta verification failed");
                    return 1;
                }
            }
            System.err.println("GEO_NAV_PROBE_FAILED no block_delta for target within timeout");
            return 1;
        }
    }

    private static JsonObject blockRequest(String requestId, int minX, int minY, int minZ,
                                           int maxX, int maxY, int maxZ) {
        JsonObject request = BridgeClient.message("request_blocks");
        request.addProperty("requestId", requestId);
        request.addProperty("minX", minX);
        request.addProperty("minY", minY);
        request.addProperty("minZ", minZ);
        request.addProperty("maxX", maxX);
        request.addProperty("maxY", maxY);
        request.addProperty("maxZ", maxZ);
        return request;
    }

    private static PlayerState waitForStart(BridgeClient client, BridgeWorldStateSource source,
                                            long deadline) throws Exception {
        PlayerState start = null;
        int eligible = 0;
        while (System.currentTimeMillis() < deadline) {
            JsonObject message;
            try {
                message = client.read();
            } catch (SocketTimeoutException timeout) {
                // Client may still be joining the dedicated server; keep waiting until the deadline.
                continue;
            }
            if (message == null) throw new java.io.IOException("bridge closed");
            source.apply(message);
            if ("player_state".equals(message.get("type").getAsString())) {
                PlayerState state = PlayerState.from(message);
                if (state.onGround() && state.controllable()) {
                    eligible++;
                    if (eligible >= 10) {
                        start = state;
                        break;
                    }
                } else {
                    eligible = 0;
                }
            }
        }
        return start;
    }
}
