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
 * waits until the player is in game, sends forward input for 40 ticks, releases it and checks that
 * the real player position moved horizontally.
 */
public final class BridgeProbe {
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
            int eligible = 0;
            int movedTicks = 0;
            PlayerState start = null;
            PlayerState end = null;
            while (System.currentTimeMillis() < deadline) {
                JsonObject message = client.read();
                if (message == null) {
                    throw new IOException("bridge closed");
                }
                String type = message.has("type") ? message.get("type").getAsString() : "";
                switch (type) {
                    case "pong" -> {
                        pong = true;
                        System.out.println("BRIDGE_PROBE_PONG");
                    }
                    case "player_state" -> {
                        PlayerState state = PlayerState.from(message);
                        if (start == null) {
                            if (state.onGround() && state.controllable()) {
                                eligible++;
                                if (eligible >= 10) {
                                    start = state;
                                    client.send(BridgeClient.setInput(1.0, 0.0, false));
                                    System.out.println("BRIDGE_PROBE_INPUT_ON tick=" + state.tick());
                                }
                            }
                        } else if (movedTicks < 40) {
                            double distX = state.x() - start.x();
                            double distZ = state.z() - start.z();
                            boolean startedMoving = movedTicks > 0
                                    || (distX * distX + distZ * distZ) > 0.05 * 0.05;
                            if (startedMoving) {
                                movedTicks++;
                                if (movedTicks >= 40) {
                                    client.send(BridgeClient.releaseInput());
                                    end = state;
                                    System.out.println("BRIDGE_PROBE_INPUT_OFF tick=" + state.tick());
                                    break;
                                }
                            }
                            // Keep the input command flowing until movement is observed.
                            client.send(BridgeClient.setInput(1.0, 0.0, false));
                        }
                    }
                    default -> {
                    }
                }
                if (end != null) {
                    break;
                }
            }
            if (!pong || start == null || end == null) {
                System.err.println("BRIDGE_PROBE_FAILED pong=" + pong + " start=" + (start != null)
                        + " end=" + (end != null));
                return 1;
            }
            double dx = end.x() - start.x();
            double dy = end.y() - start.y();
            double dz = end.z() - start.z();
            double horizontal = Math.sqrt(dx * dx + dz * dz);
            System.out.println(String.format(Locale.ROOT,
                    "BRIDGE_PROBE_MOVED dx=%.4f dy=%.4f dz=%.4f horizontal=%.4f", dx, dy, dz, horizontal));
            if (horizontal < 1.0) {
                System.err.println("BRIDGE_PROBE_FAILED player did not move enough");
                return 1;
            }
            int bx = (int) Math.floor(end.x());
            int by = (int) Math.floor(end.y());
            int bz = (int) Math.floor(end.z());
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
                    // Idempotent retry in case the first request raced with a tick/screen transition.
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
            int minY = snapshot.has("minY") ? snapshot.get("minY").getAsInt() : 0;
            int maxY = snapshot.has("maxY") ? snapshot.get("maxY").getAsInt() : 0;
            System.out.println("BRIDGE_PROBE_BLOCKS entries=" + boxCounts.size() + " loadedBlocks=" + loaded
                    + " solidShapes=" + solidShapes + " states=" + states + " worldToken=" + worldToken
                    + " dimension=" + dimension + " minY=" + minY + " maxY=" + maxY);
            if (worldToken.isEmpty() || dimension.isEmpty() || maxY <= minY) {
                System.err.println("BRIDGE_PROBE_FAILED missing world info in blocks_snapshot");
                return 1;
            }
            if (states != expected || loaded <= 0 || solidShapes <= 0) {
                System.err.println("BRIDGE_PROBE_FAILED block snapshot check failed");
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
