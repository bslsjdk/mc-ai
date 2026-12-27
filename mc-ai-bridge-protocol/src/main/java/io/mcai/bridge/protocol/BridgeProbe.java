package io.mcai.bridge.protocol;

import com.google.gson.JsonObject;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.HashMap;
import java.util.Locale;
import java.util.Map;

/**
 * Small control-process probe: connects to the agent endpoint, authenticates, verifies ping/pong,
 * waits until the player is in game, tries up to four movement directions (forward/right/back/left)
 * until one moves the real player by at least one block, releases input, then requests a 5x5x5 block
 * region snapshot and an entity snapshot.
 */
public final class BridgeProbe {
    private static final int MOVE_TICKS = 40;
    private static final double MIN_MOVE = 1.0;
    private static final double[][] DIRECTIONS = {{1, 0}, {0, 1}, {-1, 0}, {0, -1}};

    private BridgeProbe() {
    }

    public static void main(String[] args) {
        try {
            int code = run(args);
            if (code != 0) {
                System.exit(code);
            }
        } catch (Exception e) {
            System.err.println("BRIDGE_PROBE_ERROR " + e);
            System.exit(2);
        }
    }

    static int run(String[] args) throws Exception {
        if (args.length < 1) {
            throw new IllegalArgumentException("usage: BridgeProbe <endpoint.json> [timeoutSeconds]");
        }
        Path endpointFile = Path.of(args[0]);
        long deadline = System.currentTimeMillis()
                + (args.length > 1 ? Long.parseLong(args[1]) : 120) * 1000L;
        while (!Files.isRegularFile(endpointFile)) {
            if (System.currentTimeMillis() > deadline) {
                throw new IOException("endpoint file not found: " + endpointFile);
            }
            Thread.sleep(200);
        }
        BridgeEndpoint endpoint = BridgeEndpoint.read(endpointFile);
        System.out.println("BRIDGE_PROBE_ENDPOINT port=" + endpoint.port() + " pid=" + endpoint.pid());
        try (BridgeClient client = BridgeClient.connect(endpoint)) {
            System.out.println("BRIDGE_PROBE_HELLO " + client.hello());
            client.send(BridgeClient.ping("p1"));
            boolean pong = false;
            boolean controllable = false;
            int eligible = 0;
            int attempt = 0;
            int movedTicks = 0;
            boolean moving = false;
            PlayerState start = null;
            PlayerState end = null;
            while (System.currentTimeMillis() < deadline) {
                JsonObject message = client.read();
                if (message == null) {
                    throw new IOException("bridge closed");
                }
                String type = message.has("type") ? message.get("type").getAsString() : "";
                if ("pong".equals(type)) {
                    pong = true;
                    System.out.println("BRIDGE_PROBE_PONG");
                    continue;
                }
                if (!"player_state".equals(type)) {
                    continue;
                }
                PlayerState state = PlayerState.from(message);
                if (!controllable) {
                    if (state.onGround() && state.controllable()) {
                        eligible++;
                        if (eligible >= 10) {
                            controllable = true;
                        }
                    } else {
                        eligible = 0;
                    }
                    continue;
                }
                if (!moving) {
                    if (!state.controllable()) {
                        continue;
                    }
                    if (start == null) {
                        start = state;
                    }
                    movedTicks = 0;
                    moving = true;
                    client.send(BridgeClient.setInput(DIRECTIONS[attempt][0], DIRECTIONS[attempt][1], false));
                    System.out.println("BRIDGE_PROBE_INPUT_ON attempt=" + attempt + " tick=" + state.tick());
                    continue;
                }
                movedTicks++;
                if (movedTicks < MOVE_TICKS) {
                    client.send(BridgeClient.setInput(DIRECTIONS[attempt][0], DIRECTIONS[attempt][1], false));
                    continue;
                }
                client.send(BridgeClient.releaseInput());
                moving = false;
                double dx = state.x() - start.x();
                double dz = state.z() - start.z();
                double horizontal = Math.sqrt(dx * dx + dz * dz);
                System.out.println(String.format(Locale.ROOT,
                        "BRIDGE_PROBE_ATTEMPT attempt=%d horizontal=%.4f", attempt, horizontal));
                if (horizontal >= MIN_MOVE) {
                    end = state;
                    System.out.println("BRIDGE_PROBE_INPUT_OFF tick=" + state.tick());
                    break;
                }
                attempt++;
                start = null;
                if (attempt >= DIRECTIONS.length) {
                    break;
                }
            }
            if (!pong || end == null) {
                System.err.println("BRIDGE_PROBE_FAILED pong=" + pong + " moved=" + (end != null));
                return 1;
            }
            double dx = end.x() - start.x();
            double dy = end.y() - start.y();
            double dz = end.z() - start.z();
            double horizontal = Math.sqrt(dx * dx + dz * dz);
            System.out.println(String.format(Locale.ROOT,
                    "BRIDGE_PROBE_MOVED dx=%.4f dy=%.4f dz=%.4f horizontal=%.4f", dx, dy, dz, horizontal));

            // Wait for the player to be on the ground again (a long fall may still be in progress at
            // the end of the movement window) before requesting the block region around the feet.
            PlayerState grounded = null;
            long groundDeadline = System.currentTimeMillis() + 20000L;
            while (System.currentTimeMillis() < groundDeadline) {
                JsonObject message = client.read();
                if (message == null) {
                    throw new IOException("bridge closed while waiting for ground");
                }
                if ("player_state".equals(message.has("type") ? message.get("type").getAsString() : "")) {
                    PlayerState candidate = PlayerState.from(message);
                    if (candidate.onGround() && candidate.controllable()) {
                        grounded = candidate;
                        break;
                    }
                }
            }
            PlayerState anchor = grounded != null ? grounded : end;
            int bx = (int) Math.floor(anchor.x());
            int by = (int) Math.floor(anchor.y());
            int bz = (int) Math.floor(anchor.z());
            JsonObject request = BridgeClient.message("request_blocks");
            request.addProperty("requestId", "b1");
            request.addProperty("minX", bx - 2);
            request.addProperty("minY", by - 2);
            request.addProperty("minZ", bz - 2);
            request.addProperty("maxX", bx + 2);
            request.addProperty("maxY", by + 2);
            request.addProperty("maxZ", bz + 2);
            client.send(request);
            Map<Integer, Integer> boxCounts = new HashMap<>();
            JsonObject snapshot = null;
            long blockDeadline = System.currentTimeMillis() + 30000L;
            long nextBlockResend = System.currentTimeMillis() + 3000L;
            while (System.currentTimeMillis() < blockDeadline) {
                if (System.currentTimeMillis() >= nextBlockResend) {
                    client.send(request);
                    nextBlockResend = System.currentTimeMillis() + 3000L;
                }
                JsonObject message = client.read();
                if (message == null) {
                    throw new IOException("bridge closed while waiting for blocks");
                }
                String type = message.has("type") ? message.get("type").getAsString() : "";
                if ("shape_entry".equals(type)) {
                    boxCounts.put(message.get("stateId").getAsInt(), message.getAsJsonArray("boxes").size());
                } else if ("blocks_error".equals(type)) {
                    throw new IOException("blocks_error: " + message);
                } else if ("blocks_snapshot".equals(type) && "b1".equals(message.get("requestId").getAsString())) {
                    snapshot = message;
                    break;
                }
            }
            if (snapshot == null) {
                throw new IOException("no blocks_snapshot received");
            }
            int expected = 125;
            int states = snapshot.getAsJsonArray("states").size();
            int loaded = snapshot.get("loadedBlocks").getAsInt();
            long solidShapes = boxCounts.values().stream().filter(n -> n > 0).count();
            String worldToken = snapshot.has("worldToken") ? snapshot.get("worldToken").getAsString() : "";
            String dimension = snapshot.has("dimension") ? snapshot.get("dimension").getAsString() : "";
            long snapshotEnv = snapshot.has("environmentVersion") ? snapshot.get("environmentVersion").getAsLong() : -1;
            int versionedChunks = snapshot.has("chunkVersions") ? snapshot.getAsJsonArray("chunkVersions").size() : 0;
            System.out.println("BRIDGE_PROBE_BLOCKS entries=" + boxCounts.size() + " loadedBlocks=" + loaded
                    + " solidShapes=" + solidShapes + " states=" + states + " worldToken=" + worldToken
                    + " dimension=" + dimension
                    + " environmentVersion=" + snapshotEnv + " versionedChunks=" + versionedChunks);
            if (worldToken.isEmpty() || dimension.isEmpty()) {
                System.err.println("BRIDGE_PROBE_FAILED missing world info in blocks_snapshot");
                return 1;
            }
            if (snapshotEnv < 0 || versionedChunks <= 0) {
                System.err.println("BRIDGE_PROBE_FAILED missing version info in blocks_snapshot");
                return 1;
            }
            if (states != expected || loaded <= 0 || solidShapes <= 0) {
                System.err.println("BRIDGE_PROBE_FAILED block snapshot check failed");
                return 1;
            }
            JsonObject resync = BridgeClient.message("resync");
            resync.addProperty("requestId", "r1");
            client.send(resync);
            JsonObject resyncEnd = null;
            long resyncDeadline = System.currentTimeMillis() + 15000L;
            while (System.currentTimeMillis() < resyncDeadline) {
                JsonObject message = client.read();
                if (message == null) {
                    throw new IOException("bridge closed while waiting for resync");
                }
                if ("resync_end".equals(message.has("type") ? message.get("type").getAsString() : "")
                        && "r1".equals(message.get("requestId").getAsString())) {
                    resyncEnd = message;
                    break;
                }
            }
            if (resyncEnd == null) {
                throw new IOException("no resync_end received");
            }
            long resyncEnv = resyncEnd.get("environmentVersion").getAsLong();
            long resyncEpoch = resyncEnd.get("epoch").getAsLong();
            System.out.println("BRIDGE_PROBE_RESYNC epoch=" + resyncEpoch + " environmentVersion=" + resyncEnv
                    + " reliable=" + resyncEnd.get("reliable").getAsBoolean());
            if (resyncEnv <= snapshotEnv || !resyncEnd.get("reliable").getAsBoolean()) {
                System.err.println("BRIDGE_PROBE_FAILED resync check failed");
                return 1;
            }

            JsonObject entityRequest = BridgeClient.message("request_entities");
            entityRequest.addProperty("requestId", "e1");
            entityRequest.addProperty("radius", 32);
            client.send(entityRequest);
            JsonObject entitySnapshot = null;
            long entityDeadline = System.currentTimeMillis() + 15000L;
            while (System.currentTimeMillis() < entityDeadline) {
                JsonObject message = client.read();
                if (message == null) {
                    throw new IOException("bridge closed while waiting for entities");
                }
                String type = message.has("type") ? message.get("type").getAsString() : "";
                if ("entities_error".equals(type)) {
                    throw new IOException("entities_error: " + message);
                }
                if ("entities_snapshot".equals(type) && "e1".equals(message.get("requestId").getAsString())) {
                    entitySnapshot = message;
                    break;
                }
            }
            if (entitySnapshot == null) {
                throw new IOException("no entities_snapshot received");
            }
            int entityCount = entitySnapshot.getAsJsonArray("entities").size();
            boolean hasPlayer = false;
            for (int i = 0; i < entityCount; i++) {
                if (entitySnapshot.getAsJsonArray("entities").get(i).getAsJsonObject()
                        .get("type").getAsString().endsWith(":player")) {
                    hasPlayer = true;
                }
            }
            System.out.println("BRIDGE_PROBE_ENTITIES count=" + entityCount + " hasPlayer=" + hasPlayer);
            if (entityCount <= 0 || !hasPlayer) {
                System.err.println("BRIDGE_PROBE_FAILED entity snapshot check failed");
                return 1;
            }
            System.out.println("BRIDGE_PROBE_OK");
            return 0;
        }
    }
}
