package io.mcai.task;

import com.google.gson.JsonArray;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import org.junit.jupiter.api.AfterEach;
import org.junit.jupiter.api.BeforeEach;
import org.junit.jupiter.api.Test;

import java.net.URI;
import java.net.http.HttpClient;
import java.net.http.HttpRequest;
import java.net.http.HttpResponse;
import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.Callable;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;

import static org.junit.jupiter.api.Assertions.*;

class TaskMcpEndpointTest {
    private TaskManager manager;
    private TaskMcpEndpoint endpoint;
    private HttpClient http;
    private String token;

    @BeforeEach
    void setUp() throws Exception {
        TaskManagerTest.FakeHost host = new TaskManagerTest.FakeHost();
        manager = new TaskManager(new TaskProgramParser(), host);
        endpoint = new TaskMcpEndpoint(manager);
        endpoint.start();
        token = endpoint.token();
        http = HttpClient.newHttpClient();
    }

    @AfterEach
    void tearDown() {
        if (endpoint != null) endpoint.close();
    }

    private HttpResponse<String> post(String path, String body, String auth) throws Exception {
        HttpRequest.Builder b = HttpRequest.newBuilder(URI.create(endpoint.url() + path))
                .header("Content-Type", "application/json")
                .POST(HttpRequest.BodyPublishers.ofString(body));
        if (auth != null) b.header("Authorization", auth);
        return http.send(b.build(), HttpResponse.BodyHandlers.ofString());
    }

    private JsonObject rpc(String method, JsonObject params, String id) throws Exception {
        JsonObject req = new JsonObject();
        req.addProperty("protocolVersion", "1.0");
        req.addProperty("requestId", id);
        req.addProperty("method", method);
        req.add("params", params);
        var resp = post("/rpc", req.toString(), "Bearer " + token);
        assertEquals(200, resp.statusCode());
        return JsonParser.parseString(resp.body()).getAsJsonObject();
    }

    @Test
    void authRejectedAndToolsList() throws Exception {
        assertEquals(401, post("/rpc", "{}", null).statusCode());
        assertEquals(401, post("/rpc", "{}", "Bearer bad").statusCode());
        assertEquals(401, post("/mcp", "{}", null).statusCode());
        JsonObject req = new JsonObject();
        req.addProperty("jsonrpc", "2.0"); req.addProperty("id", 1); req.addProperty("method", "initialize");
        var init = post("/mcp", req.toString(), "Bearer " + token);
        assertEquals(200, init.statusCode());
        JsonObject initJson = JsonParser.parseString(init.body()).getAsJsonObject();
        assertEquals("mc-ai-task-service", initJson.getAsJsonObject("result").getAsJsonObject("serverInfo").get("name").getAsString());
        req.addProperty("method", "tools/list");
        var list = post("/mcp", req.toString(), "Bearer " + token);
        JsonArray tools = JsonParser.parseString(list.body()).getAsJsonObject().getAsJsonObject("result").getAsJsonArray("tools");
        List<String> names = new ArrayList<>();
        tools.forEach(t -> names.add(t.getAsJsonObject().get("name").getAsString()));
        assertTrue(names.containsAll(List.of("task.submit","task.get","task.list","task.pause","task.resume","task.modify","task.cancel","task.get_result")));
    }

    @Test
    void rpcSubmitLifecycleAndErrors() throws Exception {
        JsonObject p = new JsonObject();
        p.addProperty("requestId", "req-1");
        p.addProperty("idempotencyKey", "key-1");
        p.add("program", JsonParser.parseString("{\"root\":{\"type\":\"WAIT\",\"ticks\":2}}"));
        JsonObject submitted = rpc("task.submit", p, "1");
        assertTrue(submitted.get("ok").getAsBoolean());
        JsonObject snap = submitted.getAsJsonObject("data");
        String id = snap.get("taskId").getAsString();
        assertEquals("RUNNING", snap.get("state").getAsString());
        JsonObject getParams = new JsonObject(); getParams.addProperty("taskId", id);
        assertTrue(rpc("task.get", getParams, "2").getAsJsonObject("data").get("taskId").getAsString().equals(id));
        assertTrue(rpc("task.pause", getParams, "3").getAsJsonObject("data").get("state").getAsString().equals("PAUSED"));
        assertTrue(rpc("task.resume", getParams, "4").getAsJsonObject("data").get("state").getAsString().equals("RUNNING"));
        JsonObject mod = new JsonObject(); mod.addProperty("taskId", id); mod.addProperty("expectedVersion", 99);
        mod.add("program", JsonParser.parseString("{\"root\":{\"type\":\"WAIT\",\"ticks\":1}}").getAsJsonObject());
        JsonObject stale = rpc("task.modify", mod, "5");
        assertFalse(stale.get("ok").getAsBoolean());
        assertEquals("STALE_VERSION", stale.getAsJsonObject("error").get("code").getAsString());
        assertTrue(rpc("task.cancel", getParams, "6").getAsJsonObject("data").get("state").getAsString().equals("CANCELLED"));
        assertTrue(rpc("task.cancel", getParams, "7").getAsJsonObject("data").get("state").getAsString().equals("CANCELLED"));
        JsonObject missing = new JsonObject(); missing.addProperty("taskId", "nope");
        assertEquals("NOT_FOUND", rpc("task.get", missing, "8").getAsJsonObject("error").get("code").getAsString());
        JsonObject list = rpc("task.list", new JsonObject(), "9");
        assertTrue(list.get("ok").getAsBoolean());
        assertEquals(1, list.getAsJsonObject("data").get("total").getAsInt());
        assertTrue(rpc("task.get_result", getParams, "10").getAsJsonObject("data").get("complete").getAsBoolean());
    }

    @Test
    void mcpToolsCallSubmitGetResultAndConcurrentIdempotency() throws Exception {
        JsonObject call = new JsonObject();
        call.addProperty("jsonrpc", "2.0"); call.addProperty("id", 1); call.addProperty("method", "tools/call");
        JsonObject params = new JsonObject();
        params.addProperty("name", "task.submit");
        JsonObject args = new JsonObject();
        args.addProperty("requestId", "req-m"); args.addProperty("idempotencyKey", "key-m");
        args.add("program", JsonParser.parseString("{\"root\":{\"type\":\"WAIT\",\"ticks\":1}}").getAsJsonObject());
        params.add("arguments", args); call.add("params", params);
        var resp = post("/mcp", call.toString(), "Bearer " + token);
        String text = JsonParser.parseString(resp.body()).getAsJsonObject().getAsJsonObject("result")
                .getAsJsonArray("content").get(0).getAsJsonObject().get("text").getAsString();
        String id = JsonParser.parseString(text).getAsJsonObject().get("taskId").getAsString();
        // concurrent idempotent submits
        var pool = Executors.newFixedThreadPool(4);
        List<Callable<String>> tasks = new ArrayList<>();
        for (int i = 0; i < 8; i++) {
            final int n = i;
            tasks.add(() -> rpc("task.submit", args, "c" + n).getAsJsonObject("data").get("taskId").getAsString());
        }
        List<Future<String>> futures = pool.invokeAll(tasks);
        for (Future<String> f : futures) assertEquals(id, f.get());
        pool.shutdownNow();
    }

    @Test
    void mcpBusinessErrorReturnsIsErrorText() throws Exception {
        JsonObject call = new JsonObject();
        call.addProperty("jsonrpc", "2.0"); call.addProperty("id", 9); call.addProperty("method", "tools/call");
        JsonObject params = new JsonObject();
        params.addProperty("name", "task.get");
        params.add("arguments", new JsonObject());
        call.add("params", params);
        var resp = post("/mcp", call.toString(), "Bearer " + token);
        assertEquals(200, resp.statusCode());
        JsonObject result = JsonParser.parseString(resp.body()).getAsJsonObject().getAsJsonObject("result");
        assertTrue(result.get("isError").getAsBoolean());
        assertTrue(result.getAsJsonArray("content").get(0).getAsJsonObject().get("text").getAsString().contains("INVALID_ARGUMENT"));
    }

    @Test
    void testCommandsOnlyWhenEnabledAndWhitelisted() throws Exception {
        TaskManager mgr = new TaskManager(new TaskProgramParser(), new TaskManagerTest.FakeHost());
        java.util.List<String> cmds = new ArrayList<>();
        TaskMcpEndpoint enabled = new TaskMcpEndpoint(mgr, "tok2", cmds::add, true);
        enabled.start();
        try {
            String base = enabled.url();
            HttpClient c = HttpClient.newHttpClient();
            JsonObject cmd = new JsonObject();
            cmd.addProperty("protocolVersion", "1.0"); cmd.addProperty("requestId", "c1");
            cmd.addProperty("method", "client.command");
            JsonObject p = new JsonObject(); p.addProperty("type", "open_inventory"); cmd.add("params", p);
            HttpResponse<String> r = c.send(HttpRequest.newBuilder(URI.create(base + "/rpc"))
                    .header("Authorization", "Bearer tok2").header("Content-Type", "application/json")
                    .POST(HttpRequest.BodyPublishers.ofString(cmd.toString())).build(), HttpResponse.BodyHandlers.ofString());
            assertEquals(200, r.statusCode());
            assertTrue(JsonParser.parseString(r.body()).getAsJsonObject().get("ok").getAsBoolean());
            assertEquals(List.of("open_inventory"), cmds);
            p.addProperty("type", "drop_item"); cmd.add("params", p);
            HttpResponse<String> bad = c.send(HttpRequest.newBuilder(URI.create(base + "/rpc"))
                    .header("Authorization", "Bearer tok2").header("Content-Type", "application/json")
                    .POST(HttpRequest.BodyPublishers.ofString(cmd.toString())).build(), HttpResponse.BodyHandlers.ofString());
            assertEquals("INVALID_ARGUMENT", JsonParser.parseString(bad.body()).getAsJsonObject().getAsJsonObject("error").get("code").getAsString());
            // disabled endpoint rejects
            TaskMcpEndpoint disabled = new TaskMcpEndpoint(mgr, "tok3", cmds::add, false);
            disabled.start();
            try {
                HttpResponse<String> dr = c.send(HttpRequest.newBuilder(URI.create(disabled.url() + "/rpc"))
                        .header("Authorization", "Bearer tok3").header("Content-Type", "application/json")
                        .POST(HttpRequest.BodyPublishers.ofString(cmd.toString())).build(), HttpResponse.BodyHandlers.ofString());
                assertEquals("TASK_STATE_INVALID", JsonParser.parseString(dr.body()).getAsJsonObject().getAsJsonObject("error").get("code").getAsString());
            } finally { disabled.close(); }
        } finally { enabled.close(); }
    }
}
