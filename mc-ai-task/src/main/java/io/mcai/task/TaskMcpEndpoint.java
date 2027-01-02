package io.mcai.task;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonNull;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import com.sun.net.httpserver.HttpExchange;
import com.sun.net.httpserver.HttpServer;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.InetAddress;
import java.net.InetSocketAddress;
import java.nio.charset.StandardCharsets;
import java.security.SecureRandom;
import java.util.List;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.atomic.AtomicLong;

/** Loopback-only HTTP JSON-RPC + MCP endpoint backed by one TaskManager. */
public final class TaskMcpEndpoint implements AutoCloseable {
    public static final String PROTOCOL_VERSION = "1.0";
    public static final String SERVER_NAME = "mc-ai-task-service";
    private static final int MAX_BODY = 512 * 1024;
    private final TaskManager manager;
    private final ObservationBroker observations;
    private final String token;
    private final java.util.function.Consumer<String> commandSink;
    private final boolean allowTestCommands;
    private final AtomicLong ids = new AtomicLong();
    private HttpServer server;
    private ExecutorService executor;
    private int port;

    public TaskMcpEndpoint(TaskManager manager) {
        this(manager, null, randomToken(), null, false);
    }

    public TaskMcpEndpoint(TaskManager manager, String token) {
        this(manager, null, token, null, false);
    }

    public TaskMcpEndpoint(TaskManager manager, java.util.function.Consumer<String> commandSink, boolean allowTestCommands) {
        this(manager, null, randomToken(), commandSink, allowTestCommands);
    }

    public TaskMcpEndpoint(TaskManager manager, String token, java.util.function.Consumer<String> commandSink, boolean allowTestCommands) {
        this(manager, null, token, commandSink, allowTestCommands);
    }

    public TaskMcpEndpoint(TaskManager manager, ObservationBroker observations,
                           java.util.function.Consumer<String> commandSink, boolean allowTestCommands) {
        this(manager, observations, randomToken(), commandSink, allowTestCommands);
    }

    public TaskMcpEndpoint(TaskManager manager, ObservationBroker observations, String token,
                           java.util.function.Consumer<String> commandSink, boolean allowTestCommands) {
        this.manager = manager;
        this.observations = observations;
        this.token = token;
        this.commandSink = commandSink;
        this.allowTestCommands = allowTestCommands;
    }

    public String token() { return token; }
    public int port() { return port; }
    public String url() { return "http://127.0.0.1:" + port; }
    public String mcpUrl() { return url() + "/mcp"; }
    public String rpcUrl() { return url() + "/rpc"; }

    public synchronized void start() throws IOException {
        if (server != null) return;
        server = HttpServer.create(new InetSocketAddress(InetAddress.getLoopbackAddress(), 0), 0);
        port = server.getAddress().getPort();
        executor = Executors.newFixedThreadPool(2, r -> {
            Thread t = new Thread(r, "mcai-task-http-" + ids.incrementAndGet());
            t.setDaemon(true);
            return t;
        });
        server.setExecutor(executor);
        server.createContext("/rpc", this::handleRpc);
        server.createContext("/mcp", this::handleMcp);
        server.start();
    }

    public JsonObject endpointInfo() {
        JsonObject o = new JsonObject();
        o.addProperty("protocolVersion", PROTOCOL_VERSION);
        o.addProperty("url", url());
        o.addProperty("mcpUrl", mcpUrl());
        o.addProperty("rpcUrl", rpcUrl());
        o.addProperty("token", token);
        JsonObject info = new JsonObject();
        info.addProperty("name", SERVER_NAME);
        info.addProperty("version", "0.1.0");
        o.add("serverInfo", info);
        return o;
    }

    public void writeEndpointFile(java.nio.file.Path path) throws IOException {
        if (path.getParent() != null) java.nio.file.Files.createDirectories(path.getParent());
        java.nio.file.Files.writeString(path, endpointInfo().toString(), StandardCharsets.UTF_8);
        try {
            java.nio.file.Files.setPosixFilePermissions(path,
                    java.nio.file.attribute.PosixFilePermissions.fromString("rw-------"));
        } catch (UnsupportedOperationException ignored) {
            // non-POSIX filesystem: best effort
        }
    }

    @Override
    public synchronized void close() {
        if (server != null) {
            server.stop(0);
            server = null;
        }
        if (executor != null) {
            executor.shutdownNow();
            executor = null;
        }
    }

    private void handleRpc(HttpExchange ex) throws IOException {
        if (!"POST".equalsIgnoreCase(ex.getRequestMethod())) {
            send(ex, 405, errorRpc("", TaskErrorCode.INVALID_ARGUMENT, "POST required", ""));
            return;
        }
        String auth = ex.getRequestHeaders().getFirst("Authorization");
        if (!authorized(auth)) {
            send(ex, 401, errorRpc("", TaskErrorCode.UNAUTHORIZED, "missing or invalid bearer token", ""));
            return;
        }
        JsonObject req;
        try {
            req = readBody(ex);
        } catch (TaskException e) {
            send(ex, 400, errorRpc("", e.code(), e.getMessage(), e.detail()));
            return;
        }
        String requestId = req.has("requestId") && req.get("requestId").isJsonPrimitive()
                ? req.get("requestId").getAsString() : "";
        String protocol = req.has("protocolVersion") && req.get("protocolVersion").isJsonPrimitive()
                ? req.get("protocolVersion").getAsString() : PROTOCOL_VERSION;
        if (!PROTOCOL_VERSION.equals(protocol)) {
            send(ex, 200, errorRpc(requestId, TaskErrorCode.INVALID_ARGUMENT, "unsupported protocolVersion", protocol));
            return;
        }
        String method = req.has("method") && req.get("method").isJsonPrimitive() ? req.get("method").getAsString() : "";
        JsonObject params = req.has("params") && req.get("params").isJsonObject() ? req.getAsJsonObject("params") : new JsonObject();
        try {
            JsonObject data = dispatch(method, params);
            JsonObject out = new JsonObject();
            out.addProperty("protocolVersion", PROTOCOL_VERSION);
            out.addProperty("requestId", requestId);
            out.addProperty("ok", true);
            out.add("data", data);
            send(ex, 200, out);
        } catch (TaskException e) {
            send(ex, 200, errorRpc(requestId, e.code(), e.getMessage(), e.detail()));
        } catch (RuntimeException e) {
            send(ex, 200, errorRpc(requestId, TaskErrorCode.INTERNAL_ERROR, "internal error", String.valueOf(e)));
        }
    }

    private void handleMcp(HttpExchange ex) throws IOException {
        if (!"POST".equalsIgnoreCase(ex.getRequestMethod())) {
            send(ex, 405, mcpError(JsonNull.INSTANCE, -32600, "POST required"));
            return;
        }
        String auth = ex.getRequestHeaders().getFirst("Authorization");
        if (!authorized(auth)) {
            send(ex, 401, mcpError(JsonNull.INSTANCE, -32001, "UNAUTHORIZED"));
            return;
        }
        JsonObject req;
        try {
            req = readBody(ex);
        } catch (TaskException e) {
            send(ex, 400, mcpError(JsonNull.INSTANCE, -32700, e.getMessage()));
            return;
        }
        JsonElement id = req.has("id") ? req.get("id") : JsonNull.INSTANCE;
        String method = req.has("method") && req.get("method").isJsonPrimitive() ? req.get("method").getAsString() : "";
        JsonObject params = req.has("params") && req.get("params").isJsonObject() ? req.getAsJsonObject("params") : new JsonObject();
        try {
            JsonObject result = switch (method) {
                case "initialize" -> initializeResult();
                case "ping" -> new JsonObject();
                case "tools/list" -> toolsList();
                case "tools/call" -> callTool(params);
                default -> throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "unknown MCP method", method);
            };
            JsonObject out = new JsonObject();
            out.addProperty("jsonrpc", "2.0");
            out.add("id", id);
            out.add("result", result);
            send(ex, 200, out);
        } catch (TaskException e) {
            send(ex, 200, mcpError(id, -32000, e.code().name() + ": " + e.getMessage()));
        } catch (RuntimeException e) {
            send(ex, 200, mcpError(id, -32603, "INTERNAL_ERROR: " + e));
        }
    }

    private JsonObject initializeResult() {
        JsonObject r = new JsonObject();
        r.addProperty("protocolVersion", "2025-06-18");
        JsonObject caps = new JsonObject();
        caps.add("tools", new JsonObject());
        r.add("capabilities", caps);
        JsonObject info = new JsonObject();
        info.addProperty("name", SERVER_NAME);
        info.addProperty("version", "0.1.0");
        r.add("serverInfo", info);
        return r;
    }

    private JsonObject toolsList() {
        JsonArray arr = new JsonArray();
        arr.add(tool("task.submit", "Submit a task program (idempotent).", submitSchema()));
        arr.add(tool("task.get", "Get a task snapshot.", taskIdSchema()));
        arr.add(tool("task.list", "List tasks and queue.", objectSchema(new JsonObject(), List.of())));
        arr.add(tool("task.pause", "Pause the active task and release input.", taskIdSchema()));
        arr.add(tool("task.resume", "Resume a paused task.", taskIdSchema()));
        arr.add(tool("task.modify", "Replace program (optimistic expectedVersion).", modifySchema()));
        arr.add(tool("task.cancel", "Cancel a task (idempotent).", taskIdSchema()));
        arr.add(tool("task.get_result", "Get terminal result or current snapshot.", taskIdSchema()));
        arr.add(tool("state.get", "Observe the latest real player/world state with freshness metadata.",
                objectSchema(new JsonObject(), List.of())));
        arr.add(tool("blocks.get", "Observe real blocks in a bounded box near the player.",
                blocksSchema()));
        arr.add(tool("entities.get", "Observe real nearby entities through a fresh snapshot.",
                entitiesSchema()));
        arr.add(tool("inventory.get", "Observe the real inventory snapshot (with optional timeoutMs).",
                inventorySchema()));
        arr.add(tool("container.get", "Observe the currently open container/menu snapshot (open=false when none).",
                containerSchema()));
        arr.add(tool("capabilities.get", "Query GeoPath3D capability matrix and mc-ai action/observation capabilities.",
                objectSchema(new JsonObject(), List.of())));
        JsonObject out = new JsonObject();
        out.add("tools", arr);
        return out;
    }

    private static JsonObject tool(String name, String description, JsonObject schema) {
        JsonObject t = new JsonObject();
        t.addProperty("name", name);
        t.addProperty("description", description);
        t.add("inputSchema", schema);
        return t;
    }

    private JsonObject callTool(JsonObject params) {
        String name = params.has("name") && params.get("name").isJsonPrimitive() ? params.get("name").getAsString() : "";
        if (!isAllowedTool(name)) {
            throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "unknown tool", name);
        }
        JsonObject args = params.has("arguments") && params.get("arguments").isJsonObject()
                ? params.getAsJsonObject("arguments") : new JsonObject();
        JsonObject result = new JsonObject();
        JsonArray content = new JsonArray();
        JsonObject text = new JsonObject();
        text.addProperty("type", "text");
        try {
            JsonObject data = dispatch(name, args);
            text.addProperty("text", data.toString());
            result.add("content", content);
            result.addProperty("isError", false);
        } catch (TaskException e) {
            JsonObject err = new JsonObject();
            err.addProperty("code", e.code().name());
            err.addProperty("message", e.getMessage());
            err.addProperty("detail", e.detail());
            text.addProperty("text", err.toString());
            result.addProperty("isError", true);
        } catch (RuntimeException e) {
            JsonObject err = new JsonObject();
            err.addProperty("code", TaskErrorCode.INTERNAL_ERROR.name());
            err.addProperty("message", String.valueOf(e));
            err.addProperty("detail", "");
            text.addProperty("text", err.toString());
            result.addProperty("isError", true);
        }
        content.add(text);
        result.add("content", content);
        return result;
    }

    private JsonObject dispatch(String method, JsonObject params) {
        long now = System.currentTimeMillis();
        return switch (method) {
            case "task.submit" -> manager.submit(params, now);
            case "task.get" -> manager.get(requiredTaskId(params));
            case "task.list" -> manager.list(params, now);
            case "task.pause" -> manager.pause(requiredTaskId(params), now);
            case "task.resume" -> manager.resume(requiredTaskId(params), now);
            case "task.modify" -> manager.modify(requiredTaskId(params), params, now);
            case "task.cancel" -> manager.cancel(requiredTaskId(params), now);
            case "task.get_result" -> manager.getResult(requiredTaskId(params));
            case "state.get" -> requireObservations().stateGet(now);
            case "blocks.get" -> requireObservations().blocksGet(params);
            case "entities.get" -> requireObservations().entitiesGet(params);
            case "inventory.get" -> requireObservations().inventoryGet(params);
            case "container.get" -> requireObservations().containerGet(params);
            case "capabilities.get" -> requireObservations().capabilitiesGet();
            case "client.command" -> clientCommand(params);
            case "service.metrics" -> serviceMetrics();
            default -> throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "unknown method", method);
        };
    }

    private JsonObject serviceMetrics() {
        JsonObject o = manager.serviceMetrics(System.currentTimeMillis());
        if (observations != null) {
            JsonObject om = observations.metrics();
            for (var e : om.entrySet()) o.add(e.getKey(), e.getValue());
        }
        Runtime rt = Runtime.getRuntime();
        o.addProperty("heapUsedBytes", rt.totalMemory() - rt.freeMemory());
        o.addProperty("heapCommittedBytes", rt.totalMemory());
        o.addProperty("threads", Thread.activeCount());
        long rss = -1;
        try {
            for (String line : java.nio.file.Files.readAllLines(java.nio.file.Path.of("/proc/self/status"))) {
                if (line.startsWith("VmRSS:")) {
                    rss = Long.parseLong(line.replaceAll("[^0-9]", "")) * 1024L;
                    break;
                }
            }
        } catch (IOException | RuntimeException ignored) {
            // non-Linux/unreadable -> -1
        }
        o.addProperty("rssBytes", rss);
        return o;
    }

    private JsonObject clientCommand(JsonObject params) {
        if (!allowTestCommands || commandSink == null) {
            throw new TaskException(TaskErrorCode.TASK_STATE_INVALID, "client.command disabled (test-only; start with --allow-test-commands)");
        }
        if (!params.has("type") || !params.get("type").isJsonPrimitive()) {
            throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "type required");
        }
        String type = params.get("type").getAsString();
        if (!"close_screen".equals(type) && !"open_inventory".equals(type)) {
            throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "unsupported test command", type);
        }
        commandSink.accept(type);
        JsonObject data = new JsonObject();
        data.addProperty("type", type);
        data.addProperty("queued", true);
        return data;
    }

    private static String requiredTaskId(JsonObject params) {
        if (!params.has("taskId") || !params.get("taskId").isJsonPrimitive()
                || params.get("taskId").getAsString().isBlank()) {
            throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "taskId required");
        }
        return params.get("taskId").getAsString();
    }

    private static JsonObject submitSchema() {
        JsonObject props = new JsonObject();
        props.add("requestId", prop("string"));
        props.add("idempotencyKey", prop("string"));
        props.add("clientId", prop("string"));
        props.add("priority", prop("integer"));
        props.add("timeoutMs", prop("integer"));
        props.add("stepTimeoutTicks", prop("integer"));
        props.add("program", prop("object"));
        JsonArray req = new JsonArray();
        req.add("requestId"); req.add("idempotencyKey"); req.add("program");
        return objectSchema(props, List.of("requestId", "idempotencyKey", "program"));
    }

    private static JsonObject taskIdSchema() {
        JsonObject props = new JsonObject();
        props.add("taskId", prop("string"));
        return objectSchema(props, List.of("taskId"));
    }

    private static JsonObject modifySchema() {
        JsonObject props = new JsonObject();
        props.add("taskId", prop("string"));
        props.add("expectedVersion", prop("integer"));
        props.add("program", prop("object"));
        return objectSchema(props, List.of("taskId", "expectedVersion", "program"));
    }

    private static boolean isAllowedTool(String name) {
        return name.startsWith("task.") || "state.get".equals(name) || "blocks.get".equals(name)
                || "entities.get".equals(name) || "inventory.get".equals(name) || "container.get".equals(name)
                || "capabilities.get".equals(name);
    }

    private ObservationBroker requireObservations() {
        if (observations == null) {
            throw new TaskException(TaskErrorCode.NOT_READY, "observation API is not attached to this endpoint");
        }
        return observations;
    }

    private static JsonObject containerSchema() {
        JsonObject props = new JsonObject();
        props.add("x", prop("integer")); props.add("y", prop("integer")); props.add("z", prop("integer"));
        props.add("timeoutMs", prop("integer"));
        return objectSchema(props, List.of());
    }

    private static JsonObject blocksSchema() {
        JsonObject props = new JsonObject();
        for (String key : new String[]{"minX", "minY", "minZ", "maxX", "maxY", "maxZ"}) {
            props.add(key, prop("integer"));
        }
        props.add("timeoutMs", prop("integer"));
        return objectSchema(props, List.of("minX", "minY", "minZ", "maxX", "maxY", "maxZ"));
    }

    private static JsonObject entitiesSchema() {
        JsonObject props = new JsonObject();
        props.add("radius", prop("integer"));
        props.add("timeoutMs", prop("integer"));
        return objectSchema(props, List.of());
    }

    private static JsonObject inventorySchema() {
        JsonObject props = new JsonObject();
        props.add("timeoutMs", prop("integer"));
        return objectSchema(props, List.of());
    }

    private static JsonObject prop(String type) {
        JsonObject p = new JsonObject();
        p.addProperty("type", type);
        return p;
    }

    private static JsonObject objectSchema(JsonObject props, List<String> required) {
        JsonObject s = new JsonObject();
        s.addProperty("type", "object");
        s.add("properties", props);
        if (!required.isEmpty()) {
            JsonArray a = new JsonArray();
            for (String r : required) a.add(r);
            s.add("required", a);
        }
        return s;
    }

    private JsonObject readBody(HttpExchange ex) throws IOException {
        ByteArrayOutputStream out = new ByteArrayOutputStream();
        try (InputStream in = ex.getRequestBody()) {
            byte[] buf = new byte[8192];
            int n;
            while ((n = in.read(buf)) >= 0) {
                out.write(buf, 0, n);
                if (out.size() > MAX_BODY) throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "request body too large", "max=" + MAX_BODY);
            }
        }
        try {
            JsonElement e = JsonParser.parseString(out.toString(StandardCharsets.UTF_8));
            if (!e.isJsonObject()) throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "JSON object required");
            return e.getAsJsonObject();
        } catch (TaskException e) {
            throw e;
        } catch (RuntimeException e) {
            throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "invalid JSON", String.valueOf(e));
        }
    }

    private boolean authorized(String header) {
        return header != null && header.equals("Bearer " + token);
    }

    private JsonObject errorRpc(String requestId, TaskErrorCode code, String message, String detail) {
        JsonObject out = new JsonObject();
        out.addProperty("protocolVersion", PROTOCOL_VERSION);
        out.addProperty("requestId", requestId);
        out.addProperty("ok", false);
        JsonObject err = new JsonObject();
        err.addProperty("code", code.name());
        err.addProperty("message", message);
        err.addProperty("detail", detail == null ? "" : detail);
        out.add("error", err);
        return out;
    }

    private static JsonObject mcpError(JsonElement id, int code, String message) {
        JsonObject out = new JsonObject();
        out.addProperty("jsonrpc", "2.0");
        out.add("id", id);
        JsonObject err = new JsonObject();
        err.addProperty("code", code);
        err.addProperty("message", message);
        out.add("error", err);
        return out;
    }

    private static void send(HttpExchange ex, int status, JsonObject body) throws IOException {
        byte[] bytes = body.toString().getBytes(StandardCharsets.UTF_8);
        ex.getResponseHeaders().set("Content-Type", "application/json; charset=utf-8");
        ex.sendResponseHeaders(status, bytes.length);
        try (OutputStream os = ex.getResponseBody()) {
            os.write(bytes);
        }
    }

    private static String randomToken() {
        byte[] b = new byte[32];
        new SecureRandom().nextBytes(b);
        StringBuilder sb = new StringBuilder();
        for (byte x : b) sb.append(String.format("%02x", x));
        return sb.toString();
    }
}
