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
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicReference;

import static org.junit.jupiter.api.Assertions.*;

/** Real TaskServiceMain main-loop + fake bridge socket: five action nodes with real snapshot verification. */
class TaskServiceActionFakeBridgeTest {
    private static String player(int tick) {
        return "{\"type\":\"player_state\",\"tick\":" + tick
                + ",\"x\":0.5,\"y\":-60.0,\"z\":0.5,\"vx\":0.0,\"vy\":0.0,\"vz\":0.0,\"yaw\":0.0,\"pitch\":0.0,"
                + "\"onGround\":true,\"controllable\":true}";
    }

    @Test
    void fiveActionNodesThroughRealServiceAndFakeBridge() throws Exception {
        ServerSocket server = new ServerSocket(0, 1, InetAddress.getLoopbackAddress());
        Path dir = Files.createTempDirectory("mcai-s7-e2e");
        Path bridgeFile = dir.resolve("bridge.json");
        Path apiFile = dir.resolve("api.json");
        JsonObject be = new JsonObject();
        be.addProperty("port", server.getLocalPort()); be.addProperty("token", "t"); be.addProperty("pid", 1L);
        be.addProperty("protocolVersion", ProtocolVersion.VERSION);
        Files.writeString(bridgeFile, be.toString());
        AtomicReference<Throwable> failure = new AtomicReference<>();
        Thread svc = new Thread(() -> {
            try { TaskServiceMain.run(new String[]{"--endpoint", bridgeFile.toString(), "--api-endpoint", apiFile.toString()}); }
            catch (Throwable t) { failure.set(t); }
        }, "svc-action-test");
        svc.setDaemon(true);
        svc.start();
        Socket sock = server.accept();
        sock.setTcpNoDelay(true);
        BufferedReader in = new BufferedReader(new InputStreamReader(sock.getInputStream(), StandardCharsets.UTF_8));
        OutputStream out = sock.getOutputStream();
        JsonParser.parseString(in.readLine()).getAsJsonObject();
        JsonObject hello = new JsonObject();
        hello.addProperty("type", "hello"); hello.addProperty("protocol", ProtocolVersion.VERSION); hello.addProperty("clientId", "fake");
        write(out, hello);
        write(out, JsonParser.parseString("{\"type\":\"world_state\",\"worldToken\":\"w1\",\"dimension\":\"minecraft:overworld\"}").getAsJsonObject());
        write(out, JsonParser.parseString(player(1)).getAsJsonObject());
        // Fake client state; auto-respond on bridge reader thread.
        Map<String, Object> state = new HashMap<>();
        state.put("selected", 0);
        state.put("breakDone", false);
        state.put("placeTarget", null);
        state.put("bread", 1);
        state.put("bucket", 1);
        state.put("milk", 0);
        state.put("shapeSent", false);
        AtomicBoolean running = new AtomicBoolean(true);
        Thread bridge = new Thread(() -> {
            try {
                String line;
                while (running.get() && (line = in.readLine()) != null) {
                    JsonObject m = JsonParser.parseString(line).getAsJsonObject();
                    String type = m.has("type") ? m.get("type").getAsString() : "";
                    String rid = m.has("requestId") && m.get("requestId").isJsonPrimitive() ? m.get("requestId").getAsString() : "";
                    synchronized (state) {
                        switch (type) {
                            case "request_blocks" -> {
                                int minX = m.get("minX").getAsInt(), minY = m.get("minY").getAsInt(), minZ = m.get("minZ").getAsInt();
                                int maxX = m.get("maxX").getAsInt(), maxY = m.get("maxY").getAsInt(), maxZ = m.get("maxZ").getAsInt();
                                JsonObject snap = new JsonObject();
                                snap.addProperty("type", "blocks_snapshot"); snap.addProperty("requestId", rid);
                                snap.addProperty("minX", minX); snap.addProperty("minY", minY); snap.addProperty("minZ", minZ);
                                snap.addProperty("sizeX", maxX - minX + 1); snap.addProperty("sizeY", maxY - minY + 1); snap.addProperty("sizeZ", maxZ - minZ + 1);
                                JsonArray states = new JsonArray();
                                int n = (maxX - minX + 1) * (maxY - minY + 1) * (maxZ - minZ + 1);
                                String pt = (String) state.get("placeTarget");
                                for (int i = 0; i < n; i++) states.add(0);
                                for (int y = minY; y <= maxY; y++) for (int z = minZ; z <= maxZ; z++) for (int x = minX; x <= maxX; x++) {
                                    if (pt != null && pt.equals(x + "," + y + "," + z)) {
                                        int idx = ((y - minY) * (maxZ - minZ + 1) + (z - minZ)) * (maxX - minX + 1) + (x - minX);
                                        states.set(idx, new com.google.gson.JsonPrimitive(9));
                                    }
                                }
                                snap.add("states", states);
                                snap.add("chunkVersions", new JsonArray());
                                write(out, snap);
                            }
                            case "request_inventory" -> {
                                JsonObject inv = new JsonObject();
                                inv.addProperty("type", "inventory_snapshot"); inv.addProperty("requestId", rid);
                                inv.addProperty("selectedSlot", (Integer) state.get("selected"));
                                JsonArray slots = new JsonArray();
                                slots.add(slot(0, "minecraft:iron_pickaxe", 1));
                                slots.add(slot(1, "minecraft:cobblestone", 15));
                                slots.add(slot(2, "minecraft:bread", (Integer) state.get("bread")));
                                slots.add(slot(3, "minecraft:bucket", (Integer) state.get("bucket")));
                                slots.add(slot(4, "minecraft:milk_bucket", (Integer) state.get("milk")));
                                inv.add("slots", slots);
                                write(out, inv);
                            }
                            case "request_entities" -> {
                                JsonObject ent = new JsonObject();
                                ent.addProperty("type", "entities_snapshot"); ent.addProperty("requestId", rid);
                                JsonArray arr = new JsonArray(); JsonObject e = new JsonObject();
                                e.addProperty("id", 5); e.addProperty("type", "minecraft:cow"); arr.add(e);
                                ent.add("entities", arr);
                                write(out, ent);
                            }
                            case "select_slot" -> {
                                int slot = m.get("slot").getAsInt();
                                state.put("selected", slot);
                                actionResult(out, rid, "COMPLETED", null);
                            }
                            case "action_break" -> {
                                state.put("breakDone", true);
                                actionResult(out, rid, "COMPLETED", null);
                            }
                            case "action_use" -> {
                                if (m.has("x")) {
                                    String face = m.get("face").getAsString();
                                    int[] nrm = face.equals("UP") ? new int[]{0,1,0} : new int[]{0,0,0};
                                    int tx = m.get("x").getAsInt() + nrm[0], ty = m.get("y").getAsInt() + nrm[1], tz = m.get("z").getAsInt() + nrm[2];
                                    state.put("placeTarget", tx + "," + ty + "," + tz);
                                    if (!(Boolean) state.get("shapeSent")) {
                                        JsonObject se = new JsonObject();
                                        se.addProperty("type", "shape_entry"); se.addProperty("stateId", 9); se.addProperty("blockId", "minecraft:cobblestone");
                                        se.add("boxes", new JsonArray());
                                        write(out, se); state.put("shapeSent", true);
                                    }
                                } else if (m.has("item")) {
                                    state.put("bread", Math.max(0, (Integer) state.get("bread") - 1));
                                }
                                actionResult(out, rid, "COMPLETED", null);
                            }
                            case "action_interact" -> {
                                state.put("bucket", Math.max(0, (Integer) state.get("bucket") - 1));
                                state.put("milk", (Integer) state.get("milk") + 1);
                                actionResult(out, rid, "COMPLETED", null);
                            }
                            case "action_cancel" -> actionResult(out, rid, "COMPLETED", null);
                            default -> { }
                        }
                    }
                }
            } catch (Exception e) {
                if (running.get()) failure.compareAndSet(null, e);
            }
        }, "fake-bridge-action");
        bridge.setDaemon(true);
        bridge.start();
        long deadline = System.currentTimeMillis() + 10000;
        while (!Files.isRegularFile(apiFile) && System.currentTimeMillis() < deadline) Thread.sleep(50);
        assertTrue(Files.isRegularFile(apiFile), "api endpoint file: " + failure.get());
        JsonObject api = JsonParser.parseString(Files.readString(apiFile)).getAsJsonObject();
        String token = api.get("token").getAsString();
        String rpc = api.get("rpcUrl").getAsString();
        HttpClient http = HttpClient.newHttpClient();
        String program = "{\"root\":{\"type\":\"SEQUENCE\",\"steps\":["
                + "{\"type\":\"SELECT_SLOT\",\"slot\":0},"
                + "{\"type\":\"BREAK_BLOCK\",\"position\":{\"x\":3,\"y\":-60,\"z\":2},\"face\":\"UP\"},"
                + "{\"type\":\"PLACE_BLOCK\",\"position\":{\"x\":3,\"y\":-60,\"z\":4},\"block\":\"minecraft:cobblestone\",\"face\":\"UP\",\"slot\":1},"
                + "{\"type\":\"SELECT_SLOT\",\"slot\":2},"
                + "{\"type\":\"USE_ITEM\",\"item\":\"minecraft:bread\",\"hand\":\"main\",\"holdTicks\":1},"
                + "{\"type\":\"SELECT_SLOT\",\"slot\":3},"
                + "{\"type\":\"INTERACT_ENTITY\",\"entityId\":5,\"hand\":\"main\",\"expect\":{\"itemGain\":{\"minecraft:milk_bucket\":1}},"
                + "\"timeoutMs\":15000}"
                + "]}}";
        JsonObject req = rpc("task.submit", program, token);
        HttpResponse<String> resp = post(http, rpc, token, req);
        assertEquals(200, resp.statusCode());
        JsonObject data = JsonParser.parseString(resp.body()).getAsJsonObject().getAsJsonObject("data");
        String taskId = data.get("taskId").getAsString();
        String last = "";
        long end = System.currentTimeMillis() + 15000;
        int tick = 2;
        while (System.currentTimeMillis() < end) {
            write(out, JsonParser.parseString(player(tick++)).getAsJsonObject());
            JsonObject get = new JsonObject(); get.addProperty("protocolVersion", "1.0"); get.addProperty("requestId", "g");
            get.addProperty("method", "task.get"); JsonObject gp = new JsonObject(); gp.addProperty("taskId", taskId); get.add("params", gp);
            last = post(http, rpc, token, get).body();
            String taskState = JsonParser.parseString(last).getAsJsonObject().getAsJsonObject("data").get("state").getAsString();
            if ("COMPLETED".equals(taskState) || "FAILED".equals(taskState) || "CANCELLED".equals(taskState)) break;
            Thread.sleep(50);
        }
        assertTrue(last.contains("COMPLETED"), "task should complete: " + last);
        JsonObject snap = JsonParser.parseString(last).getAsJsonObject().getAsJsonObject("data");
        JsonArray actions = snap.getAsJsonArray("actions");
        assertTrue(actions.size() >= 5, "actions: " + actions);
        Map<String, JsonObject> latest = new HashMap<>();
        for (var e : actions) latest.put(e.getAsJsonObject().get("operationType").getAsString(), e.getAsJsonObject());
        for (String t : List.of("select_slot", "break_block", "place_block", "use_item", "interact_entity")) {
            assertTrue(latest.containsKey(t), "missing action " + t);
            assertEquals("VERIFIED", latest.get(t).get("verificationState").getAsString(), t + " " + latest.get(t));
        }
        assertTrue(snap.get("currentAction").isJsonNull());
        JsonObject metrics = post(http, rpc, token, rpcReq("service.metrics")).body().isBlank() ? new JsonObject()
                : JsonParser.parseString(post(http, rpc, token, rpcReq("service.metrics")).body()).getAsJsonObject().getAsJsonObject("data");
        assertTrue(metrics.has("rssBytes") && metrics.has("threads") && metrics.has("actionHistory"));
        running.set(false); sock.close(); server.close();
        assertNull(failure.get());
    }

    private static void actionResult(OutputStream out, String requestId, String status, String error) throws Exception {
        JsonObject r = new JsonObject();
        r.addProperty("type", "action_result"); r.addProperty("requestId", requestId); r.addProperty("status", status);
        if (error != null) r.addProperty("errorCode", error);
        JsonObject d = new JsonObject(); d.addProperty("beforeBlockId", "minecraft:stone"); d.addProperty("afterBlockId", "minecraft:air");
        r.add("stateDelta", d);
        write(out, r);
    }
    private static JsonObject slot(int i, String id, int count) {
        JsonObject s = new JsonObject(); s.addProperty("slot", i); s.addProperty("itemId", id); s.addProperty("count", count); return s;
    }
    private static synchronized void write(OutputStream out, JsonObject msg) throws Exception {
        out.write((msg + "\n").getBytes(StandardCharsets.UTF_8)); out.flush();
    }
    private static JsonObject rpcReq(String method) {
        JsonObject o = new JsonObject(); o.addProperty("protocolVersion", "1.0"); o.addProperty("requestId", "r"); o.addProperty("method", method);
        o.add("params", new JsonObject()); return o;
    }
    private static JsonObject rpc(String method, String program, String token) {
        JsonObject o = new JsonObject(); o.addProperty("protocolVersion", "1.0"); o.addProperty("requestId", "r");
        o.addProperty("method", method);
        JsonObject p = new JsonObject(); p.addProperty("requestId", "req-a"); p.addProperty("idempotencyKey", "key-a");
        p.add("program", JsonParser.parseString(program).getAsJsonObject());
        o.add("params", p); return o;
    }
    private static HttpResponse<String> post(HttpClient http, String rpc, String token, JsonObject body) throws Exception {
        return http.send(HttpRequest.newBuilder(URI.create(rpc)).header("Authorization", "Bearer " + token)
                .header("Content-Type", "application/json").POST(HttpRequest.BodyPublishers.ofString(body.toString())).build(),
                HttpResponse.BodyHandlers.ofString());
    }
}
