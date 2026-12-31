package io.mcai.task;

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
import java.util.concurrent.atomic.AtomicReference;

import static org.junit.jupiter.api.Assertions.*;

class TaskServiceFakeBridgeTest {
    private static String player(int tick) {
        return player(tick, true);
    }

    private static String player(int tick, boolean controllable) {
        return "{\"type\":\"player_state\",\"tick\":" + tick
                + ",\"x\":0.5,\"y\":-60.0,\"z\":0.5,\"vx\":0.0,\"vy\":0.0,\"vz\":0.0,\"yaw\":0.0,\"pitch\":0.0,"
                + "\"onGround\":true,\"controllable\":" + controllable + "}";
    }

    @Test
    void fakeBridgeLoopbackEofHttpWorldAndPlayerStateTick() throws Exception {
        ServerSocket server = new ServerSocket(0, 1, InetAddress.getLoopbackAddress());
        Path dir = Files.createTempDirectory("mcai-task-e2e");
        Path bridgeFile = dir.resolve("bridge-endpoint.json");
        Path apiFile = dir.resolve("api-endpoint.json");
        AtomicReference<Throwable> failure = new AtomicReference<>();
        JsonObject be = new JsonObject();
        be.addProperty("port", server.getLocalPort());
        be.addProperty("token", "test-token");
        be.addProperty("pid", 1L);
        be.addProperty("protocolVersion", ProtocolVersion.VERSION);
        Files.writeString(bridgeFile, be.toString());
        Thread service = new Thread(() -> {
            try {
                TaskServiceMain.run(new String[]{"--endpoint", bridgeFile.toString(),
                        "--api-endpoint", apiFile.toString(), "--default-timeout-ms", "60000"});
            } catch (Throwable t) {
                failure.set(t);
            }
        }, "task-service-test");
        service.setDaemon(true);
        service.start();

        Socket sock = server.accept();
        sock.setTcpNoDelay(true);
        BufferedReader in = new BufferedReader(new InputStreamReader(sock.getInputStream(), StandardCharsets.UTF_8));
        OutputStream out = sock.getOutputStream();
        JsonParser.parseString(in.readLine()).getAsJsonObject();
        JsonObject hello = new JsonObject();
        hello.addProperty("type", "hello");
        hello.addProperty("protocol", ProtocolVersion.VERSION);
        hello.addProperty("clientId", "fake-client");
        out.write((hello + "\n").getBytes(StandardCharsets.UTF_8));
        out.flush();
        out.write(("{\"type\":\"world_state\",\"worldToken\":\"w1\",\"dimension\":\"minecraft:overworld\"}\n").getBytes(StandardCharsets.UTF_8));
        out.write((player(1, false) + "\n").getBytes(StandardCharsets.UTF_8));
        out.flush();
        Thread.sleep(200);
        assertFalse(Files.exists(apiFile), "must not READY while screen open / no snapshot");
        out.write((player(2, true) + "\n").getBytes(StandardCharsets.UTF_8));
        out.flush();
        // Expect request_blocks only after controllable=true; answer with matching blocks_snapshot.
        String reqLine = in.readLine();
        JsonObject blockReq = JsonParser.parseString(reqLine).getAsJsonObject();
        assertEquals("request_blocks", blockReq.get("type").getAsString());
        JsonObject snap = new JsonObject();
        snap.addProperty("type", "blocks_snapshot");
        snap.addProperty("requestId", blockReq.get("requestId").getAsString());
        snap.addProperty("worldToken", "w1");
        snap.addProperty("minX", -16); snap.addProperty("minY", -62); snap.addProperty("minZ", -16);
        snap.addProperty("sizeX", 33); snap.addProperty("sizeY", 5); snap.addProperty("sizeZ", 33);
        com.google.gson.JsonArray st = new com.google.gson.JsonArray();
        for (int i = 0; i < 33 * 5 * 33; i++) st.add(-1);
        snap.add("states", st);
        snap.add("chunkVersions", new com.google.gson.JsonArray());
        out.write((snap + "\n").getBytes(StandardCharsets.UTF_8));
        out.flush();
        long deadline = System.currentTimeMillis() + 10000;
        while (!Files.isRegularFile(apiFile) && System.currentTimeMillis() < deadline) Thread.sleep(50);
        assertTrue(Files.isRegularFile(apiFile), "api endpoint file failure=" + failure.get());
        JsonObject api = JsonParser.parseString(Files.readString(apiFile)).getAsJsonObject();
        String token = api.get("token").getAsString();
        HttpClient http = HttpClient.newHttpClient();
        String rpc = api.get("rpcUrl").getAsString();
        JsonObject call = new JsonObject();
        call.addProperty("protocolVersion", "1.0");
        call.addProperty("requestId", "r1");
        call.addProperty("method", "task.submit");
        JsonObject p = new JsonObject();
        p.addProperty("requestId", "req-1");
        p.addProperty("idempotencyKey", "key-1");
        p.add("program", JsonParser.parseString("{\"root\":{\"type\":\"WAIT\",\"ticks\":3}}").getAsJsonObject());
        call.add("params", p);
        HttpResponse<String> resp = http.send(HttpRequest.newBuilder(URI.create(rpc))
                .header("Authorization", "Bearer " + token).header("Content-Type", "application/json")
                .POST(HttpRequest.BodyPublishers.ofString(call.toString())).build(), HttpResponse.BodyHandlers.ofString());
        assertEquals(200, resp.statusCode());
        String taskId = JsonParser.parseString(resp.body()).getAsJsonObject().getAsJsonObject("data").get("taskId").getAsString();
        // Send 3 real player_state messages -> WAIT(3) completes exactly on the third.
        out.write((player(3) + "\n").getBytes(StandardCharsets.UTF_8));
        out.write((player(4) + "\n").getBytes(StandardCharsets.UTF_8));
        out.write((player(5) + "\n").getBytes(StandardCharsets.UTF_8));
        out.flush();
        String last = "";
        deadline = System.currentTimeMillis() + 10000;
        while (System.currentTimeMillis() < deadline) {
            JsonObject get = new JsonObject();
            get.addProperty("protocolVersion", "1.0");
            get.addProperty("requestId", "g");
            get.addProperty("method", "task.get");
            JsonObject gp = new JsonObject(); gp.addProperty("taskId", taskId);
            get.add("params", gp);
            HttpResponse<String> r = http.send(HttpRequest.newBuilder(URI.create(rpc))
                    .header("Authorization", "Bearer " + token).header("Content-Type", "application/json")
                    .POST(HttpRequest.BodyPublishers.ofString(get.toString())).build(), HttpResponse.BodyHandlers.ofString());
            last = r.body();
            if (last.contains("COMPLETED")) break;
            Thread.sleep(50);
        }
        assertTrue(last.contains("COMPLETED"), "task should complete after 3 player_state ticks: " + last);
        // Submit a long task, then close bridge -> disconnect detection via reader thread.
        call.addProperty("requestId", "r2");
        JsonObject p2 = new JsonObject();
        p2.addProperty("requestId", "req-2");
        p2.addProperty("idempotencyKey", "key-2");
        p2.add("program", JsonParser.parseString("{\"root\":{\"type\":\"WAIT\",\"ticks\":100}}").getAsJsonObject());
        call.add("params", p2);
        HttpResponse<String> r2 = http.send(HttpRequest.newBuilder(URI.create(rpc))
                .header("Authorization", "Bearer " + token).header("Content-Type", "application/json")
                .POST(HttpRequest.BodyPublishers.ofString(call.toString())).build(), HttpResponse.BodyHandlers.ofString());
        String t2 = JsonParser.parseString(r2.body()).getAsJsonObject().getAsJsonObject("data").get("taskId").getAsString();
        sock.close();
        last = "";
        deadline = System.currentTimeMillis() + 10000;
        while (System.currentTimeMillis() < deadline) {
            JsonObject get = new JsonObject();
            get.addProperty("protocolVersion", "1.0");
            get.addProperty("requestId", "g2");
            get.addProperty("method", "task.get");
            JsonObject gp = new JsonObject(); gp.addProperty("taskId", t2);
            get.add("params", gp);
            HttpResponse<String> r = http.send(HttpRequest.newBuilder(URI.create(rpc))
                    .header("Authorization", "Bearer " + token).header("Content-Type", "application/json")
                    .POST(HttpRequest.BodyPublishers.ofString(get.toString())).build(), HttpResponse.BodyHandlers.ofString());
            last = r.body();
            if (last.contains("CLIENT_DISCONNECTED")) break;
            Thread.sleep(50);
        }
        assertTrue(last.contains("CLIENT_DISCONNECTED"), "disconnect must fail task: " + last);
        assertTrue(last.contains("FAILED"));
        // HTTP still queryable after bridge disconnect.
        JsonObject list = new JsonObject();
        list.addProperty("protocolVersion", "1.0"); list.addProperty("requestId", "l");
        list.addProperty("method", "task.list"); list.add("params", new JsonObject());
        HttpResponse<String> lr = http.send(HttpRequest.newBuilder(URI.create(rpc))
                .header("Authorization", "Bearer " + token).header("Content-Type", "application/json")
                .POST(HttpRequest.BodyPublishers.ofString(list.toString())).build(), HttpResponse.BodyHandlers.ofString());
        assertEquals(200, lr.statusCode());
        assertTrue(lr.body().contains("ok"));
        assertNull(failure.get());
        sock.close();
        server.close();
    }
}
