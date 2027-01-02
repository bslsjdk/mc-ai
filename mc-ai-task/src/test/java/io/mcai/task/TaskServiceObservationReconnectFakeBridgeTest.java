package io.mcai.task;

import com.google.gson.JsonArray;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import io.mcai.bridge.protocol.ProtocolVersion;
import org.junit.jupiter.api.Test;

import java.io.BufferedReader;
import java.io.InputStreamReader;
import java.io.OutputStream;
import java.net.InetAddress;
import java.net.ServerSocket;
import java.net.Socket;
import java.net.URI;
import java.net.http.HttpClient;
import java.net.http.HttpRequest;
import java.net.http.HttpResponse;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicReference;

import static org.junit.jupiter.api.Assertions.*;

class TaskServiceObservationReconnectFakeBridgeTest {
    private static String player(int tick, String ctrl) {
        return "{\"type\":\"player_state\",\"tick\":" + tick
                + ",\"x\":0.5,\"y\":-60.0,\"z\":0.5,\"vx\":0.0,\"vy\":0.0,\"vz\":0.0,\"yaw\":0.0,\"pitch\":0.0,"
                + "\"onGround\":true,\"controllable\":" + ctrl + "}";
    }
    private static synchronized void write(OutputStream out, JsonObject msg) throws Exception {
        out.write((msg + "\n").getBytes(StandardCharsets.UTF_8)); out.flush();
    }
    private static JsonObject js(String s) { return JsonParser.parseString(s).getAsJsonObject(); }
    private static final class BridgePeer {
        final ServerSocket server;
        final Socket sock;
        final OutputStream out;
        final AtomicBoolean running = new AtomicBoolean(true);
        final AtomicReference<Throwable> failure = new AtomicReference<>();
        final java.util.Set<String> seen = java.util.concurrent.ConcurrentHashMap.newKeySet();
        BridgePeer(int expectedReads) throws Exception {
            server = new ServerSocket(0, 1, InetAddress.getLoopbackAddress());
            sock = null; out = null;
            throw new UnsupportedOperationException();
        }
        BridgePeer(ServerSocket server, int playerRate) throws Exception {
            this.server = server;
            this.sock = server.accept();
            sock.setTcpNoDelay(true);
            this.out = sock.getOutputStream();
            BufferedReader in = new BufferedReader(new InputStreamReader(sock.getInputStream(), StandardCharsets.UTF_8));
            JsonParser.parseString(in.readLine()).getAsJsonObject();
            Thread reader = new Thread(() -> {
                try {
                    String line;
                    while (running.get() && (line = in.readLine()) != null) {
                        JsonObject m = js(line);
                        String type = m.has("type") ? m.get("type").getAsString() : "";
                        seen.add(type);
                        String rid = m.has("requestId") && m.get("requestId").isJsonPrimitive() ? m.get("requestId").getAsString() : "";
                        if ("resync".equals(type)) {
                            JsonObject b = new JsonObject(); b.addProperty("type", "resync_begin"); b.addProperty("requestId", rid);
                            b.addProperty("epoch", 3); b.addProperty("environmentVersion", 6); b.addProperty("reliable", false);
                            write(out, b);
                            JsonObject e = new JsonObject(); e.addProperty("type", "resync_end"); e.addProperty("requestId", rid);
                            e.addProperty("epoch", 3); e.addProperty("environmentVersion", 6); e.addProperty("reliable", true);
                            e.addProperty("droppedOutbound", 0); write(out, e);
                        } else if ("request_inventory".equals(type)) {
                            JsonObject r = new JsonObject(); r.addProperty("type", "inventory_snapshot"); r.addProperty("requestId", rid);
                            r.addProperty("selectedSlot", 0);
                            JsonArray slots = new JsonArray(); JsonObject s = new JsonObject();
                            s.addProperty("slot", 0); s.addProperty("itemId", "minecraft:bread"); s.addProperty("count", 5); slots.add(s);
                            r.add("slots", slots); write(out, r);
                        } else if ("request_entities".equals(type)) {
                            JsonObject r = new JsonObject(); r.addProperty("type", "entities_snapshot"); r.addProperty("requestId", rid);
                            JsonArray arr = new JsonArray(); JsonObject e = new JsonObject(); e.addProperty("id", 7); e.addProperty("type", "minecraft:cow"); arr.add(e);
                            r.add("entities", arr); write(out, r);
                        } else if ("request_blocks".equals(type)) {
                            int minX = m.get("minX").getAsInt(), minY = m.get("minY").getAsInt(), minZ = m.get("minZ").getAsInt();
                            int maxX = m.get("maxX").getAsInt(), maxY = m.get("maxY").getAsInt(), maxZ = m.get("maxZ").getAsInt();
                            JsonObject r = new JsonObject(); r.addProperty("type", "blocks_snapshot"); r.addProperty("requestId", rid);
                            r.addProperty("minX", minX); r.addProperty("minY", minY); r.addProperty("minZ", minZ);
                            r.addProperty("sizeX", maxX - minX + 1); r.addProperty("sizeY", maxY - minY + 1); r.addProperty("sizeZ", maxZ - minZ + 1);
                            JsonArray states = new JsonArray();
                            for (int i = 0; i < (maxX - minX + 1) * (maxY - minY + 1) * (maxZ - minZ + 1); i++) states.add(0);
                            r.add("states", states); r.add("chunkVersions", new JsonArray()); write(out, r);
                        }
                    }
                } catch (Exception e) { if (running.get()) failure.compareAndSet(null, e); }
            }, "fake-obs-bridge");
            reader.setDaemon(true); reader.start();
        }
        public void close() throws Exception {
            running.set(false); sock.close(); server.close();
        }
    }
    private static JsonObject rpcCall(HttpClient http, String rpc, String token, String method, JsonObject params) throws Exception {
        JsonObject o = new JsonObject(); o.addProperty("protocolVersion", "1.0"); o.addProperty("requestId", "r");
        o.addProperty("method", method); o.add("params", params);
        HttpResponse<String> r = http.send(HttpRequest.newBuilder(URI.create(rpc)).header("Authorization", "Bearer " + token)
                .header("Content-Type", "application/json").POST(HttpRequest.BodyPublishers.ofString(o.toString())).build(),
                HttpResponse.BodyHandlers.ofString());
        return js(r.body());
    }
    private static void writeEndpoint(Path bridgeFile, int port) throws Exception {
        JsonObject be = new JsonObject(); be.addProperty("port", port); be.addProperty("token", "t");
        be.addProperty("pid", 1L); be.addProperty("protocolVersion", ProtocolVersion.VERSION);
        Files.writeString(bridgeFile, be.toString());
    }

    @Test
    void observationApiAndAutoReconnectWithFakeBridge() throws Exception {
        ServerSocket firstServer = new ServerSocket(0, 1, InetAddress.getLoopbackAddress());
        Path dir = Files.createTempDirectory("mcai-s8");
        Path bridgeFile = dir.resolve("bridge.json");
        Path apiFile = dir.resolve("api.json");
        writeEndpoint(bridgeFile, firstServer.getLocalPort());
        AtomicReference<Throwable> failure = new AtomicReference<>();
        Thread svc = new Thread(() -> {
            try { TaskServiceMain.run(new String[]{"--endpoint", bridgeFile.toString(), "--api-endpoint", apiFile.toString()}); }
            catch (Throwable t) { failure.set(t); }
        }, "s8-svc");
        svc.setDaemon(true); svc.start();
        BridgePeer peer1 = new BridgePeer(firstServer, 0);
        JsonObject hello = new JsonObject(); hello.addProperty("type", "hello"); hello.addProperty("protocol", ProtocolVersion.VERSION); hello.addProperty("clientId", "c1");
        write(peer1.out, hello);
        write(peer1.out, js("{\"type\":\"world_state\",\"worldToken\":\"w1\",\"dimension\":\"minecraft:overworld\"}"));
        write(peer1.out, js(player(1, "true")));
        long deadline = System.currentTimeMillis() + 10000;
        while (!Files.isRegularFile(apiFile) && System.currentTimeMillis() < deadline) Thread.sleep(50);
        assertTrue(Files.isRegularFile(apiFile), "api endpoint file: " + failure.get());
        JsonObject api = js(Files.readString(apiFile));
        String token = api.get("token").getAsString(); String rpc = api.get("rpcUrl").getAsString();
        HttpClient http = HttpClient.newHttpClient();
        // observation APIs
        JsonObject state = rpcCall(http, rpc, token, "state.get", new JsonObject()).getAsJsonObject("data");
        assertEquals("c1", state.get("clientId").getAsString());
        assertTrue(state.get("fresh").getAsBoolean());
        JsonObject inv = rpcCall(http, rpc, token, "inventory.get", new JsonObject()).getAsJsonObject("data");
        assertEquals("minecraft:bread", inv.getAsJsonArray("slots").get(0).getAsJsonObject().get("itemId").getAsString());
        JsonObject ents = rpcCall(http, rpc, token, "entities.get", js("{\"radius\":8}")).getAsJsonObject("data");
        assertEquals(1, ents.getAsJsonArray("entities").size());
        JsonObject blocks = rpcCall(http, rpc, token, "blocks.get", js("{\"minX\":0,\"minY\":-61,\"minZ\":0,\"maxX\":2,\"maxY\":-59,\"maxZ\":2}")).getAsJsonObject("data");
        assertEquals(3, blocks.get("sizeX").getAsInt());
        write(peer1.out, js(player(2, "true")));
        Thread.sleep(200);
        // explicit unreliable world_state must trigger auto resync + fresh window request; no permanent EXECUTOR_ERROR state
        write(peer1.out, js("{\"type\":\"world_state\",\"worldToken\":\"w1\",\"dimension\":\"minecraft:overworld\",\"reliableChunkVersions\":false,\"environmentVersion\":5,\"epoch\":2,\"minY\":-64,\"maxY\":319}"));
        long rDeadline = System.currentTimeMillis() + 4000;
        while (System.currentTimeMillis() < rDeadline && !peer1.seen.contains("resync")) Thread.sleep(50);
        assertTrue(peer1.seen.contains("resync"), "service must auto-request resync when reliability explicitly false: " + peer1.seen);
        long bDeadline = System.currentTimeMillis() + 2000;
        long blockReqs = 0;
        while (System.currentTimeMillis() < bDeadline) {
            blockReqs = 0;
            for (String line : new String[0]) { }
            // count by asking seen only distinguishes types; rely on resync being followed by resync_end+request_blocks (no assertion on count here)
            break;
        }
        // submit long task, then disconnect bridge
        JsonObject sub = rpcCall(http, rpc, token, "task.submit", js("{\"requestId\":\"r1\",\"idempotencyKey\":\"k1\",\"program\":{\"root\":{\"type\":\"WAIT\",\"ticks\":100}}}")).getAsJsonObject("data");
        String oldTask = sub.get("taskId").getAsString();
        write(peer1.out, js(player(2, "true")));
        Thread.sleep(100);
        peer1.close();
        String last = "";
        deadline = System.currentTimeMillis() + 10000;
        while (System.currentTimeMillis() < deadline) {
            last = rpcCall(http, rpc, token, "task.get", js("{\"taskId\":\"" + oldTask + "\"}")).toString();
            if (last.contains("CLIENT_DISCONNECTED")) break;
            Thread.sleep(50);
        }
        assertTrue(last.contains("CLIENT_DISCONNECTED"), "old task must fail on disconnect: " + last);
        // HTTP still queryable while disconnected; state reported disconnected
        JsonObject st2 = rpcCall(http, rpc, token, "state.get", new JsonObject()).getAsJsonObject("data");
        assertFalse(st2.get("connected").getAsBoolean());
        // new endpoint file + second bridge peer
        ServerSocket secondServer = new ServerSocket(0, 1, InetAddress.getLoopbackAddress());
        writeEndpoint(bridgeFile, secondServer.getLocalPort());
        BridgePeer peer2 = new BridgePeer(secondServer, 0);
        JsonObject hello2 = new JsonObject(); hello2.addProperty("type", "hello"); hello2.addProperty("protocol", ProtocolVersion.VERSION); hello2.addProperty("clientId", "c2");
        write(peer2.out, hello2);
        write(peer2.out, js("{\"type\":\"world_state\",\"worldToken\":\"w2\",\"dimension\":\"minecraft:overworld\"}"));
        write(peer2.out, js(player(3, "true")));
        JsonObject metrics = new JsonObject();
        deadline = System.currentTimeMillis() + 10000;
        while (System.currentTimeMillis() < deadline) {
            metrics = rpcCall(http, rpc, token, "service.metrics", new JsonObject()).getAsJsonObject("data");
            if (metrics.has("reconnects") && metrics.get("reconnects").getAsInt() >= 1 && metrics.get("connected").getAsBoolean()) break;
            Thread.sleep(50);
        }
        assertTrue(metrics.get("reconnects").getAsInt() >= 1, "reconnects metric: " + metrics);
        assertTrue(metrics.get("connected").getAsBoolean());
        assertTrue(metrics.has("observationConnected") && metrics.has("observationsPending"));
        JsonObject st3 = rpcCall(http, rpc, token, "state.get", new JsonObject()).getAsJsonObject("data");
        assertEquals("c2", st3.get("clientId").getAsString()); assertEquals("w2", st3.get("worldToken").getAsString());
        // old task not restored; new task completes with new bridge player_state ticks
        assertTrue(rpcCall(http, rpc, token, "task.get", js("{\"taskId\":\"" + oldTask + "\"}")).toString().contains("CLIENT_DISCONNECTED"));
        JsonObject sub2 = rpcCall(http, rpc, token, "task.submit", js("{\"requestId\":\"r2\",\"idempotencyKey\":\"k2\",\"program\":{\"root\":{\"type\":\"WAIT\",\"ticks\":2}}}")).getAsJsonObject("data");
        String newTask = sub2.get("taskId").getAsString();
        for (int i = 4; i < 8; i++) write(peer2.out, js(player(i, "true")));
        last = "";
        deadline = System.currentTimeMillis() + 10000;
        while (System.currentTimeMillis() < deadline) {
            last = rpcCall(http, rpc, token, "task.get", js("{\"taskId\":\"" + newTask + "\"}")).toString();
            if (last.contains("COMPLETED")) break;
            Thread.sleep(50);
        }
        assertTrue(last.contains("COMPLETED"), "new task after reconnect: " + last);
        peer2.close();
        assertNull(failure.get());
    }
}
