package io.mcai.bridge.protocol.unified;

import com.google.gson.JsonArray;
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
                    int inventoryCalls = 0;
                    while (true) {
                        JsonObject command = JsonLines.read(reader);
                        if (command == null) break;
                        received.add(command);
                        commandType = command.has("type") ? command.get("type").getAsString() : "";
                        if ("operation_request".equals(commandType)) {
                            String requestId = command.get("requestId").getAsString();
                            String operation = command.get("operation").getAsString();
                            if ("action_break".equals(operation)) {
                                JsonLines.write(out, json("{\"type\":\"operation_result\",\"requestId\":\""
                                        + requestId + "\",\"operation\":\"action_break\",\"state\":\"VERIFIED\","
                                        + "\"verified\":true,\"detail\":\"block changed\",\"observation\":{"
                                        + "\"afterBlockId\":\"air\"},\"tick\":6}"));
                            } else if ("item.use".equals(operation)) {
                                JsonLines.write(out, json("{\"type\":\"operation_result\",\"requestId\":\""
                                        + requestId + "\",\"operation\":\"item.use\",\"state\":\"VERIFIED\","
                                        + "\"verified\":true,\"detail\":\"used\",\"observation\":{"
                                        + "\"itemUsed\":true},\"tick\":6}"));
                            } else if ("inventory".equals(operation)) {
                                JsonLines.write(out, json("{\"type\":\"operation_result\",\"requestId\":\""
                                        + requestId + "\",\"operation\":\"inventory\",\"state\":\"VERIFIED\","
                                        + "\"verified\":true,\"detail\":\"inventory\",\"observation\":{"
                                        + "\"type\":\"inventory_snapshot\",\"selectedSlot\":0,\"slots\":[]},"
                                        + "\"tick\":6}"));
                            }
                        } else if ("action_use".equals(commandType)) {
                            String requestId = command.get("requestId").getAsString();
                            JsonLines.write(out, json("{\"type\":\"action_result\",\"requestId\":\""
                                    + requestId + "\",\"action\":\"action_use\",\"status\":\"COMPLETED\","
                                    + "\"ticks\":2,\"stateDelta\":{\"itemUsed\":true}}"));
                        } else if ("action_break".equals(commandType)) {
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
                            inventoryCalls++;
                            JsonArray slots = new JsonArray();
                            if (inventoryCalls >= 3) {
                                JsonObject stack = new JsonObject();
                                stack.addProperty("slot", 0);
                                stack.addProperty("itemId", "stone");
                                stack.addProperty("count", inventoryCalls - 2);
                                slots.add(stack);
                            }
                            JsonObject snapshot = json("{\"type\":\"inventory_snapshot\",\"requestId\":\""
                                    + requestId + "\",\"selectedSlot\":0,\"slots\":[]}");
                            snapshot.add("slots", slots);
                            JsonLines.write(out, snapshot);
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
                OperationResult outerBreak = client.executeOperation(UnifiedOperations.ACTION_BREAK,
                        json("{\"x\":3,\"y\":64,\"z\":2}"), 1000);
                assertEquals(ExecutionState.VERIFIED, outerBreak.state());
                assertTrue(outerBreak.verified());
                assertEquals("air", outerBreak.observation().get("afterBlockId").getAsString());
                OperationResult outerUse = client.executeOperation(UnifiedOperations.ITEM_USE,
                        json("{\"hand\":\"main\"}"), 1000);
                assertEquals(ExecutionState.VERIFIED, outerUse.state());
                assertTrue(outerUse.observation().get("itemUsed").getAsBoolean());
                OperationResult outerInv = client.executeOperation(UnifiedOperations.INVENTORY,
                        new JsonObject(), 1000);
                assertEquals(ExecutionState.VERIFIED, outerInv.state());
                OperationResult outerPickup = client.executeOperation(UnifiedOperations.ITEM_PICKUP,
                        json("{\"itemId\":\"stone\"}"), 1000);
                assertEquals(ExecutionState.VERIFIED, outerPickup.state());
                assertEquals(1, outerPickup.observation().get("afterCount").getAsInt());
                OperationResult outerUnknown = client.executeOperation("unknown.op", new JsonObject(), 100);
                assertEquals(ExecutionState.UNSUPPORTED, outerUnknown.state());
                assertEquals(ErrorReason.NOT_IMPLEMENTED, outerUnknown.error().reason());
            }
            peer.join(2000);
        }
        assertTrue(received.stream().anyMatch(m -> "select_slot".equals(m.get("type").getAsString())));
    }
}
