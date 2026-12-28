package io.mcai.bridge.protocol.unified;

import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import io.mcai.bridge.protocol.BridgeEndpoint;
import io.mcai.bridge.protocol.JsonLines;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

import java.io.BufferedReader;
import java.io.OutputStream;
import java.net.InetAddress;
import java.net.ServerSocket;
import java.net.Socket;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;
import java.util.concurrent.CopyOnWriteArrayList;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertTrue;

class UnifiedControlClientTest {
    private static JsonObject json(String text) {
        return JsonParser.parseString(text).getAsJsonObject();
    }

    @Test
    void observeAndExecuteActionWithRealEvidence(@TempDir Path temp) throws Exception {
        List<JsonObject> received = new CopyOnWriteArrayList<>();
        try (ServerSocket server = new ServerSocket(0, 1, InetAddress.getLoopbackAddress())) {
            Thread peer = new Thread(() -> {
                try (Socket socket = server.accept()) {
                    BufferedReader reader = JsonLines.reader(socket.getInputStream());
                    OutputStream out = socket.getOutputStream();
                    JsonObject auth = JsonLines.read(reader);
                    received.add(auth);
                    JsonLines.write(out, json("{\"type\":\"hello\",\"protocol\":\"1.0\",\"agent\":\"test\"}"));
                    JsonLines.write(out, json("{\"type\":\"player_state\",\"tick\":5,\"x\":1.0,\"y\":64.0,"
                            + "\"z\":2.0,\"vx\":0.0,\"vy\":0.0,\"vz\":0.0,\"yaw\":0.0,\"pitch\":0.0,"
                            + "\"onGround\":true,\"controllable\":true}"));
                    String commandType = "";
                    while (true) {
                        JsonObject command = JsonLines.read(reader);
                        if (command == null) break;
                        received.add(command);
                        commandType = command.has("type") ? command.get("type").getAsString() : "";
                        if ("action_break".equals(commandType)) {
                            String requestId = command.get("requestId").getAsString();
                            JsonLines.write(out, json("{\"type\":\"action_result\",\"requestId\":\""
                                    + requestId + "\",\"action\":\"action_break\",\"status\":\"STARTED\","
                                    + "\"ticks\":0,\"stateDelta\":{}}"));
                            JsonLines.write(out, json("{\"type\":\"action_result\",\"requestId\":\""
                                    + requestId + "\",\"action\":\"action_break\",\"status\":\"COMPLETED\","
                                    + "\"ticks\":3,\"stateDelta\":{\"afterBlockId\":\"air\"}}"));
                        } else if ("select_slot".equals(commandType)) {
                            String requestId = command.get("requestId").getAsString();
                            JsonLines.write(out, json("{\"type\":\"action_result\",\"requestId\":\""
                                    + requestId + "\",\"action\":\"select_slot\",\"status\":\"REJECTED\","
                                    + "\"ticks\":0,\"reason\":\"bad slot\",\"errorCode\":\"INVALID_ARGUMENT\","
                                    + "\"stateDelta\":{}}"));
                        } else if ("request_inventory".equals(commandType)) {
                            String requestId = command.get("requestId").getAsString();
                            JsonLines.write(out, json("{\"type\":\"inventory_snapshot\",\"requestId\":\""
                                    + requestId + "\",\"selectedSlot\":0,\"slots\":[]}"));
                        } else if ("request_capabilities".equals(commandType)) {
                            JsonLines.write(out, json("{\"type\":\"capabilities_snapshot\",\"version\":\"26.3\","
                                    + "\"adapterId\":\"test-adapter\",\"loader\":\"vanilla\",\"capabilities\":["
                                    + "{\"id\":\"action_break\",\"availability\":\"AVAILABLE\",\"detail\":\"ok\","
                                    + "\"degradations\":[]}]}"));
                        }
                    }
                } catch (Exception ignored) {
                    // test peer exits when client closes
                }
            }, "test-bridge-peer");
            peer.start();
            Path endpointFile = temp.resolve("endpoint.json");
            Files.writeString(endpointFile, "{\"port\":" + server.getLocalPort()
                    + ",\"token\":\"test-token\",\"pid\":1,\"protocolVersion\":\"1.0\"}", StandardCharsets.UTF_8);
            BridgeEndpoint endpoint = BridgeEndpoint.read(endpointFile);
            try (UnifiedControlClient client = UnifiedControlClient.connect(endpoint)) {
                assertEquals("test", client.hello().get("agent").getAsString());
                var state = client.awaitControllablePlayerState(1000);
                assertNotNull(state);
                assertEquals(5, state.tick());
                assertEquals(1.0, state.x());
                JsonObject inventory = client.requestInventory(1000);
                assertNotNull(inventory);
                assertEquals("inventory_snapshot", inventory.get("type").getAsString());
                var caps = client.requestCapabilities(1000);
                assertNotNull(caps);
                assertEquals("26.3", caps.version());
                assertTrue(caps.capabilities().get(0).id().equals("action_break"));
                ActionResult result = client.actionBreak(3, 64, 2, "up", 1000);
                assertEquals(ActionStatus.COMPLETED, result.status());
                assertEquals(3, result.ticks());
                assertEquals("air", result.stateDelta().get("afterBlockId").getAsString());
                assertEquals("action_break", client.lastAction().action());
                assertEquals(2, client.actionHistory().size());
                ActionResult rejected = client.selectSlot(99, 1000);
                assertEquals(ActionStatus.REJECTED, rejected.status());
                assertEquals("INVALID_ARGUMENT", rejected.errorCode());
                ActionResult timeout = client.executeAction(UnifiedOperations.ACTION_DROP,
                        new JsonObject(), 100);
                assertEquals(ActionStatus.FAILED, timeout.status());
                assertEquals("TIMEOUT", timeout.errorCode());
            }
            peer.join(2000);
        }
        assertTrue(received.stream().anyMatch(m -> "select_slot".equals(m.get("type").getAsString())));
    }
}
