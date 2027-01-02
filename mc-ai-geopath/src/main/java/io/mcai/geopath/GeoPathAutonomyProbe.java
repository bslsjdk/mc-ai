package io.mcai.geopath;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;

import java.net.URI;
import java.net.http.HttpClient;
import java.net.http.HttpRequest;
import java.net.http.HttpResponse;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.time.Duration;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.atomic.AtomicLong;

/**
 * Stage 7 real-client probe: external agent (HTTP /rpc + /mcp only) submits combined tasks with
 * navigation plus real game operations (SELECT_SLOT/BREAK_BLOCK/PLACE_BLOCK/USE_ITEM/
 * INTERACT_ENTITY), verifies runtime verification evidence, cancel/timeout/pause/failure/
 * mismatch/idempotency/real DIMENSION_CHANGED/disconnect, and runs a >=15 minute action soak.
 * Server fixture commands are coordinated through a file watched by the runner script; all game
 * operations and verification still go through the task service.
 */
public final class GeoPathAutonomyProbe {
    private static final Set<String> TERMINAL = Set.of("COMPLETED", "FAILED", "CANCELLED", "TIMEOUT", "REJECTED");
    private static final Set<String> TERMINAL_TASK = Set.of("COMPLETED", "FAILED", "CANCELLED", "TIMEOUT");
    private final HttpClient http = HttpClient.newBuilder().connectTimeout(Duration.ofSeconds(5)).build();
    private final AtomicLong ids = new AtomicLong();
    private String rpcUrl = "";
    private String mcpUrl = "";
    private String token = "";
    private Path fixtureRequest;
    private Path fixtureAck;
    private Path outDir;
    private long fixtureSeq = 0;
    private int failures = 0;
    private int checks = 0;
    private int fixtureWaitMs = 200;
    private Path snapshotsLog;
    private long servicePid = -1;

    private GeoPathAutonomyProbe() {
    }

    public static void main(String[] args) throws Exception {
        try {
            int code = run(args);
            if (code != 0) System.exit(code);
        } catch (Exception e) {
            System.err.println("GEO_AUTONOMY_PROBE_ERROR " + e);
            System.exit(2);
        }
    }

    static int run(String[] args) throws Exception {
        String api = null;
        String mode = "e2e";
        long overall = 420;
        long soakSeconds = 1800;
        String req = null, ack = null, out = null;
        long parsedServicePid = -1;
        for (int i = 0; i < args.length; i++) {
            switch (args[i]) {
                case "--api-endpoint" -> api = args[++i];
                case "--mode" -> mode = args[++i];
                case "--timeout" -> overall = Long.parseLong(args[++i]);
                case "--soak-seconds" -> soakSeconds = Long.parseLong(args[++i]);
                case "--fixture-request" -> req = args[++i];
                case "--fixture-ack" -> ack = args[++i];
                case "--out-dir" -> out = args[++i];
                case "--service-pid" -> { String v = args[++i]; if (!v.isBlank()) parsedServicePid = Long.parseLong(v); }
                default -> throw new IllegalArgumentException("unknown arg: " + args[i]);
            }
        }
        if (api == null) throw new IllegalArgumentException("--api-endpoint required");
        if (req == null || ack == null) throw new IllegalArgumentException("--fixture-request/--fixture-ack required");
        GeoPathAutonomyProbe p = new GeoPathAutonomyProbe();
        p.servicePid = parsedServicePid;
        p.fixtureRequest = Path.of(req);
        p.fixtureAck = Path.of(ack);
        p.outDir = out == null ? p.fixtureRequest.getParent() : Path.of(out);
        if (p.outDir != null) {
            Files.createDirectories(p.outDir);
            p.snapshotsLog = p.outDir.resolve("snapshots.log");
        }
        long deadline = System.currentTimeMillis() + overall * 1000L;
        Path apiPath = Path.of(api);
        while (!Files.isRegularFile(apiPath)) {
            if (System.currentTimeMillis() > deadline) throw new IllegalStateException("api endpoint not found");
            Thread.sleep(200);
        }
        JsonObject ep = JsonParser.parseString(Files.readString(apiPath)).getAsJsonObject();
        p.rpcUrl = ep.has("rpcUrl") ? ep.get("rpcUrl").getAsString() : ep.get("url").getAsString() + "/rpc";
        p.mcpUrl = ep.has("mcpUrl") ? ep.get("mcpUrl").getAsString() : ep.get("url").getAsString() + "/mcp";
        p.token = ep.get("token").getAsString();
        System.out.println("GEO_AUTONOMY_PROBE_READY url=" + p.rpcUrl + " mode=" + mode);
        System.out.flush();
        boolean ok;
        if ("e2e".equals(mode)) ok = p.runE2e(deadline);
        else if ("soak".equals(mode)) ok = p.runSoak(deadline, soakSeconds);
        else throw new IllegalArgumentException("unknown mode: " + mode);
        if (!ok || p.failures > 0) {
            System.err.println("GEO_AUTONOMY_PROBE_FAILED failures=" + p.failures + " checks=" + p.checks);
            return 1;
        }
        System.out.println("e2e".equals(mode) ? "GEO_AUTONOMY_PROBE_OK" : "GEO_AUTONOMY_PROBE_SOAK_OK");
        System.out.println("e2e".equals(mode) ? "TASK_AUTONOMY_E2E_OK" : "TASK_AUTONOMY_SOAK_OK");
        System.out.flush();
        return 0;
    }

    // ---------------------------------------------------------------- HTTP JSON-RPC / MCP

    private static final class ApiError extends Exception {
        private static final long serialVersionUID = 1L;
        final String code;
        final String detail;

        ApiError(String code, String message, String detail) {
            super(code + ": " + message);
            this.code = code;
            this.detail = detail == null ? "" : detail;
        }
    }

    private JsonObject post(String url, String body, boolean auth) throws Exception {
        HttpRequest.Builder b = HttpRequest.newBuilder(URI.create(url))
                .header("Content-Type", "application/json")
                .timeout(Duration.ofSeconds(20))
                .POST(HttpRequest.BodyPublishers.ofString(body, StandardCharsets.UTF_8));
        if (auth) b.header("Authorization", "Bearer " + token);
        HttpResponse<String> r = http.send(b.build(), HttpResponse.BodyHandlers.ofString(StandardCharsets.UTF_8));
        if (r.statusCode() == 401) throw new ApiError("UNAUTHORIZED", "HTTP 401", r.body());
        JsonObject o;
        try {
            o = JsonParser.parseString(r.body()).getAsJsonObject();
        } catch (Exception e) {
            throw new ApiError("HTTP_" + r.statusCode(), "non-json", r.body());
        }
        return o;
    }

    private JsonObject rpc(String method, JsonObject params) throws Exception {
        JsonObject req = new JsonObject();
        req.addProperty("protocolVersion", "1.0");
        req.addProperty("requestId", "action-probe-" + ids.incrementAndGet());
        req.addProperty("method", method);
        req.add("params", params == null ? new JsonObject() : params);
        JsonObject obj = post(rpcUrl, req.toString(), true);
        if (obj.has("ok") && obj.get("ok").getAsBoolean()) {
            return obj.has("data") && obj.get("data").isJsonObject() ? obj.getAsJsonObject("data") : new JsonObject();
        }
        JsonObject err = obj.has("error") && obj.get("error").isJsonObject()
                ? obj.getAsJsonObject("error") : new JsonObject();
        throw new ApiError(err.has("code") ? err.get("code").getAsString() : "ERROR",
                err.has("message") ? err.get("message").getAsString() : obj.toString(),
                err.has("detail") && !err.get("detail").isJsonNull() ? err.get("detail").getAsString() : "");
    }

    private JsonObject mcp(String method, JsonObject params) throws Exception {
        JsonObject req = new JsonObject();
        req.addProperty("jsonrpc", "2.0");
        req.addProperty("id", ids.incrementAndGet());
        req.addProperty("method", method);
        req.add("params", params == null ? new JsonObject() : params);
        JsonObject resp = post(mcpUrl, req.toString(), true);
        if (resp.has("error") && !resp.get("error").isJsonNull()) {
            JsonObject e = resp.getAsJsonObject("error");
            throw new ApiError(e.has("code") ? String.valueOf(e.get("code")) : "MCP_ERROR",
                    e.has("message") ? e.get("message").getAsString() : resp.toString(), "");
        }
        return resp.has("result") && resp.get("result").isJsonObject()
                ? resp.getAsJsonObject("result") : new JsonObject();
    }

    private JsonObject mcpTool(String name, JsonObject args) throws Exception {
        JsonObject params = new JsonObject();
        params.addProperty("name", name);
        params.add("arguments", args);
        JsonObject r = mcp("tools/call", params);
        if (!r.has("content") || !r.get("content").isJsonArray() || r.getAsJsonArray("content").isEmpty()) {
            throw new ApiError("MCP_ERROR", "tools/call missing content", r.toString());
        }
        String text = r.getAsJsonArray("content").get(0).getAsJsonObject().get("text").getAsString();
        return JsonParser.parseString(text).getAsJsonObject();
    }

    private JsonObject mcpSubmit(String key, JsonObject program, Integer priority, Long timeoutMs) throws Exception {
        JsonObject params = new JsonObject();
        params.addProperty("requestId", "req-" + ids.incrementAndGet());
        params.addProperty("idempotencyKey", key);
        if (priority != null) params.addProperty("priority", priority);
        if (timeoutMs != null) params.addProperty("timeoutMs", timeoutMs);
        params.add("program", program);
        return mcpTool("task.submit", params);
    }

    private JsonObject submit(String key, JsonObject program, Integer priority, Long timeoutMs) throws Exception {
        JsonObject params = new JsonObject();
        params.addProperty("requestId", "req-" + ids.incrementAndGet());
        params.addProperty("idempotencyKey", key);
        if (priority != null) params.addProperty("priority", priority);
        if (timeoutMs != null) params.addProperty("timeoutMs", timeoutMs);
        params.add("program", program);
        return rpc("task.submit", params);
    }

    private JsonObject submitWithRequestId(String requestId, String key, JsonObject program, Long timeoutMs) throws Exception {
        JsonObject params = new JsonObject();
        params.addProperty("requestId", requestId);
        params.addProperty("idempotencyKey", key);
        if (timeoutMs != null) params.addProperty("timeoutMs", timeoutMs);
        params.add("program", program);
        return rpc("task.submit", params);
    }

    private JsonObject get(String taskId) throws Exception {
        JsonObject p = new JsonObject();
        p.addProperty("taskId", taskId);
        return rpc("task.get", p);
    }

    private JsonObject getResult(String taskId) throws Exception {
        JsonObject p = new JsonObject();
        p.addProperty("taskId", taskId);
        return rpc("task.get_result", p);
    }

    private JsonObject cancelTask(String taskId) throws Exception {
        JsonObject p = new JsonObject();
        p.addProperty("taskId", taskId);
        return rpc("task.cancel", p);
    }

    private JsonObject pauseTask(String taskId) throws Exception {
        JsonObject p = new JsonObject();
        p.addProperty("taskId", taskId);
        return rpc("task.pause", p);
    }

    private JsonObject resumeTask(String taskId) throws Exception {
        JsonObject p = new JsonObject();
        p.addProperty("taskId", taskId);
        return rpc("task.resume", p);
    }

    private JsonObject serviceMetrics() throws Exception {
        return rpc("service.metrics", new JsonObject());
    }

    private static String state(JsonObject snap) {
        return snap != null && snap.has("state") && !snap.get("state").isJsonNull()
                ? snap.get("state").getAsString() : "";
    }

    private static String errorCode(JsonObject snap) {
        if (snap == null) return "";
        if (snap.has("errorCode") && snap.get("errorCode").isJsonPrimitive()) {
            String v = snap.get("errorCode").getAsString();
            if (!v.isBlank()) return v;
        }
        if (snap.has("error") && snap.get("error").isJsonObject()) {
            JsonObject e = snap.getAsJsonObject("error");
            return e.has("code") ? e.get("code").getAsString() : "";
        }
        return "";
    }

    private static String lastErrorCode(JsonObject snap) {
        if (snap != null && snap.has("lastErrorCode") && snap.get("lastErrorCode").isJsonPrimitive()) {
            return snap.get("lastErrorCode").getAsString();
        }
        return "";
    }

    private static String taskId(JsonObject snap) {
        return snap != null && snap.has("taskId") ? snap.get("taskId").getAsString() : "";
    }

    private static JsonObject player(JsonObject snap) {
        return snap != null && snap.has("player") && snap.get("player").isJsonObject()
                ? snap.getAsJsonObject("player") : null;
    }

    private static double pd(JsonObject o, String key) {
        return o != null && o.has(key) ? o.get(key).getAsDouble() : Double.NaN;
    }

    private JsonObject waitState(String taskId, Set<String> states, long timeoutMs) throws Exception {
        long deadline = System.currentTimeMillis() + timeoutMs;
        JsonObject last = null;
        while (System.currentTimeMillis() < deadline) {
            last = get(taskId);
            if (states.contains(state(last))) return last;
            Thread.sleep(80);
        }
        return last;
    }

    private JsonObject waitTerminal(String taskId, long timeoutMs) throws Exception {
        return waitState(taskId, TERMINAL_TASK, timeoutMs);
    }

    private JsonObject waitReady(long timeoutMs) throws Exception {
        long deadline = System.currentTimeMillis() + timeoutMs;
        ApiError lastErr = null;
        while (System.currentTimeMillis() < deadline) {
            try {
                String key = "warmup-" + System.nanoTime();
                JsonObject snap = submit(key, programOf(waitNode(1)), null, 15000L);
                JsonObject done = waitTerminal(taskId(snap), 8000L);
                if ("COMPLETED".equals(state(done))) return done;
            } catch (ApiError e) {
                lastErr = e;
                if (!"NOT_READY".equals(e.code) && !"CLIENT_DISCONNECTED".equals(e.code)) throw e;
            }
            Thread.sleep(250);
        }
        throw new IllegalStateException("client never became ready: " + (lastErr == null ? "" : lastErr.code + ": " + lastErr.getMessage()));
    }

    private void scenario(String name, boolean ok, String detail) {
        checks++;
        if (!ok) failures++;
        System.out.println("GEO_AUTONOMY_PROBE_SCENARIO name=" + name + " ok=" + ok + " " + detail);
        System.out.flush();
    }

    // ---------------------------------------------------------------- AST builders

    private static JsonObject obj() { return new JsonObject(); }

    private static JsonObject node(String type) {
        JsonObject o = new JsonObject();
        o.addProperty("type", type);
        return o;
    }

    private static JsonObject waitNode(int ticks) {
        JsonObject n = node("WAIT");
        n.addProperty("ticks", ticks);
        return n;
    }

    private static JsonObject seq(JsonObject... nodes) {
        JsonObject n = node("SEQUENCE");
        JsonArray a = new JsonArray();
        for (JsonObject x : nodes) a.add(x);
        n.add("steps", a);
        return n;
    }

    private static JsonObject programOf(JsonObject root) {
        JsonObject p = new JsonObject();
        p.add("root", root);
        return p;
    }

    private static JsonObject pos(int x, int y, int z) {
        JsonObject p = new JsonObject();
        p.addProperty("x", x); p.addProperty("y", y); p.addProperty("z", z);
        return p;
    }

    private static JsonObject selectSlot(int slot) {
        JsonObject n = node("SELECT_SLOT");
        n.addProperty("slot", slot);
        return n;
    }

    private static JsonObject breakBlock(int x, int y, int z, String face, long timeoutMs) {
        JsonObject n = node("BREAK_BLOCK");
        n.add("position", pos(x, y, z));
        if (face != null) n.addProperty("face", face);
        if (timeoutMs > 0) n.addProperty("timeoutMs", timeoutMs);
        return n;
    }

    private static JsonObject placeBlock(int x, int y, int z, String block, String face, int slot, long timeoutMs) {
        JsonObject n = node("PLACE_BLOCK");
        n.add("position", pos(x, y, z));
        n.addProperty("block", block);
        if (face != null) n.addProperty("face", face);
        if (slot >= 0) n.addProperty("slot", slot);
        if (timeoutMs > 0) n.addProperty("timeoutMs", timeoutMs);
        return n;
    }

    private static JsonObject useItem(String item, String hand, int holdTicks, long timeoutMs) {
        JsonObject n = node("USE_ITEM");
        n.addProperty("item", item);
        if (hand != null) n.addProperty("hand", hand);
        if (holdTicks > 1) n.addProperty("holdTicks", holdTicks);
        if (timeoutMs > 0) n.addProperty("timeoutMs", timeoutMs);
        return n;
    }

    private static JsonObject interactEntity(JsonElement entityId, String entityType, String hand,
                                             JsonObject expect, long timeoutMs) {
        JsonObject n = node("INTERACT_ENTITY");
        if (entityId != null) n.add("entityId", entityId);
        if (entityType != null) n.addProperty("entityType", entityType);
        if (hand != null) n.addProperty("hand", hand);
        if (expect != null) n.add("expect", expect);
        if (timeoutMs > 0) n.addProperty("timeoutMs", timeoutMs);
        return n;
    }

    private static JsonObject lookAt(float yaw, float pitch) {
        JsonObject n = node("LOOK_AT");
        n.addProperty("yaw", yaw);
        n.addProperty("pitch", pitch);
        return n;
    }

    private static JsonObject moveNode(double x, double y, double z) {
        JsonObject n = node("MOVE");
        n.addProperty("mode", "WALK");
        JsonObject t = node("WORLD_POSITION");
        t.addProperty("x", x); t.addProperty("y", y); t.addProperty("z", z);
        n.add("target", t);
        return n;
    }

    private void saveSnapshot(String tag, JsonObject snap) {
        if (snapshotsLog == null) return;
        try {
            JsonObject rec = new JsonObject();
            rec.addProperty("tag", tag);
            rec.add("snapshot", snap);
            Files.writeString(snapshotsLog, rec + "\n", StandardCharsets.UTF_8,
                    java.nio.file.StandardOpenOption.CREATE, java.nio.file.StandardOpenOption.APPEND);
        } catch (Exception ignored) {
        }
    }

    // ---------------------------------------------------------------- fixture file protocol

    /**
     * Writes server-stdin fixture commands for the runner script to forward to the dedicated
     * server, then waits for the ack file. This only prepares the test world/items/entities;
     * all game operations and verification go through the task service.
     */
    private void fixture(List<String> commands) throws Exception {
        fixtureSeq++;
        long seq = fixtureSeq;
        StringBuilder sb = new StringBuilder();
        sb.append(seq).append('\n');
        for (String c : commands) sb.append(c).append('\n');
        Path tmp = Path.of(fixtureRequest + ".tmp");
        Files.writeString(tmp, sb.toString(), StandardCharsets.UTF_8);
        try {
            Files.move(tmp, fixtureRequest, java.nio.file.StandardCopyOption.REPLACE_EXISTING,
                    java.nio.file.StandardCopyOption.ATOMIC_MOVE);
        } catch (Exception e) {
            Files.move(tmp, fixtureRequest, java.nio.file.StandardCopyOption.REPLACE_EXISTING);
        }
        long deadline = System.currentTimeMillis() + 15000L;
        while (System.currentTimeMillis() < deadline) {
            if (Files.isRegularFile(fixtureAck)) {
                String txt = Files.readString(fixtureAck, StandardCharsets.UTF_8).trim();
                if (txt.equals(String.valueOf(seq))) break;
            }
            Thread.sleep(60);
        }
        if (!Files.isRegularFile(fixtureAck) || !Files.readString(fixtureAck).trim().equals(String.valueOf(seq))) {
            throw new IllegalStateException("fixture ack timeout for seq " + seq);
        }
        Thread.sleep(fixtureWaitMs);
    }

    private List<String> baseFixture(int bx, int by, int bz) {
        List<String> cmds = new ArrayList<>();
        // Kill ALL non-player entities (items, cow, and wild passive mobs that could occupy the
        // placement target and make client BlockItem.canPlace fail with placement=null).
        cmds.add("kill @e[type=!minecraft:player]");
        cmds.add("clear Tester");
        // Deterministic hotbar slots: slots 0/1/2/3. milk_bucket max stack is 1, so never give 2
        // with /give (it would occupy two slots and push the empty bucket out of slot 3).
        cmds.add("item replace entity Tester hotbar.0 with minecraft:iron_pickaxe 1");
        cmds.add("item replace entity Tester hotbar.1 with minecraft:cobblestone 64");
        cmds.add("item replace entity Tester hotbar.2 with minecraft:milk_bucket 1");
        cmds.add("item replace entity Tester hotbar.3 with minecraft:bucket 1");
        cmds.add("setblock " + (bx + 2) + " " + by + " " + bz + " minecraft:stone");
        cmds.add("setblock " + (bx + 2) + " " + by + " " + (bz + 2) + " minecraft:air");
        cmds.add("setblock " + (bx + 2) + " " + by + " " + (bz - 2) + " minecraft:stone");
        cmds.add("setblock " + (bx + 1) + " " + by + " " + (bz - 3) + " minecraft:cobblestone");
        cmds.add("summon minecraft:cow " + (bx + 0.5) + " " + by + " " + (bz + 2.5)
                + " {NoAI:1b,Silent:1b,PersistenceRequired:1b}");
        return cmds;
    }

    private List<String> resetBase(int bx, int by, int bz) {
        return baseFixture(bx, by, bz);
    }

    // ---------------------------------------------------------------- action/verification helpers

    private static String brief(JsonObject snap) {
        if (snap == null) return "snapshot=null";
        return "state=" + state(snap) + " errorCode=" + errorCode(snap)
                + " error=" + snap.get("error")
                + " lastActionResult=" + snap.get("lastActionResult")
                + " verificationState=" + snap.get("verificationState")
                + " currentAction=" + snap.get("currentAction")
                + " actions=" + snap.get("actions")
                + " progress=" + snap.get("progress")
                + " player=" + snap.get("player");
    }

    private static Map<String, JsonObject> actionsByType(JsonObject snap) {
        Map<String, JsonObject> out = new LinkedHashMap<>();
        if (snap == null || !snap.has("actions") || !snap.get("actions").isJsonArray()) return out;
        for (JsonElement e : snap.getAsJsonArray("actions")) {
            if (!e.isJsonObject()) continue;
            JsonObject a = e.getAsJsonObject();
            String type = a.has("operationType") && !a.get("operationType").isJsonNull()
                    ? a.get("operationType").getAsString() : "";
            if (!type.isEmpty()) out.put(type, a);
        }
        return out;
    }

    private static String actionVerification(JsonObject snap, String operationType) {
        JsonObject a = actionsByType(snap).get(operationType);
        if (a == null) return "";
        return a.has("verificationState") && !a.get("verificationState").isJsonNull()
                ? a.get("verificationState").getAsString() : "";
    }

    private static String actionState(JsonObject snap, String operationType) {
        JsonObject a = actionsByType(snap).get(operationType);
        if (a == null) return "";
        return a.has("operationState") && !a.get("operationState").isJsonNull()
                ? a.get("operationState").getAsString() : "";
    }

    private static boolean allVerified(JsonObject snap, String... types) {
        for (String t : types) {
            if (!"VERIFIED".equals(actionVerification(snap, t))) return false;
        }
        return true;
    }

    private static String actionErrorCode(JsonObject snap, String operationType) {
        JsonObject a = actionsByType(snap).get(operationType);
        if (a == null || !a.has("errorCode") || a.get("errorCode").isJsonNull()) return "";
        return a.get("errorCode").getAsString();
    }

    private static String verificationDetail(JsonObject snap) {
        Map<String, JsonObject> as = actionsByType(snap);
        StringBuilder sb = new StringBuilder();
        for (var e : as.entrySet()) {
            JsonObject a = e.getValue();
            if (sb.length() > 0) sb.append("; ");
            sb.append(e.getKey()).append('=').append(actionState(snap, e.getKey()))
                    .append('/').append(actionVerification(snap, e.getKey()));
            if (a.has("verificationDetails") && !a.get("verificationDetails").isJsonNull()) {
                sb.append(":").append(a.get("verificationDetails"));
            }
            if (a.has("errorCode") && !a.get("errorCode").isJsonNull()) {
                sb.append("!").append(a.get("errorCode"));
            }
        }
        return sb.toString();
    }

    private static long currentActionStartedMs(JsonObject snap) {
        if (snap == null || !snap.has("currentAction") || !snap.get("currentAction").isJsonObject()) return -1;
        JsonObject a = snap.getAsJsonObject("currentAction");
        return a.has("startedAtMs") && !a.get("startedAtMs").isJsonNull() ? a.get("startedAtMs").getAsLong() : -1;
    }

    private JsonObject waitActionRunning(String taskId, String operationType, long timeoutMs) throws Exception {
        long deadline = System.currentTimeMillis() + timeoutMs;
        JsonObject last = null;
        while (System.currentTimeMillis() < deadline) {
            last = get(taskId);
            String s = state(last);
            if (TERMINAL_TASK.contains(s)) return last;
            if (last.has("currentAction") && last.get("currentAction").isJsonObject()) {
                JsonObject ca = last.getAsJsonObject("currentAction");
                String ot = ca.has("operationType") ? ca.get("operationType").getAsString() : "";
                String os = ca.has("operationState") ? ca.get("operationState").getAsString() : "";
                boolean accepted = ca.has("clientAccepted") && ca.get("clientAccepted").isJsonPrimitive()
                        && ca.get("clientAccepted").getAsBoolean();
                boolean hasResult = ca.has("executionResult") && !ca.get("executionResult").isJsonNull()
                        && !ca.get("executionResult").getAsString().isBlank();
                if ((operationType == null || operationType.equals(ot)) && "RUNNING".equals(os)
                        && (accepted || hasResult)) return last;
            }
            Thread.sleep(60);
        }
        return last;
    }


    // ---------------------------------------------------------------- Stage 8 observation helpers

    private interface Call {
        JsonObject run() throws Exception;
    }

    private static String errCodeOf(Call call) {
        try {
            call.run();
            return "";
        } catch (ApiError e) {
            return e.code;
        } catch (Exception e) {
            return "EXCEPTION:" + e;
        }
    }

    private static JsonObject blockBox(int bx, int by, int bz) {
        JsonObject q = new JsonObject();
        q.addProperty("minX", bx - 1);
        q.addProperty("minY", by);
        q.addProperty("minZ", bz - 4);
        q.addProperty("maxX", bx + 4);
        q.addProperty("maxY", by + 2);
        q.addProperty("maxZ", bz + 3);
        q.addProperty("timeoutMs", 3000);
        return q;
    }

    private static String blockToken(JsonObject blocks, int x, int y, int z) {
        if (blocks == null) return "";
        if (blocks.has("blocks") && blocks.get("blocks").isJsonArray()) {
            for (JsonElement e : blocks.getAsJsonArray("blocks")) {
                if (!e.isJsonObject()) continue;
                JsonObject o = e.getAsJsonObject();
                if (o.has("x") && o.has("y") && o.has("z")
                        && o.get("x").getAsInt() == x && o.get("y").getAsInt() == y && o.get("z").getAsInt() == z) {
                    for (String k : new String[]{"block", "blockId", "id", "stateId"}) {
                        if (o.has(k) && !o.get(k).isJsonNull()) return o.get(k).getAsString();
                    }
                }
            }
        }
        if (blocks.has("blocks") && blocks.get("blocks").isJsonObject()) {
            JsonObject map = blocks.getAsJsonObject("blocks");
            for (String k : new String[]{x + "," + y + "," + z, x + "_" + y + "_" + z}) {
                if (map.has(k)) {
                    JsonElement v = map.get(k);
                    if (v.isJsonObject()) {
                        for (String kk : new String[]{"block", "blockId", "id", "stateId"}) {
                            if (v.getAsJsonObject().has(kk)) return v.getAsJsonObject().get(kk).getAsString();
                        }
                    }
                    return v.getAsString();
                }
            }
        }
        if (blocks.has("states") && blocks.get("states").isJsonArray()) {
            int minX = blocks.has("minX") ? blocks.get("minX").getAsInt() : 0;
            int minY = blocks.has("minY") ? blocks.get("minY").getAsInt() : 0;
            int minZ = blocks.has("minZ") ? blocks.get("minZ").getAsInt() : 0;
            int sizeX = blocks.has("sizeX") ? blocks.get("sizeX").getAsInt() : 0;
            int sizeY = blocks.has("sizeY") ? blocks.get("sizeY").getAsInt() : 0;
            int sizeZ = blocks.has("sizeZ") ? blocks.get("sizeZ").getAsInt() : 0;
            int ix = x - minX, iy = y - minY, iz = z - minZ;
            if (ix < 0 || iy < 0 || iz < 0 || ix >= sizeX || iy >= sizeY || iz >= sizeZ) return "";
            int idx = (iy * sizeZ + iz) * sizeX + ix;
            JsonArray states = blocks.getAsJsonArray("states");
            if (idx >= states.size()) return "";
            String raw = states.get(idx).getAsString();
            if (blocks.has("blockIds") && blocks.get("blockIds").isJsonObject()) {
                JsonObject map = blocks.getAsJsonObject("blockIds");
                if (map.has(raw)) return map.get(raw).getAsString();
                if (blocks.get("blockIds").isJsonArray()) {
                    try {
                        int id = Integer.parseInt(raw);
                        JsonArray arr = blocks.getAsJsonArray("blockIds");
                        if (id >= 0 && id < arr.size()) return arr.get(id).getAsString();
                    } catch (Exception ignored) {
                    }
                }
            }
            if (blocks.has("stateNames") && blocks.get("stateNames").isJsonArray()) {
                try {
                    int id = Integer.parseInt(raw);
                    JsonArray arr = blocks.getAsJsonArray("stateNames");
                    if (id >= 0 && id < arr.size()) return arr.get(id).getAsString();
                } catch (Exception ignored) {
                }
            }
            return "state:" + raw;
        }
        return "";
    }

    private static JsonObject slotByIndex(JsonObject inv, int slot) {
        if (inv == null || !inv.has("slots") || !inv.get("slots").isJsonArray()) return null;
        for (JsonElement e : inv.getAsJsonArray("slots")) {
            if (!e.isJsonObject()) continue;
            JsonObject o = e.getAsJsonObject();
            if (o.has("slot") && o.get("slot").getAsInt() == slot) return o;
        }
        return null;
    }

    private static int invCount(JsonObject inv, String itemId) {
        int total = 0;
        if (inv == null || !inv.has("slots") || !inv.get("slots").isJsonArray()) return 0;
        for (JsonElement e : inv.getAsJsonArray("slots")) {
            if (!e.isJsonObject()) continue;
            JsonObject o = e.getAsJsonObject();
            if (o.has("itemId") && itemId.equals(o.get("itemId").getAsString())
                    && o.has("count")) total += o.get("count").getAsInt();
        }
        return total;
    }

    private static JsonObject findCow(JsonObject ents) {
        if (ents == null || !ents.has("entities") || !ents.get("entities").isJsonArray()) return null;
        for (JsonElement e : ents.getAsJsonArray("entities")) {
            if (!e.isJsonObject()) continue;
            JsonObject o = e.getAsJsonObject();
            if (o.has("type") && "minecraft:cow".equals(o.get("type").getAsString())) return o;
        }
        return null;
    }

    private static String obsPlayer(JsonObject stateObs) {
        JsonObject p = stateObs != null && stateObs.has("player") && stateObs.get("player").isJsonObject()
                ? stateObs.getAsJsonObject("player") : null;
        if (p == null) return "";
        return String.format(Locale.ROOT, "%.2f,%.2f,%.2f", p.has("x") ? p.get("x").getAsDouble() : 0,
                p.has("y") ? p.get("y").getAsDouble() : 0, p.has("z") ? p.get("z").getAsDouble() : 0);
    }

    private JsonObject observeState() throws Exception {
        return mcpTool("state.get", new JsonObject());
    }

    private JsonObject observeInventory() throws Exception {
        return rpc("inventory.get", new JsonObject());
    }

    private JsonObject observeContainer() throws Exception {
        return rpc("container.get", new JsonObject());
    }

    private static java.util.List<Integer> containerSlotsOf(JsonObject snap, String itemId) {
        java.util.List<Integer> out = new java.util.ArrayList<>();
        if (snap == null || !snap.has("slots") || !snap.get("slots").isJsonArray()) return out;
        for (JsonElement e : snap.getAsJsonArray("slots")) {
            if (!e.isJsonObject()) continue;
            JsonObject o = e.getAsJsonObject();
            if (o.has("slot") && o.has("itemId") && itemId.equals(o.get("itemId").getAsString())) out.add(o.get("slot").getAsInt());
        }
        return out;
    }

    private static int containerSlotOf(JsonObject snap, String itemId) {
        if (snap == null || !snap.has("slots") || !snap.get("slots").isJsonArray()) return -1;
        for (JsonElement e : snap.getAsJsonArray("slots")) {
            if (!e.isJsonObject()) continue;
            JsonObject o = e.getAsJsonObject();
            if (o.has("slot") && o.has("itemId") && itemId.equals(o.get("itemId").getAsString())) {
                return o.get("slot").getAsInt();
            }
        }
        return -1;
    }

    private JsonObject observeEntities(int radius) throws Exception {
        JsonObject q = new JsonObject();
        q.addProperty("radius", radius);
        return mcpTool("entities.get", q);
    }

    private JsonObject observeBlocks(JsonObject query) throws Exception {
        return mcpTool("blocks.get", query);
    }

    private static String actionFlag(JsonObject snap, String operationType, String key) {
        JsonObject a = actionsByType(snap).get(operationType);
        if (a == null || !a.has(key) || a.get(key).isJsonNull()) return "";
        return a.get(key).getAsString();
    }

    private static boolean actionAccepted(JsonObject snap, String operationType) {
        JsonObject a = actionsByType(snap).get(operationType);
        return a != null && a.has("clientAccepted") && a.get("clientAccepted").isJsonPrimitive()
                && a.get("clientAccepted").getAsBoolean();
    }

    // ---------------------------------------------------------------- E2E

    private boolean runE2e(long deadline) throws Exception {
        int unauth = 0;
        try {
            post(rpcUrl, "{\"protocolVersion\":\"1.0\",\"requestId\":\"u1\",\"method\":\"task.list\",\"params\":{}}", false);
        } catch (ApiError e) {
            unauth = "UNAUTHORIZED".equals(e.code) ? 401 : 0;
        }
        scenario("auth_required", unauth == 401, "http=" + unauth);
        JsonObject tools = mcp("tools/list", new JsonObject());
        java.util.Set<String> toolNames = new java.util.HashSet<>();
        if (tools.has("tools") && tools.get("tools").isJsonArray()) {
            for (JsonElement e : tools.getAsJsonArray("tools")) {
                if (e.isJsonObject() && e.getAsJsonObject().has("name")) {
                    toolNames.add(e.getAsJsonObject().get("name").getAsString());
                }
            }
        }
        boolean toolsOk = toolNames.contains("state.get") && toolNames.contains("inventory.get")
                && toolNames.contains("entities.get") && toolNames.contains("blocks.get")
                && toolNames.contains("container.get") && toolNames.contains("capabilities.get")
                && toolNames.contains("task.submit") && toolNames.contains("task.get");
        scenario("observation_tools_listed", toolsOk, "tools=" + toolNames);

        JsonObject warm = waitReady(30000);
        JsonObject wp = player(warm);
        if (wp == null) throw new IllegalStateException("warmup has no player");
        int bx = (int) Math.floor(pd(wp, "x"));
        int by = (int) Math.floor(pd(wp, "y"));
        int bz = (int) Math.floor(pd(wp, "z"));
        System.out.println("GEO_AUTONOMY_PROBE_CLIENT_START x=" + pd(wp, "x") + " y=" + pd(wp, "y")
                + " z=" + pd(wp, "z") + " bx=" + bx + " by=" + by + " bz=" + bz);
        System.out.flush();
        int breakPosX = bx + 2, breakPosY = by, breakPosZ = bz;
        int placeX = bx + 2, placeY = by, placeZ = bz + 2;
        int occupiedX = bx + 2, occupiedY = by, occupiedZ = bz - 2;
        int cobbleRefX = bx + 1, cobbleRefY = by, cobbleRefZ = bz - 3;
        int airRefY = by + 2;
        fixture(resetBase(bx, by, bz));

        // 1) real observation API values
        JsonObject stObs = observeState();
        JsonObject stPlayer = stObs.has("player") && stObs.get("player").isJsonObject()
                ? stObs.getAsJsonObject("player") : new JsonObject();
        String stateSession = stObs.has("sessionId") ? stObs.get("sessionId").getAsString() : "";
        String stateWorld = stObs.has("worldToken") ? stObs.get("worldToken").getAsString() : "";
        String stateDim = stObs.has("dimension") ? stObs.get("dimension").getAsString() : "";
        boolean stateOk = "state".equals(stObs.has("type") ? stObs.get("type").getAsString() : "")
                && stObs.has("clientId") && stObs.has("sessionId") && stObs.has("worldToken")
                && stObs.has("dimension") && stObs.get("connected").getAsBoolean()
                && stObs.get("fresh").getAsBoolean()
                && stObs.has("observedAtMs") && stObs.get("observedAtMs").getAsLong() > 0
                && stObs.has("ageMs") && stObs.get("ageMs").getAsLong() >= 0
                && stObs.has("tick") && stObs.get("tick").getAsLong() > 0
                && Math.abs(pd(stPlayer, "x") - pd(wp, "x")) <= 1.0
                && Math.abs(pd(stPlayer, "z") - pd(wp, "z")) <= 1.0
                && !stateSession.isBlank() && !stateWorld.isBlank() && !stateDim.isBlank();
        scenario("state_get_values", stateOk,
                "session=" + stateSession + " world=" + stateWorld + " dim=" + stateDim
                        + " player=" + obsPlayer(stObs) + " ageMs=" + stObs.get("ageMs")
                        + " fresh=" + stObs.get("fresh") + " connected=" + stObs.get("connected"));

        boolean envOk = stPlayer.has("timeOfDay") && stPlayer.has("rainLevel")
                && stPlayer.has("thunderLevel") && stPlayer.has("difficulty")
                && stPlayer.get("timeOfDay").isJsonPrimitive()
                && stPlayer.get("rainLevel").isJsonPrimitive()
                && stPlayer.get("thunderLevel").isJsonPrimitive()
                && stPlayer.get("difficulty").isJsonPrimitive()
                && stPlayer.get("timeOfDay").getAsLong() >= 0 && stPlayer.get("timeOfDay").getAsLong() <= 24000
                && stPlayer.get("rainLevel").getAsDouble() >= 0.0 && stPlayer.get("rainLevel").getAsDouble() <= 1.0
                && stPlayer.get("thunderLevel").getAsDouble() >= 0.0 && stPlayer.get("thunderLevel").getAsDouble() <= 1.0
                && !stPlayer.get("difficulty").getAsString().isBlank();
        scenario("state_environment_values", envOk,
                "timeOfDay=" + stPlayer.get("timeOfDay") + " rainLevel=" + stPlayer.get("rainLevel")
                        + " thunderLevel=" + stPlayer.get("thunderLevel") + " difficulty=" + stPlayer.get("difficulty"));

        JsonObject caps = mcpTool("capabilities.get", new JsonObject());
        JsonObject capsGeo = caps.has("geopath3d") && caps.get("geopath3d").isJsonObject()
                ? caps.getAsJsonObject("geopath3d") : new JsonObject();
        JsonObject capsModes = capsGeo.has("requestModeSupported") && capsGeo.get("requestModeSupported").isJsonObject()
                ? capsGeo.getAsJsonObject("requestModeSupported") : new JsonObject();
        boolean capsOk = caps.has("geopath3dVersion") && caps.get("geopath3dVersion").isJsonPrimitive()
                && "0.6.0".equals(caps.get("geopath3dVersion").getAsString())
                && capsGeo.has("entries") && capsGeo.get("entries").isJsonArray()
                && capsGeo.get("entries").getAsJsonArray().size() > 0
                && capsGeo.has("unsupported") && capsGeo.get("unsupported").isJsonArray()
                && capsModes.has("WALK") && capsModes.get("WALK").getAsBoolean()
                && capsModes.has("SWIM") && !capsModes.get("SWIM").getAsBoolean()
                && caps.has("mcai") && caps.getAsJsonObject("mcai").has("actions")
                && caps.getAsJsonObject("mcai").getAsJsonArray("actions").size() >= 12
                && caps.getAsJsonObject("mcai").getAsJsonArray("actions").toString().contains("attack_entity")
                && caps.getAsJsonObject("mcai").getAsJsonArray("actions").toString().contains("drop_item")
                && caps.getAsJsonObject("mcai").getAsJsonArray("actions").toString().contains("open_inventory")
                && caps.getAsJsonObject("mcai").getAsJsonArray("actions").toString().contains("click_slot");
        scenario("capabilities_get", capsOk,
                "version=" + caps.get("geopath3dVersion") + " entries="
                        + (capsGeo.has("entries") ? capsGeo.getAsJsonArray("entries").size() : "?")
                        + " swimRequestMode=" + capsModes.get("SWIM")
                        + " actions=" + (caps.has("mcai") ? caps.getAsJsonObject("mcai").get("actions") : "?"));

        JsonObject invObs = observeInventory();
        JsonObject slot0 = slotByIndex(invObs, 0), slot1 = slotByIndex(invObs, 1);
        JsonObject slot2 = slotByIndex(invObs, 2), slot3 = slotByIndex(invObs, 3);
        boolean invOk = invObs.has("slots") && invObs.get("slots").isJsonArray()
                && invObs.has("selectedSlot")
                && slot0 != null && "minecraft:iron_pickaxe".equals(slot0.get("itemId").getAsString())
                && slot1 != null && "minecraft:cobblestone".equals(slot1.get("itemId").getAsString())
                && slot1.get("count").getAsInt() == 64
                && slot2 != null && "minecraft:milk_bucket".equals(slot2.get("itemId").getAsString())
                && slot2.get("count").getAsInt() == 1
                && slot3 != null && "minecraft:bucket".equals(slot3.get("itemId").getAsString())
                && slot3.get("count").getAsInt() == 1;
        scenario("inventory_get_values", invOk,
                "selected=" + invObs.get("selectedSlot") + " slot0=" + slot0 + " slot1=" + slot1
                        + " slot2=" + slot2 + " slot3=" + slot3);

        JsonObject entObs = observeEntities(8);
        JsonObject cow = findCow(entObs);
        boolean entOk = entObs.has("entities") && entObs.get("entities").isJsonArray() && cow != null
                && cow.has("entityId") && cow.has("x") && cow.has("z")
                && Math.abs(cow.get("z").getAsDouble() - (bz + 2.5)) <= 2.0;
        scenario("entities_get_values", entOk, "cow=" + cow + " radius=" + entObs.get("radius"));

        JsonObject blkObs = observeBlocks(blockBox(bx, by, bz));
        String stoneTok = blockToken(blkObs, breakPosX, breakPosY, breakPosZ);
        String airTok = blockToken(blkObs, bx, airRefY, bz);
        String placeTokBefore = blockToken(blkObs, placeX, placeY, placeZ);
        String cobbleTok = blockToken(blkObs, cobbleRefX, cobbleRefY, cobbleRefZ);
        boolean blkOk = blkObs.has("states") || blkObs.has("blocks")
                ? !stoneTok.isEmpty() && !airTok.isEmpty() && !stoneTok.equals(airTok)
                && placeTokBefore.equals(airTok) && !cobbleTok.isEmpty() && !cobbleTok.equals(airTok)
                : false;
        scenario("blocks_get_values", blkOk,
                "breakTarget=" + stoneTok + " airRef=" + airTok + " placeBefore=" + placeTokBefore
                        + " cobbleRef=" + cobbleTok + " fresh=" + blkObs.get("fresh")
                        + " volume=" + ((bx + 4 - (bx - 1) + 1) * 3 * 8));

        // container.get: open=false when no menu, open=true with inventory menu after open_inventory, back to false after close_screen
        JsonObject cClosed = mcpTool("container.get", new JsonObject());
        boolean cClosedOk = cClosed.has("open") && !cClosed.get("open").getAsBoolean()
                && cClosed.has("slots") && cClosed.get("slots").isJsonArray()
                && cClosed.has("size") && cClosed.get("size").getAsInt() == 0;
        JsonObject openCmd = new JsonObject();
        openCmd.addProperty("type", "open_inventory");
        rpc("client.command", openCmd);
        JsonObject cOpen = new JsonObject();
        long cDeadline = System.currentTimeMillis() + 4000L;
        while (System.currentTimeMillis() < cDeadline) {
            Thread.sleep(150);
            try {
                JsonObject c = mcpTool("container.get", new JsonObject());
                if (c.has("open") && c.get("open").getAsBoolean()) { cOpen = c; break; }
            } catch (Exception ignored) {
                // screen/command may still be settling
            }
        }
        boolean cOpenOk = cOpen.has("open") && cOpen.get("open").getAsBoolean()
                && cOpen.has("size") && cOpen.get("size").getAsInt() > 0
                && cOpen.has("slots") && cOpen.get("slots").isJsonArray()
                && cOpen.has("fresh") && cOpen.get("fresh").getAsBoolean()
                && cOpen.has("containerId");
        JsonObject closeCmd = new JsonObject();
        closeCmd.addProperty("type", "close_screen");
        rpc("client.command", closeCmd);
        JsonObject cAfter = new JsonObject();
        long cAfterDeadline = System.currentTimeMillis() + 4000L;
        while (System.currentTimeMillis() < cAfterDeadline) {
            Thread.sleep(150);
            try {
                JsonObject c = mcpTool("container.get", new JsonObject());
                if (c.has("open") && !c.get("open").getAsBoolean()) {
                    cAfter = c;
                    JsonObject stNow = observeState();
                    if (stNow.has("player") && stNow.getAsJsonObject("player").has("controllable")
                            && stNow.getAsJsonObject("player").get("controllable").getAsBoolean()) break;
                }
            } catch (Exception ignored) {
                // close/state may still be settling
            }
        }
        boolean cAfterOk = cAfter.has("open") && !cAfter.get("open").getAsBoolean()
                && cAfter.has("slots") && cAfter.get("slots").isJsonArray();
        scenario("container_get_open_closed", cClosedOk && cOpenOk && cAfterOk,
                "closed=" + cClosed + " openSize=" + (cOpen.has("size") ? cOpen.get("size") : "?")
                        + " containerId=" + (cOpen.has("containerId") ? cOpen.get("containerId") : "?")
                        + " afterOpen=" + (cAfter.has("open") ? cAfter.get("open") : "?"));

        // observation error semantics (RPC)
        String errNoToken = "";
        try {
            post(rpcUrl, "{\"protocolVersion\":\"1.0\",\"requestId\":\"obs-u\",\"method\":\"state.get\",\"params\":{}}", false);
            errNoToken = "NO_ERROR";
        } catch (ApiError e) {
            errNoToken = e.code;
        }
        final int eBx = bx, eBy = by, eBz = bz;
        String errOutWindow = errCodeOf(() -> {
            JsonObject q = new JsonObject();
            q.addProperty("minX", eBx + 20); q.addProperty("minY", eBy);
            q.addProperty("minZ", eBz); q.addProperty("maxX", eBx + 21);
            q.addProperty("maxY", eBy); q.addProperty("maxZ", eBz);
            return rpc("blocks.get", q);
        });
        String errVol = errCodeOf(() -> {
            JsonObject q = new JsonObject();
            q.addProperty("minX", eBx - 16); q.addProperty("minY", eBy - 2); q.addProperty("minZ", eBz - 16);
            q.addProperty("maxX", eBx + 17); q.addProperty("maxY", eBy + 2); q.addProperty("maxZ", eBz + 16);
            return rpc("blocks.get", q);
        });
        String errRadius = errCodeOf(() -> {
            JsonObject q = new JsonObject(); q.addProperty("radius", 40);
            return rpc("entities.get", q);
        });
        String errTimeout = errCodeOf(() -> {
            JsonObject q = new JsonObject(); q.addProperty("timeoutMs", 10);
            return rpc("inventory.get", q);
        });
        boolean errOk = "UNAUTHORIZED".equals(errNoToken)
                && ("INVALID_ARGUMENT".equals(errOutWindow) || "OBSERVATION_LIMIT".equals(errOutWindow))
                && ("INVALID_ARGUMENT".equals(errVol) || "OBSERVATION_LIMIT".equals(errVol))
                && "INVALID_ARGUMENT".equals(errRadius)
                && ("INVALID_ARGUMENT".equals(errTimeout) || "OBSERVATION_FAILED".equals(errTimeout));
        scenario("observation_errors", errOk,
                "noToken=" + errNoToken + " outWindow=" + errOutWindow + " volume=" + errVol
                        + " radius=" + errRadius + " timeoutMs=" + errTimeout);

        // 2) observation while a task is running (parallel usability)
        fixture(resetBase(bx, by, bz));
        JsonObject runningTask = submit("stage8-obs-parallel-" + System.nanoTime(), programOf(waitNode(120)), null, 30000L);
        String rtId = taskId(runningTask);
        waitState(rtId, Set.of("RUNNING"), 5000);
        JsonObject pState = observeState();
        JsonObject pInv = observeInventory();
        JsonObject pEnt = observeEntities(8);
        JsonObject pBlk = observeBlocks(blockBox(bx, by, bz));
        boolean obsParallel = "state".equals(pState.has("type") ? pState.get("type").getAsString() : "")
                && pInv.has("slots") && findCow(pEnt) != null && !blockToken(pBlk, breakPosX, breakPosY, breakPosZ).isEmpty();
        JsonObject rtCancel = cancelTask(rtId);
        JsonObject rtDone = waitTerminal(rtId, 8000);
        scenario("observation_parallel_with_task", obsParallel && "CANCELLED".equals(state(rtCancel))
                        && "CANCELLED".equals(state(rtDone)),
                "stateFresh=" + pState.get("fresh") + " slots=" + (pInv.has("slots") ? pInv.getAsJsonArray("slots").size() : -1)
                        + " cow=" + (findCow(pEnt) != null) + " task=" + state(rtDone));

        // 3) precondition no side effects: wrong held item for USE_ITEM and wrong held block for PLACE_BLOCK
        fixture(resetBase(bx, by, bz));
        JsonObject invBeforePre = observeInventory();
        JsonObject blkBeforePre = observeBlocks(blockBox(bx, by, bz));
        JsonObject preUse = submit("stage8-pre-use-" + System.nanoTime(), programOf(seq(
                selectSlot(0), lookAt(0f, -90f), useItem("minecraft:milk_bucket", "main", 40, 15000L))), null, 20000L);
        JsonObject preUseDone = waitTerminal(taskId(preUse), 12000L);
        saveSnapshot("precondition_use", preUseDone);
        JsonObject invAfterPreUse = observeInventory();
        boolean preUseOk = "FAILED".equals(state(preUseDone))
                && errorCode(preUseDone).contains("PRECONDITION")
                && preUseDone.has("needReplan") && preUseDone.get("needReplan").getAsBoolean()
                && !"COMPLETED".equals(actionState(preUseDone, "use_item"))
                && !actionAccepted(preUseDone, "use_item")
                && invCount(invAfterPreUse, "minecraft:milk_bucket") == invCount(invBeforePre, "minecraft:milk_bucket")
                && invCount(invAfterPreUse, "minecraft:milk_bucket") == 1
                && slotByIndex(invAfterPreUse, 2) != null;
        scenario("precondition_wrong_item_no_side_effect", preUseOk,
                "state=" + state(preUseDone) + " errorCode=" + errorCode(preUseDone)
                        + " needReplan=" + preUseDone.get("needReplan")
                        + " actions=[" + verificationDetail(preUseDone) + "]"
                        + " milkBefore=" + invCount(invBeforePre, "minecraft:milk_bucket")
                        + " milkAfter=" + invCount(invAfterPreUse, "minecraft:milk_bucket"));

        fixture(resetBase(bx, by, bz));
        JsonObject blkPreBeforePlace = observeBlocks(blockBox(bx, by, bz));
        String placeStateBefore = blockToken(blkPreBeforePlace, placeX, placeY, placeZ);
        String airTokenPre = blockToken(blkPreBeforePlace, bx, airRefY, bz);
        JsonObject prePlace = submit("stage8-pre-place-" + System.nanoTime(), programOf(seq(
                selectSlot(2),
                placeBlock(placeX, placeY, placeZ, "minecraft:cobblestone", "UP", -1, 15000L))), null, 20000L);
        JsonObject prePlaceDone = waitTerminal(taskId(prePlace), 12000L);
        saveSnapshot("precondition_place", prePlaceDone);
        JsonObject blkAfterPrePlace = observeBlocks(blockBox(bx, by, bz));
        String placeStateAfter = blockToken(blkAfterPrePlace, placeX, placeY, placeZ);
        boolean prePlaceOk = "FAILED".equals(state(prePlaceDone))
                && errorCode(prePlaceDone).contains("PRECONDITION")
                && !actionAccepted(prePlaceDone, "place_block")
                && placeStateAfter.equals(placeStateBefore)
                && placeStateAfter.equals(airTokenPre)
                && invCount(observeInventory(), "minecraft:cobblestone") == 64;
        scenario("precondition_wrong_block_no_side_effect", prePlaceOk,
                "state=" + state(prePlaceDone) + " errorCode=" + errorCode(prePlaceDone)
                        + " actions=[" + verificationDetail(prePlaceDone) + "]"
                        + " targetBefore=" + placeStateBefore + " targetAfter=" + placeStateAfter
                        + " airRef=" + airTokenPre);

        // 4) closed loop: Plan A fails precondition on wrong block -> observe real state -> Plan B -> VERIFIED -> stop
        fixture(resetBase(bx, by, bz));
        JsonObject planA = submit("stage8-plan-a-" + System.nanoTime(), programOf(seq(
                selectSlot(2),
                placeBlock(placeX, placeY, placeZ, "minecraft:cobblestone", "UP", -1, 8000L))), null, 20000L);
        String planAId = taskId(planA);
        JsonObject planADone = waitTerminal(planAId, 12000L);
        saveSnapshot("planA_failed", planADone);
        // observation-driven replanning: read real inventory/blocks/entities
        JsonObject obsInv = observeInventory();
        JsonObject obsBlk = observeBlocks(blockBox(bx, by, bz));
        JsonObject obsEnt = observeEntities(8);
        String planATarget = blockToken(obsBlk, placeX, placeY, placeZ);
        String planAAirRef = blockToken(obsBlk, bx, airRefY, bz);
        String planAStoneRef = blockToken(obsBlk, cobbleRefX, cobbleRefY, cobbleRefZ);
        boolean obsForReplan = "FAILED".equals(state(planADone))
                && errorCode(planADone).contains("PRECONDITION")
                && invCount(obsInv, "minecraft:cobblestone") == 64
                && slotByIndex(obsInv, 1) != null
                && planATarget.equals(planAAirRef) && findCow(obsEnt) != null;
        scenario("planA_failure_and_observation", obsForReplan,
                "state=" + state(planADone) + " errorCode=" + errorCode(planADone)
                        + " needReplan=" + planADone.get("needReplan")
                        + " observedCobble=" + invCount(obsInv, "minecraft:cobblestone")
                        + " target=" + planATarget + " air=" + planAAirRef + " cobbleRef=" + planAStoneRef
                        + " cow=" + (findCow(obsEnt) != null));
        JsonObject expectMilk = new JsonObject();
        JsonObject gain = new JsonObject();
        gain.addProperty("minecraft:milk_bucket", 1);
        expectMilk.add("itemGain", gain);
        JsonObject planBRoot = seq(
                selectSlot(1),
                placeBlock(placeX, placeY, placeZ, "minecraft:cobblestone", "UP", 1, 15000L),
                selectSlot(2),
                lookAt(0f, -90f),
                useItem("minecraft:milk_bucket", "main", 40, 20000L),
                selectSlot(3),
                lookAt(0f, 0f),
                interactEntity(null, "minecraft:cow", "main", expectMilk, 15000L));
        JsonObject planB = submit("stage8-plan-b-" + System.nanoTime(), programOf(planBRoot), null, 40000L);
        String planBId = taskId(planB);
        JsonObject planBDone = waitTerminal(planBId, 35000L);
        saveSnapshot("planB_success", planBDone);
        JsonObject planBResult = getResult(planBId);
        JsonObject fs = observeBlocks(blockBox(bx, by, bz));
        String finalPlaceState = blockToken(fs, placeX, placeY, placeZ);
        String finalCobbleRef = blockToken(fs, cobbleRefX, cobbleRefY, cobbleRefZ);
        JsonObject finalInv = observeInventory();
        boolean planBOk = "COMPLETED".equals(state(planBDone))
                && planBResult.has("complete") && planBResult.get("complete").getAsBoolean()
                && allVerified(planBDone, "select_slot", "place_block", "interact_entity")
                && "VERIFIED".equals(actionVerification(planBDone, "use_item"))
                && finalPlaceState.equals(finalCobbleRef)
                && invCount(finalInv, "minecraft:milk_bucket") == 1
                && !"FAILED".equals(state(get(planBId)));
        // stop semantics: no current action and no active task after completion
        Thread.sleep(500);
        JsonObject stopSnap = get(planBId);
        JsonObject taskList = rpc("task.list", new JsonObject());
        boolean stopped = "COMPLETED".equals(state(stopSnap))
                && (!stopSnap.has("currentAction") || stopSnap.get("currentAction").isJsonNull())
                && (!taskList.has("activeTaskId") || taskList.get("activeTaskId").isJsonNull());
        scenario("closed_loop_replan_verified_stop", planBOk && stopped,
                "planB=" + state(planBDone) + " error=" + errorCode(planBDone)
                        + " verified=[" + verificationDetail(planBDone) + "]"
                        + " finalPlace=" + finalPlaceState + " cobbleRef=" + finalCobbleRef
                        + " finalMilk=" + invCount(finalInv, "minecraft:milk_bucket")
                        + " stopped=" + stopped + " actions=" + (planBDone.has("actions") ? planBDone.getAsJsonArray("actions").size() : -1));

        // 5) non-idempotent retry protection: RETRY BREAK_BLOCK obsidian timeout -> NON_IDEMPOTENT_RETRY, one action only
        fixture(resetBase(bx, by, bz));
        int retryX = bx + 2, retryY = by, retryZ = bz - 2;
        fixture(List.of("setblock " + retryX + " " + retryY + " " + retryZ + " minecraft:obsidian"));
        JsonObject retryBlkBefore = observeBlocks(blockBox(bx, by, bz));
        String retryObsBefore = blockToken(retryBlkBefore, retryX, retryY, retryZ);
        JsonObject retryNode = node("RETRY");
        retryNode.addProperty("maxAttempts", 2);
        retryNode.add("body", breakBlock(retryX, retryY, retryZ, "UP", 700L));
        String retryTag = "stage8-retry-" + System.nanoTime();
        JsonObject retryTask = submit(retryTag, programOf(retryNode), null, 30000L);
        String retryId = taskId(retryTask);
        JsonObject retryDone = waitTerminal(retryId, 25000L);
        saveSnapshot("non_idempotent_retry", retryDone);
        JsonObject retryBlkAfter = observeBlocks(blockBox(bx, by, bz));
        String retryObsAfter = blockToken(retryBlkAfter, retryX, retryY, retryZ);
        String retryCode = errorCode(retryDone);
        long sentBreakCount = 0;
        JsonObject retryAction = actionsByType(retryDone).get("break_block");
        if (retryAction != null && retryAction.has("clientAccepted")
                && retryAction.get("clientAccepted").isJsonPrimitive()
                && retryAction.get("clientAccepted").getAsBoolean()) sentBreakCount++;
        boolean retryOk = "FAILED".equals(state(retryDone))
                && (retryCode.contains("NON_IDEMPOTENT_RETRY") || lastErrorCode(retryDone).contains("NON_IDEMPOTENT_RETRY")
                || verificationDetail(retryDone).contains("NON_IDEMPOTENT_RETRY"))
                && retryObsAfter.equals(retryObsBefore)
                && sentBreakCount <= 1;
        System.out.println("GEO_AUTONOMY_PROBE_RETRY_POS x=" + retryX + " y=" + retryY + " z=" + retryZ);
        System.out.flush();
        scenario("non_idempotent_retry_guard", retryOk,
                "state=" + state(retryDone) + " errorCode=" + retryCode
                        + " lastErrorCode=" + lastErrorCode(retryDone)
                        + " actions=[" + verificationDetail(retryDone) + "]"
                        + " blockBefore=" + retryObsBefore + " blockAfter=" + retryObsAfter);

        // 5b) new mission actions: OPEN_INVENTORY -> 2x2 planks -> QUICK_MOVE -> EQUIP_ITEM -> CLOSE_SCREEN -> DROP_ITEM
        List<String> actFixture = new ArrayList<>(resetBase(bx, by, bz));
        actFixture.add("item replace entity Tester hotbar.4 with minecraft:oak_log 2");
        actFixture.add("item replace entity Tester hotbar.5 with minecraft:bread 2");
        actFixture.add("item replace entity Tester hotbar.6 with minecraft:diamond_chestplate 1");
        fixture(actFixture);
        JsonObject openNode = node("OPEN_INVENTORY");
        JsonObject openTask = submit("mission-open-inv-" + System.nanoTime(), programOf(openNode), null, 15000L);
        JsonObject openDone = waitTerminal(taskId(openTask), 10000L);
        JsonObject ct = observeContainer();
        boolean openOk = "COMPLETED".equals(state(openDone))
                && "VERIFIED".equals(actionVerification(openDone, "open_inventory"))
                && ct.has("open") && ct.get("open").getAsBoolean() && ct.has("size") && ct.get("size").getAsInt() > 0;
        int logSlot = containerSlotOf(ct, "minecraft:oak_log");
        int chestSlot = containerSlotOf(ct, "minecraft:diamond_chestplate");
        boolean craftMoveOk = false, craftTakeOk = false, equipOk = false, closeOk = false, dropOk = false, itemEntitySeen = false;
        int planksAfter = 0, breadBefore = invCount(observeInventory(), "minecraft:bread"), breadAfter = breadBefore;
        JsonObject resultBefore = containerSlotOf(ct, "minecraft:oak_log") >= 0 ? slotByIndex(ct, 0) : null;
        if (openOk && logSlot >= 0) {
            JsonObject moveNode = node("MOVE_ITEM");
            moveNode.addProperty("fromSlot", logSlot); moveNode.addProperty("toSlot", 1);
            moveNode.addProperty("button", 0); moveNode.addProperty("timeoutMs", 15000L);
            JsonObject moveTask = submit("mission-2x2-move-" + System.nanoTime(), programOf(moveNode), null, 20000L);
            JsonObject moveDone = waitTerminal(taskId(moveTask), 15000L);
            saveSnapshot("mission_2x2_move", moveDone);
            JsonObject ct2 = observeContainer();
            JsonObject res = slotByIndex(ct2, 0);
            craftMoveOk = "COMPLETED".equals(state(moveDone))
                    && "VERIFIED".equals(actionVerification(moveDone, "move_item"))
                    && res != null && res.has("itemId") && "minecraft:oak_planks".equals(res.get("itemId").getAsString())
                    && res.has("count") && res.get("count").getAsInt() >= 4;
            if (craftMoveOk) {
                JsonObject clickNode = node("CLICK_SLOT");
                clickNode.addProperty("slot", 0); clickNode.addProperty("button", 0);
                clickNode.addProperty("clickType", "QUICK_MOVE"); clickNode.addProperty("timeoutMs", 15000L);
                JsonObject clickTask = submit("mission-2x2-take-" + System.nanoTime(), programOf(clickNode), null, 20000L);
                JsonObject clickDone = waitTerminal(taskId(clickTask), 15000L);
                saveSnapshot("mission_2x2_take", clickDone);
                JsonObject invAfter = observeInventory();
                planksAfter = invCount(invAfter, "minecraft:oak_planks");
                JsonObject ctAfter = observeContainer();
                craftTakeOk = "COMPLETED".equals(state(clickDone))
                        && "VERIFIED".equals(actionVerification(clickDone, "click_slot"))
                        && planksAfter >= 4 && slotByIndex(ctAfter, 0) == null;
            }
            if (chestSlot >= 0) {
                JsonObject equipNode = node("EQUIP_ITEM");
                equipNode.addProperty("slot", chestSlot); equipNode.addProperty("armorSlot", 6);
                equipNode.addProperty("button", 0); equipNode.addProperty("timeoutMs", 15000L);
                JsonObject equipTask = submit("mission-equip-" + System.nanoTime(), programOf(equipNode), null, 20000L);
                JsonObject equipDone = waitTerminal(taskId(equipTask), 15000L);
                saveSnapshot("mission_equip", equipDone);
                JsonObject ctEquip = observeContainer();
                JsonObject armor = slotByIndex(ctEquip, 6);
                equipOk = "COMPLETED".equals(state(equipDone))
                        && "VERIFIED".equals(actionVerification(equipDone, "equip_item"))
                        && armor != null && armor.has("itemId")
                        && "minecraft:diamond_chestplate".equals(armor.get("itemId").getAsString());
            }
            JsonObject closeNode = node("CLOSE_SCREEN");
            JsonObject closeTask = submit("mission-close-inv-" + System.nanoTime(), programOf(closeNode), null, 15000L);
            JsonObject closeDone = waitTerminal(taskId(closeTask), 10000L);
            JsonObject ctClosed = observeContainer();
            closeOk = "COMPLETED".equals(state(closeDone))
                    && "VERIFIED".equals(actionVerification(closeDone, "close_screen"))
                    && ctClosed.has("open") && !ctClosed.get("open").getAsBoolean();
        }
        JsonObject dropNode = node("DROP_ITEM");
        dropNode.addProperty("item", "minecraft:bread"); dropNode.addProperty("slot", 5);
        dropNode.addProperty("fullStack", false); dropNode.addProperty("timeoutMs", 15000L);
        JsonObject dropTask = submit("mission-drop-bread-" + System.nanoTime(),
                programOf(seq(selectSlot(5), dropNode)), null, 25000L);
        JsonObject dropDone = waitTerminal(taskId(dropTask), 20000L);
        saveSnapshot("mission_drop_bread", dropDone);
        Thread.sleep(300);
        breadAfter = invCount(observeInventory(), "minecraft:bread");
        JsonObject dropEnts = observeEntities(8);
        if (dropEnts.has("entities") && dropEnts.get("entities").isJsonArray()) {
            for (JsonElement e : dropEnts.getAsJsonArray("entities")) {
                if (e.isJsonObject() && e.getAsJsonObject().has("type")
                        && "minecraft:item".equals(e.getAsJsonObject().get("type").getAsString())) {
                    itemEntitySeen = true;
                    break;
                }
            }
        }
        dropOk = "COMPLETED".equals(state(dropDone))
                && "VERIFIED".equals(actionVerification(dropDone, "drop_item"))
                && breadAfter == breadBefore - 1;
        JsonObject cowBefore = findCow(observeEntities(8));
        boolean attackOk = false;
        float cowHealthBefore = -1f, cowHealthAfter = -1f;
        if (cowBefore != null && cowBefore.has("entityId")) {
            JsonObject atkNode = node("ATTACK_ENTITY");
            atkNode.addProperty("entityType", "minecraft:cow"); atkNode.addProperty("timeoutMs", 15000L);
            JsonObject atkTask = submit("mission-attack-cow-" + System.nanoTime(), programOf(atkNode), null, 20000L);
            JsonObject atkDone = waitTerminal(taskId(atkTask), 15000L);
            saveSnapshot("mission_attack_cow", atkDone);
            Thread.sleep(300);
            JsonObject cowAfter = findCow(observeEntities(8));
            if (cowBefore.has("health")) cowHealthBefore = cowBefore.get("health").getAsFloat();
            if (cowAfter != null && cowAfter.has("health")) cowHealthAfter = cowAfter.get("health").getAsFloat();
            attackOk = "COMPLETED".equals(state(atkDone))
                    && "VERIFIED".equals(actionVerification(atkDone, "attack_entity"))
                    && cowHealthBefore > 0f && cowHealthAfter >= 0f && cowHealthAfter < cowHealthBefore;
        }
        boolean actionsOk = openOk && craftMoveOk && craftTakeOk && equipOk && closeOk && dropOk;
        scenario("mission_attack_entity", attackOk,
                "cowBefore=" + cowBefore + " cowHealthBefore=" + cowHealthBefore
                        + " cowHealthAfter=" + cowHealthAfter);
        scenario("mission_inventory_actions", actionsOk,
                "open=" + openOk + " logSlot=" + logSlot + " chestSlot=" + chestSlot
                        + " move2x2=" + craftMoveOk + " resultBefore=" + resultBefore
                        + " takePlanks=" + craftTakeOk + " planks=" + planksAfter
                        + " equip=" + equipOk + " close=" + closeOk
                        + " drop=" + dropOk + " bread=" + breadBefore + "->" + breadAfter
                        + " itemEntitySeen=" + itemEntitySeen
                        + " actions=[" + verificationDetail(openDone) + "]");

        // 5c) USE_BLOCK on placed crafting_table -> 3x3 wooden_pickaxe via real menu clicks -> QUICK_MOVE -> close
        List<String> smFixture = new ArrayList<>(resetBase(bx, by, bz));
        int tableX = bx + 1, tableY = by, tableZ = bz - 1;
        smFixture.add("setblock " + tableX + " " + tableY + " " + tableZ + " minecraft:air");
        smFixture.add("item replace entity Tester hotbar.4 with minecraft:crafting_table 1");
        smFixture.add("item replace entity Tester inventory.0 with minecraft:oak_planks 1");
        smFixture.add("item replace entity Tester inventory.1 with minecraft:oak_planks 1");
        smFixture.add("item replace entity Tester inventory.2 with minecraft:oak_planks 1");
        smFixture.add("item replace entity Tester inventory.3 with minecraft:stick 1");
        smFixture.add("item replace entity Tester inventory.4 with minecraft:stick 1");
        fixture(smFixture);
        boolean useBlockOk = false, craft3x3Ok = false, takePickOk = false, close3x3Ok = false;
        JsonObject placeTable = submit("mission-place-table-" + System.nanoTime(),
                programOf(placeBlock(tableX, tableY, tableZ, "minecraft:crafting_table", "UP", 4, 15000L)), null, 20000L);
        JsonObject placeTableDone = waitTerminal(taskId(placeTable), 15000L);
        saveSnapshot("mission_place_crafting_table", placeTableDone);
        JsonObject useNode = node("USE_BLOCK");
        useNode.add("position", pos(tableX, tableY, tableZ));
        useNode.addProperty("face", "UP"); useNode.addProperty("hand", "main"); useNode.addProperty("timeoutMs", 15000L);
        JsonObject useTask = submit("mission-use-table-" + System.nanoTime(), programOf(useNode), null, 20000L);
        JsonObject useDone = waitTerminal(taskId(useTask), 15000L);
        saveSnapshot("mission_use_block", useDone);
        JsonObject tableMenu = observeContainer();
        int menuCid = tableMenu.has("containerId") ? tableMenu.get("containerId").getAsInt() : -1;
        useBlockOk = "COMPLETED".equals(state(useDone))
                && "VERIFIED".equals(actionVerification(useDone, "use_block"))
                && tableMenu.has("open") && tableMenu.get("open").getAsBoolean() && menuCid != 0;
        java.util.List<Integer> plankSlots = containerSlotsOf(tableMenu, "minecraft:oak_planks");
        java.util.List<Integer> stickSlots = containerSlotsOf(tableMenu, "minecraft:stick");
        if (useBlockOk && plankSlots.size() >= 3 && stickSlots.size() >= 2) {
            java.util.List<JsonObject> moves = new java.util.ArrayList<>();
            int[] targets = {1, 2, 3, 5, 8};
            java.util.List<Integer> froms = new java.util.ArrayList<>();
            froms.addAll(plankSlots.subList(0, 3)); froms.addAll(stickSlots.subList(0, 2));
            for (int i = 0; i < 5; i++) {
                JsonObject mv = node("MOVE_ITEM");
                mv.addProperty("fromSlot", froms.get(i)); mv.addProperty("toSlot", targets[i]);
                mv.addProperty("button", 0); mv.addProperty("timeoutMs", 15000L);
                moves.add(mv);
            }
            JsonObject craftTask = submit("mission-3x3-craft-" + System.nanoTime(),
                    programOf(seq(moves.toArray(new JsonObject[0]))), null, 30000L);
            JsonObject craftDone = waitTerminal(taskId(craftTask), 25000L);
            saveSnapshot("mission_3x3_craft", craftDone);
            JsonObject ctCraft = observeContainer();
            JsonObject res = slotByIndex(ctCraft, 0);
            craft3x3Ok = "COMPLETED".equals(state(craftDone))
                    && res != null && res.has("itemId") && "minecraft:wooden_pickaxe".equals(res.get("itemId").getAsString());
            if (craft3x3Ok) {
                JsonObject takeNode = node("CLICK_SLOT");
                takeNode.addProperty("slot", 0); takeNode.addProperty("button", 0);
                takeNode.addProperty("clickType", "QUICK_MOVE"); takeNode.addProperty("timeoutMs", 15000L);
                JsonObject takeTask = submit("mission-3x3-take-" + System.nanoTime(), programOf(takeNode), null, 20000L);
                JsonObject takeDone = waitTerminal(taskId(takeTask), 15000L);
                saveSnapshot("mission_3x3_take", takeDone);
                takePickOk = "COMPLETED".equals(state(takeDone))
                        && "VERIFIED".equals(actionVerification(takeDone, "click_slot"))
                        && invCount(observeInventory(), "minecraft:wooden_pickaxe") >= 1;
            }
            JsonObject closeNode = node("CLOSE_SCREEN");
            JsonObject closeTask = submit("mission-3x3-close-" + System.nanoTime(), programOf(closeNode), null, 15000L);
            JsonObject closeDone = waitTerminal(taskId(closeTask), 10000L);
            JsonObject ctClosed = observeContainer();
            close3x3Ok = "COMPLETED".equals(state(closeDone))
                    && "VERIFIED".equals(actionVerification(closeDone, "close_screen"))
                    && ctClosed.has("open") && !ctClosed.get("open").getAsBoolean();
        }
        boolean smOk = "COMPLETED".equals(state(placeTableDone)) && useBlockOk && craft3x3Ok && takePickOk && close3x3Ok;
        scenario("mission_use_block_3x3_pickaxe", smOk,
                "placeTable=" + state(placeTableDone) + " useBlock=" + useBlockOk + " menuCid=" + menuCid
                        + " planksSlots=" + plankSlots + " sticksSlots=" + stickSlots
                        + " craft3x3=" + craft3x3Ok + " takePick=" + takePickOk + " close=" + close3x3Ok);

        // 6) disconnect + auto reconnect: kill client, relaunch -> old task failed, service reconnects, observe/new task work
        fixture(resetBase(bx, by, bz));
        JsonObject oldState = observeState();
        String oldSession = oldState.has("sessionId") ? oldState.get("sessionId").getAsString() : "";
        String oldWorld = oldState.has("worldToken") ? oldState.get("worldToken").getAsString() : "";
        JsonObject dcTask = submit("stage8-disconnect-" + System.nanoTime(), programOf(seq(
                selectSlot(2), lookAt(0f, -90f), useItem("minecraft:milk_bucket", "main", 200, 30000L))), null, 35000L);
        String dcId = taskId(dcTask);
        waitActionRunning(dcId, "use_item", 8000);
        System.out.println("GEO_AUTONOMY_PROBE_DISCONNECT_READY task=" + dcId);
        System.out.flush();
        JsonObject dcDone = waitTerminal(dcId, 15000L);
        saveSnapshot("reconnect_old_task", dcDone);
        boolean oldTerminated = "FAILED".equals(state(dcDone))
                && errorCode(dcDone).contains("CLIENT_DISCONNECTED");
        boolean httpAlive = false;
        try {
            httpAlive = serviceMetrics().has("tasks");
        } catch (Exception ignored) {
        }
        // wait for automatic reconnect to a new session and fresh observations
        long recDeadline = System.currentTimeMillis() + 90000L;
        JsonObject newState = null;
        String newSession = oldSession;
        boolean reconnected = false;
        while (System.currentTimeMillis() < recDeadline) {
            try {
                JsonObject s = observeState();
                String sid = s.has("sessionId") ? s.get("sessionId").getAsString() : "";
                if (s.has("connected") && s.get("connected").getAsBoolean()
                        && s.has("fresh") && s.get("fresh").getAsBoolean()
                        && !sid.isEmpty() && !sid.equals(oldSession)) {
                    newState = s;
                    newSession = sid;
                    reconnected = true;
                    break;
                }
            } catch (ApiError e) {
                // CLIENT_DISCONNECTED / NOT_READY while client is restarting
            }
            Thread.sleep(300);
        }
        if (newState == null) newState = observeState();
        JsonObject newPlayer = newState.has("player") && newState.get("player").isJsonObject()
                ? newState.getAsJsonObject("player") : new JsonObject();
        if (newPlayer.has("x")) {
            bx = (int) Math.floor(newPlayer.get("x").getAsDouble());
            by = (int) Math.floor(newPlayer.get("y").getAsDouble());
            bz = (int) Math.floor(newPlayer.get("z").getAsDouble());
            breakPosX = bx + 2; breakPosY = by; breakPosZ = bz;
            placeX = bx + 2; placeY = by; placeZ = bz + 2;
            occupiedX = bx + 2; occupiedY = by; occupiedZ = bz - 2;
            cobbleRefX = bx + 1; cobbleRefY = by; cobbleRefZ = bz - 3;
            airRefY = by + 2;
        }
        JsonObject recMetrics = null;
        long reconnects = 0;
        boolean metricsConnected = false;
        try {
            recMetrics = serviceMetrics();
            reconnects = recMetrics.has("reconnects") ? recMetrics.get("reconnects").getAsLong() : 0;
            metricsConnected = recMetrics.has("connected") && recMetrics.get("connected").getAsBoolean();
        } catch (Exception ignored) {
        }
        JsonObject recInv = null, recEnt = null, recBlk = null;
        boolean recObsOk = false;
        try {
            fixture(resetBase(bx, by, bz));
            recInv = observeInventory();
            recEnt = observeEntities(8);
            recBlk = observeBlocks(blockBox(bx, by, bz));
            recObsOk = recInv.has("slots") && findCow(recEnt) != null
                    && !blockToken(recBlk, breakPosX, breakPosY, breakPosZ).isEmpty();
        } catch (Exception e) {
            System.out.println("GEO_AUTONOMY_PROBE_RECONNECT_OBS_ERROR " + e);
        }
        JsonObject newTask = submit("stage8-after-reconnect-" + System.nanoTime(), programOf(seq(
                selectSlot(0), selectSlot(1), selectSlot(2), lookAt(0f, -90f),
                useItem("minecraft:milk_bucket", "main", 40, 20000L))), null, 30000L);
        JsonObject newTaskDone = waitTerminal(taskId(newTask), 25000L);
        saveSnapshot("reconnect_new_task", newTaskDone);
        boolean oldStillFailed = "FAILED".equals(state(get(dcId)))
                && "CLIENT_DISCONNECTED".equals(errorCode(get(dcId)));
        boolean reconnectOk = oldTerminated && httpAlive && reconnected && metricsConnected
                && reconnects >= 1 && recObsOk
                && "COMPLETED".equals(state(newTaskDone))
                && allVerified(newTaskDone, "select_slot")
                && "VERIFIED".equals(actionVerification(newTaskDone, "use_item"))
                && oldStillFailed;
        scenario("disconnect_auto_reconnect", reconnectOk,
                "old=" + state(dcDone) + "/" + errorCode(dcDone) + " httpAlive=" + httpAlive
                        + " reconnected=" + reconnected + " oldSession=" + oldSession + " newSession=" + newSession
                        + " reconnects=" + reconnects + " metricsConnected=" + metricsConnected
                        + " obsOk=" + recObsOk + " newTask=" + state(newTaskDone)
                        + "/" + errorCode(newTaskDone) + " verified=[" + verificationDetail(newTaskDone) + "]"
                        + " oldStillFailed=" + oldStillFailed + " oldWorld=" + oldWorld
                        + " newWorld=" + (newState.has("worldToken") ? newState.get("worldToken") : ""));

        // 7) real dimension switch: in-flight action -> exact DIMENSION_CHANGED; observations use new session/dim
        fixture(resetBase(bx, by, bz));
        JsonObject dimStateBefore = observeState();
        String dimSessionBefore = dimStateBefore.has("sessionId") ? dimStateBefore.get("sessionId").getAsString() : "";
        String dimTokenBefore = dimStateBefore.has("worldToken") ? dimStateBefore.get("worldToken").getAsString() : "";
        String dimNameBefore = dimStateBefore.has("dimension") ? dimStateBefore.get("dimension").getAsString() : "";
        JsonObject dimTask = submit("stage8-dimension-" + System.nanoTime(), programOf(seq(
                selectSlot(2), lookAt(0f, -90f), useItem("minecraft:milk_bucket", "main", 200, 30000L))), null, 35000L);
        String dimId = taskId(dimTask);
        waitActionRunning(dimId, "use_item", 8000);
        // best-effort pending observation race: fire inventory.get just as the switch is triggered
        final String[] raceObs = {"", "", ""};
        System.out.println("GEO_AUTONOMY_PROBE_DIMENSION_READY task=" + dimId);
        System.out.flush();
        Thread race = new Thread(() -> {
            try {
                JsonObject q = new JsonObject();
                q.addProperty("timeoutMs", 8000);
                JsonObject r = rpc("inventory.get", q);
                raceObs[0] = "OK";
                raceObs[1] = r.has("sessionId") ? r.get("sessionId").getAsString() : "";
            } catch (ApiError e) {
                raceObs[0] = e.code;
            } catch (Exception e) {
                raceObs[0] = "ERR:" + e;
            }
        }, "stage8-race-obs");
        race.start();
        JsonObject dimDone = waitTerminal(dimId, 18000L);
        saveSnapshot("dimension_changed", dimDone);
        race.join(9000);
        boolean dimTaskOk = "FAILED".equals(state(dimDone))
                && "DIMENSION_CHANGED".equals(errorCode(dimDone));
        Thread.sleep(3200);
        // wait for new session controllable / fresh state
        JsonObject dimStateAfter = null;
        long dimDeadline = System.currentTimeMillis() + 15000L;
        while (System.currentTimeMillis() < dimDeadline) {
            try {
                JsonObject s = observeState();
                if (s.has("connected") && s.get("connected").getAsBoolean()
                        && s.has("fresh") && s.get("fresh").getAsBoolean()
                        && s.has("dimension") && !dimNameBefore.equals(s.get("dimension").getAsString())) {
                    dimStateAfter = s;
                    break;
                }
            } catch (ApiError e) {
                // wait for screen close / new session
            }
            Thread.sleep(300);
        }
        if (dimStateAfter == null) {
            try { dimStateAfter = observeState(); } catch (Exception e) { dimStateAfter = new JsonObject(); }
        }
        String dimAfter = dimStateAfter.has("dimension") ? dimStateAfter.get("dimension").getAsString() : "";
        String dimSessionAfter = dimStateAfter.has("sessionId") ? dimStateAfter.get("sessionId").getAsString() : "";
        String dimTokenAfter = dimStateAfter.has("worldToken") ? dimStateAfter.get("worldToken").getAsString() : "";
        JsonObject dimPlayer = dimStateAfter.has("player") && dimStateAfter.get("player").isJsonObject()
                ? dimStateAfter.getAsJsonObject("player") : new JsonObject();
        int nbx = dimPlayer.has("x") ? (int) Math.floor(dimPlayer.get("x").getAsDouble()) : bx;
        int nby = dimPlayer.has("y") ? (int) Math.floor(dimPlayer.get("y").getAsDouble()) : by;
        int nbz = dimPlayer.has("z") ? (int) Math.floor(dimPlayer.get("z").getAsDouble()) : bz;
        JsonObject netherBlocks = null;
        boolean netherObsOk = false;
        try {
            JsonObject q = new JsonObject();
            q.addProperty("minX", nbx - 2); q.addProperty("minY", nby - 2); q.addProperty("minZ", nbz - 2);
            q.addProperty("maxX", nbx + 2); q.addProperty("maxY", nby); q.addProperty("maxZ", nbz + 2);
            netherBlocks = observeBlocks(q);
            String platform = blockToken(netherBlocks, 0, 118, 0);
            String airAtFeet = blockToken(netherBlocks, nbx, nby, nbz);
            netherObsOk = !platform.isEmpty() && !platform.equals(airAtFeet);
        } catch (Exception e) {
            System.out.println("GEO_AUTONOMY_PROBE_DIM_OBS_ERROR " + e);
        }
        JsonObject newDimTask = submit("stage8-new-dim-" + System.nanoTime(), programOf(seq(
                selectSlot(0), selectSlot(1))), null, 20000L);
        JsonObject newDimDone = waitTerminal(taskId(newDimTask), 15000L);
        saveSnapshot("new_dimension_task", newDimDone);
        boolean dimOk = dimTaskOk
                && !dimAfter.isBlank() && !dimAfter.equals(dimNameBefore)
                && !dimSessionAfter.isBlank() && !dimSessionAfter.equals(dimSessionBefore)
                && !dimTokenAfter.isBlank()
                && netherObsOk
                && "COMPLETED".equals(state(newDimDone))
                && allVerified(newDimDone, "select_slot");
        scenario("real_dimension_changed_and_observations", dimOk,
                "task=" + state(dimDone) + "/" + errorCode(dimDone)
                        + " dimBefore=" + dimNameBefore + " dimAfter=" + dimAfter
                        + " sessionChanged=" + !dimSessionAfter.equals(dimSessionBefore)
                        + " worldChanged=" + !dimTokenAfter.equals(dimTokenBefore)
                        + " raceObs=" + raceObs[0] + " raceSession=" + raceObs[1]
                        + " netherObsOk=" + netherObsOk + " newTask=" + state(newDimDone)
                        + " verified=[" + verificationDetail(newDimDone) + "]");
        // race observation result: record whether it was stale; both outcomes are acceptable (not deterministically forced)
        System.out.println("GEO_AUTONOMY_PROBE_PENDING_RACE result=" + raceObs[0]);
        System.out.flush();

        boolean raceNote = "STALE_OBSERVATION".equals(raceObs[0]);
        scenario("pending_observation_race_recorded", true,
                "result=" + raceObs[0] + " staleObserved=" + raceNote
                        + (raceNote ? "" : " (not deterministically forced; fake-bridge covers STALE_OBSERVATION)"));

        return failures == 0 && !deadlineExpired(deadline);
    }

    private static boolean deadlineExpired(long deadline) {
        if (System.currentTimeMillis() > deadline) {
            System.err.println("GEO_AUTONOMY_PROBE_DEADLINE_EXCEEDED");
            return true;
        }
        return false;
    }

    // ---------------------------------------------------------------- soak

    private static long procRssKb(long pid) {
        try {
            for (String line : Files.readAllLines(Path.of("/proc/" + pid + "/status"))) {
                if (line.startsWith("VmRSS:")) return Long.parseLong(line.replaceAll("[^0-9]", ""));
            }
        } catch (Exception ignored) {
        }
        return -1;
    }

    private static long procThreads(long pid) {
        try {
            for (String line : Files.readAllLines(Path.of("/proc/" + pid + "/status"))) {
                if (line.startsWith("Threads:")) return Long.parseLong(line.replaceAll("[^0-9]", ""));
            }
        } catch (Exception ignored) {
        }
        return -1;
    }

    private static double avg(List<Long> v) {
        if (v.isEmpty()) return 0;
        long s = 0;
        for (long x : v) s += x;
        return (double) s / v.size();
    }

    private static long pct(List<Long> v, double p) {
        if (v.isEmpty()) return 0;
        List<Long> c = new ArrayList<>(v);
        java.util.Collections.sort(c);
        int idx = (int) Math.ceil(p / 100.0 * c.size()) - 1;
        return c.get(Math.max(0, Math.min(c.size() - 1, idx)));
    }

    private static long j(String o, String k) {
        return o != null && o.contains("\"" + k + "\"") ? 1 : 0;
    }

    private boolean runSoak(long deadline, long soakSeconds) throws Exception {
        long start = System.currentTimeMillis();
        long targetEnd = start + soakSeconds * 1000L;
        JsonObject warm = waitReady(30000);
        JsonObject wp = player(warm);
        if (wp == null) throw new IllegalStateException("warmup has no player");
        int bx = (int) Math.floor(pd(wp, "x"));
        int by = (int) Math.floor(pd(wp, "y"));
        int bz = (int) Math.floor(pd(wp, "z"));
        int breakPosX = bx + 2, breakPosY = by, breakPosZ = bz;
        int placeX = bx + 2, placeY = by, placeZ = bz + 2;
        int cobbleRefX = bx + 1, cobbleRefY = by, cobbleRefZ = bz - 3;
        int airRefY = by + 2;
        System.out.println("GEO_AUTONOMY_PROBE_SOAK_START soakSeconds=" + soakSeconds
                + " bx=" + bx + " by=" + by + " bz=" + bz);
        System.out.flush();
        JsonObject expectMilk = new JsonObject();
        JsonObject gain = new JsonObject();
        gain.addProperty("minecraft:milk_bucket", 1);
        expectMilk.add("itemGain", gain);
        List<Long> submitMs = new ArrayList<>();
        List<Long> feedbackMs = new ArrayList<>();
        List<Long> completionMs = new ArrayList<>();
        long success = 0, failed = 0, exceptions = 0, inputViolations = 0, stateInconsistencies = 0;
        long replans = 0, expectedPlanAFailures = 0, obsRequests = 0, obsErrors = 0;
        long taskCount = 0;
        long historyMax = 0, queueMax = 0, pendingMax = 0, ridCacheMax = 0, feedbackMax = 0;
        long obsPendingMax = 0, obsCompletedMax = 0, obsFailedMax = 0, obsTimedOutMax = 0;
        long obsStaleMax = 0, obsRejectedMax = 0, blockCacheMax = 0;
        long rssStart = -1, rssPeak = 0, heapPeak = 0, threadsStart = -1, threadsPeak = 0;
        long reconnectsMax = 0;
        boolean connectedSeen = true;
        Map<String, long[]> phases = new LinkedHashMap<>();
        for (String ph : List.of("startup", "warmup", "stable")) phases.put(ph, new long[]{0, 0, 0});
        long nextSample = 0;
        int iter = 0;
        while (System.currentTimeMillis() < targetEnd && System.currentTimeMillis() < deadline) {
            iter++;
            String phase = elapsedPhase(start);
            long[] pcount = phases.get(phase);
            long taskStart = System.nanoTime();
            try {
                fixture(resetBase(bx, by, bz));
                int mode = iter % 5;
                if (mode == 0 || mode == 4) {
                    // observation-only / idle+observation iteration
                    if (mode == 4) Thread.sleep(400);
                    JsonObject so = observeState();
                    JsonObject io = observeInventory();
                    JsonObject eo = observeEntities(8);
                    JsonObject bo = observeBlocks(blockBox(bx, by, bz));
                    obsRequests += 4;
                    String st = blockToken(bo, breakPosX, breakPosY, breakPosZ);
                    String air = blockToken(bo, bx, airRefY, bz);
                    boolean ok = so.has("type") && "state".equals(so.get("type").getAsString())
                            && so.has("connected") && so.get("connected").getAsBoolean()
                            && so.has("fresh") && so.get("fresh").getAsBoolean()
                            && io.has("slots") && findCow(eo) != null
                            && !st.isEmpty() && !air.isEmpty() && !st.equals(air)
                            && "minecraft:milk_bucket".equals(slotByIndex(io, 2).get("itemId").getAsString());
                    if (!ok) {
                        obsErrors++;
                        System.err.println("GEO_AUTONOMY_PROBE_SOAK_OBS_FAIL iter=" + iter + " mode=" + mode
                                + " state=" + so.get("fresh") + " inv=" + (io.has("slots")) + " cow=" + (findCow(eo) != null));
                    }
                    taskCount++;
                    pcount[0]++;
                    if (ok) { success++; pcount[1]++; } else { failed++; pcount[2]++; }
                } else {
                    JsonObject root;
                    if (mode == 3) {
                        // intentional Plan A failure -> observe -> Plan B full success
                        JsonObject prePlanAInv = observeInventory();
                        obsRequests++;
                        int beforeCobble = invCount(prePlanAInv, "minecraft:cobblestone");
                        JsonObject planA = submit("soak-planA-" + System.nanoTime() + "-" + iter, programOf(seq(
                                selectSlot(2), placeBlock(placeX, placeY, placeZ, "minecraft:cobblestone", "UP", -1, 8000L))),
                                null, 20000L);
                        JsonObject planADone = waitTerminal(taskId(planA), 15000L);
                        JsonObject io = null, bo = null, eo = null;
                        String air = "", target = "";
                        boolean planAOk = false;
                        // The task failed precondition before any action; give the fixture/inventory/
                        // entity sync a bounded observation retry before treating it as an error.
                        for (int attempt = 0; attempt < 5 && !planAOk; attempt++) {
                            if (attempt > 0) Thread.sleep(200);
                            io = observeInventory();
                            bo = observeBlocks(blockBox(bx, by, bz));
                            eo = observeEntities(8);
                            obsRequests += 3;
                            air = blockToken(bo, bx, airRefY, bz);
                            target = blockToken(bo, placeX, placeY, placeZ);
                            planAOk = "FAILED".equals(state(planADone))
                                    && errorCode(planADone).contains("PRECONDITION")
                                    && invCount(io, "minecraft:cobblestone") == beforeCobble
                                    && target.equals(air) && findCow(eo) != null;
                        }
                        if (planAOk) {
                            expectedPlanAFailures++;
                            replans++;
                        } else {
                            obsErrors++;
                            System.err.println("GEO_AUTONOMY_PROBE_SOAK_PLANA_FAIL iter=" + iter
                                    + " state=" + state(planADone) + " error=" + errorCode(planADone)
                                    + " cobbleBefore=" + beforeCobble
                                    + " cobbleAfter=" + invCount(io, "minecraft:cobblestone")
                                    + " target=" + target + " air=" + air
                                    + " cow=" + (findCow(eo) != null) + " " + brief(planADone));
                        }
                        root = seq(
                                selectSlot(1),
                                placeBlock(placeX, placeY, placeZ, "minecraft:cobblestone", "UP", 1, 15000L),
                                selectSlot(2),
                                lookAt(0f, -90f),
                                useItem("minecraft:milk_bucket", "main", 40, 20000L),
                                selectSlot(3),
                                lookAt(0f, 0f),
                                interactEntity(null, "minecraft:cow", "main", expectMilk, 15000L));
                    } else if (mode == 2) {
                        double moveX = (iter % 2 == 0) ? bx + 1.5 : bx + 0.5;
                        root = seq(
                                moveNode(moveX, by, bz + 0.5),
                                selectSlot(0),
                                breakBlock(breakPosX, breakPosY, breakPosZ, "UP", 15000L),
                                waitNode(2),
                                selectSlot(1),
                                placeBlock(placeX, placeY, placeZ, "minecraft:cobblestone", "UP", 1, 15000L),
                                selectSlot(2),
                                lookAt(0f, -90f),
                                useItem("minecraft:milk_bucket", "main", 40, 20000L),
                                selectSlot(3),
                                lookAt(0f, 0f),
                                interactEntity(null, "minecraft:cow", "main", expectMilk, 15000L));
                    } else {
                        root = seq(
                                selectSlot(0),
                                breakBlock(breakPosX, breakPosY, breakPosZ, "UP", 15000L),
                                waitNode(2),
                                selectSlot(1),
                                placeBlock(placeX, placeY, placeZ, "minecraft:cobblestone", "UP", 1, 15000L),
                                selectSlot(2),
                                lookAt(0f, -90f),
                                useItem("minecraft:milk_bucket", "main", 40, 20000L),
                                selectSlot(3),
                                lookAt(0f, 0f),
                                interactEntity(null, "minecraft:cow", "main", expectMilk, 15000L));
                    }
                    String key = "soak8-" + System.nanoTime() + "-" + iter;
                    long t0 = System.nanoTime();
                    JsonObject snap = submit(key, programOf(root), null, 35000L);
                    submitMs.add((System.nanoTime() - t0) / 1_000_000L);
                    String tid = taskId(snap);
                    long firstRunning = -1;
                    JsonObject cur = snap;
                    long pollEnd = System.currentTimeMillis() + 10000;
                    while (System.currentTimeMillis() < pollEnd) {
                        cur = get(tid);
                        if (TERMINAL_TASK.contains(state(cur))) break;
                        if ("RUNNING".equals(state(cur)) && firstRunning < 0) firstRunning = System.nanoTime();
                        Thread.sleep(60);
                    }
                    if (firstRunning < 0) firstRunning = System.nanoTime();
                    feedbackMs.add((firstRunning - t0) / 1_000_000L);
                    JsonObject done = waitTerminal(tid, 35000L);
                    completionMs.add((System.nanoTime() - t0) / 1_000_000L);
                    taskCount++;
                    pcount[0]++;
                    // post-task observations: real block/entity/inventory state
                    obsRequests += 4;
                    JsonObject postInv = observeInventory();
                    JsonObject postBlk = observeBlocks(blockBox(bx, by, bz));
                    JsonObject postEnt = observeEntities(8);
                    String placed = blockToken(postBlk, placeX, placeY, placeZ);
                    String cobbleRef = blockToken(postBlk, cobbleRefX, cobbleRefY, cobbleRefZ);
                    boolean requiredActionsVerified = (mode == 3)
                            ? allVerified(done, "select_slot", "place_block", "interact_entity")
                            : allVerified(done, "select_slot", "break_block", "place_block", "interact_entity");
                    boolean postObsOk = "COMPLETED".equals(state(done))
                            && requiredActionsVerified
                            && "VERIFIED".equals(actionVerification(done, "use_item"))
                            && placed.equals(cobbleRef)
                            && invCount(postInv, "minecraft:milk_bucket") == 1
                            && findCow(postEnt) != null;
                    if (postObsOk) {
                        success++;
                        pcount[1]++;
                    } else {
                        failed++;
                        pcount[2]++;
                        System.err.println("GEO_AUTONOMY_PROBE_SOAK_TASK_FAIL iter=" + iter + " mode=" + mode
                                + " fixtureSeq=" + fixtureSeq
                                + " state=" + state(done) + " error=" + errorCode(done)
                                + " lastErrorCode=" + lastErrorCode(done)
                                + " errorMessage=" + (done != null && done.has("errorMessage") ? done.get("errorMessage") : "")
                                + " currentAction=" + (done != null && done.has("currentAction") ? done.get("currentAction") : "")
                                + " lastActionResult=" + (done != null && done.has("lastActionResult") ? done.get("lastActionResult") : "")
                                + " placed=" + placed + " cobbleRef=" + cobbleRef
                                + " milk=" + invCount(postInv, "minecraft:milk_bucket")
                                + " player=" + obsPlayer(observeState())
                                + " actions=[" + verificationDetail(done) + "]");
                    }
                    if (done != null) saveSnapshot("soak-" + iter, done);
                    JsonObject p1 = player(done);
                    if (p1 != null) {
                        Thread.sleep(250);
                        JsonObject after = get(tid);
                        JsonObject p2 = player(after);
                        if (p2 != null) {
                            double drift = Math.hypot(pd(p2, "x") - pd(p1, "x"), pd(p2, "z") - pd(p1, "z"));
                            if (drift > 0.5) inputViolations++;
                        }
                    }
                    JsonObject result = getResult(tid);
                    if (!result.has("complete") || !result.get("complete").getAsBoolean()) stateInconsistencies++;
                }
            } catch (Exception e) {
                exceptions++;
                failed++;
                pcount[2]++;
                System.err.println("GEO_AUTONOMY_PROBE_SOAK_ERROR iter=" + iter + " " + e);
            }
            long now = System.currentTimeMillis();
            if (now >= nextSample || iter == 1) {
                nextSample = now + 15000;
                try {
                    JsonObject m = serviceMetrics();
                    long rss = m.has("rssBytes") ? m.get("rssBytes").getAsLong() / 1024L : procRssKb(servicePid);
                    long heap = m.has("heapUsedBytes") ? m.get("heapUsedBytes").getAsLong() : -1;
                    long threads = m.has("threads") ? m.get("threads").getAsLong() : procThreads(servicePid);
                    long queue = m.has("actionQueue") ? m.get("actionQueue").getAsLong() : -1;
                    long history = m.has("actionHistory") ? m.get("actionHistory").getAsLong() : -1;
                    long pending = m.has("pending") ? m.get("pending").getAsLong() : -1;
                    long rid = m.has("requestIdCache") ? m.get("requestIdCache").getAsLong() : -1;
                    long fb = m.has("feedbackCount") ? m.get("feedbackCount").getAsLong() : -1;
                    long tasks = m.has("tasks") ? m.get("tasks").getAsLong() : -1;
                    long op = m.has("observationsMaxPending") ? m.get("observationsMaxPending").getAsLong()
                            : (m.has("observationsPending") ? m.get("observationsPending").getAsLong() : -1);
                    long oc = m.has("observationsCompleted") ? m.get("observationsCompleted").getAsLong() : -1;
                    long of = m.has("observationsFailed") ? m.get("observationsFailed").getAsLong() : -1;
                    long ot = m.has("observationsTimedOut") ? m.get("observationsTimedOut").getAsLong() : -1;
                    long os = m.has("observationsStale") ? m.get("observationsStale").getAsLong() : -1;
                    long orj = m.has("observationsRejected") ? m.get("observationsRejected").getAsLong() : -1;
                    long bc = m.has("blockIdCache") ? m.get("blockIdCache").getAsLong() : -1;
                    long reconn = m.has("reconnects") ? m.get("reconnects").getAsLong() : 0;
                    boolean conn = !m.has("connected") || m.get("connected").getAsBoolean();
                    if (!conn) connectedSeen = false;
                    if (rssStart < 0) rssStart = rss;
                    if (threadsStart < 0) threadsStart = threads;
                    rssPeak = Math.max(rssPeak, rss);
                    heapPeak = Math.max(heapPeak, heap);
                    threadsPeak = Math.max(threadsPeak, threads);
                    reconnectsMax = Math.max(reconnectsMax, reconn);
                    if (queue > queueMax) queueMax = queue;
                    if (history > historyMax) historyMax = history;
                    if (pending > pendingMax) pendingMax = pending;
                    if (rid > ridCacheMax) ridCacheMax = rid;
                    if (fb > feedbackMax) feedbackMax = fb;
                    if (op > obsPendingMax) obsPendingMax = op;
                    if (oc > obsCompletedMax) obsCompletedMax = oc;
                    if (of > obsFailedMax) obsFailedMax = of;
                    if (ot > obsTimedOutMax) obsTimedOutMax = ot;
                    if (os > obsStaleMax) obsStaleMax = os;
                    if (orj > obsRejectedMax) obsRejectedMax = orj;
                    if (bc > blockCacheMax) blockCacheMax = bc;
                    System.out.println("GEO_AUTONOMY_PROBE_SOAK_SAMPLE t=" + ((now - start) / 1000)
                            + " phase=" + elapsedPhase(start) + " iter=" + iter + " tasks=" + tasks
                            + " ok=" + success + " fail=" + failed + " replans=" + replans
                            + " obsReq=" + obsRequests + " obsErrors=" + obsErrors
                            + " rssKb=" + rss + " heapUsedBytes=" + heap + " threads=" + threads
                            + " actionQueue=" + queue + " actionHistory=" + history
                            + " pending=" + pending + " requestIdCache=" + rid + " feedbackCount=" + fb
                            + " obsPending=" + op + " obsCompleted=" + oc + " obsFailed=" + of
                            + " obsTimedOut=" + ot + " obsStale=" + os + " obsRejected=" + orj
                            + " reconnects=" + reconn + " blockIdCache=" + bc);
                    System.out.flush();
                } catch (Exception e) {
                    System.err.println("GEO_AUTONOMY_PROBE_SOAK_METRICS_ERROR " + e);
                }
            }
            if (System.currentTimeMillis() >= targetEnd) break;
        }
        long elapsedMs = System.currentTimeMillis() - start;
        boolean durationOk = elapsedMs >= soakSeconds * 1000L && elapsedMs >= 1_200_000L;
        boolean ok = durationOk && failed == 0 && exceptions == 0 && inputViolations == 0
                && stateInconsistencies == 0 && obsErrors == 0 && connectedSeen;
        StringBuilder ph = new StringBuilder();
        for (var e : phases.entrySet()) {
            if (ph.length() > 0) ph.append(',');
            long[] v = e.getValue();
            ph.append(e.getKey()).append(':').append(v[1]).append('/').append(v[0]);
        }
        System.out.println("GEO_AUTONOMY_PROBE_SOAK_PERF tasks=" + taskCount + " success=" + success
                + " failed=" + failed + " exceptions=" + exceptions
                + " input_not_released=" + inputViolations + " state_inconsistencies=" + stateInconsistencies
                + " replans=" + replans + " expected_planA_failures=" + expectedPlanAFailures
                + " obs_requests=" + obsRequests + " obs_errors=" + obsErrors
                + " elapsed_ms=" + elapsedMs + " phases=" + ph
                + " submit_ms_avg=" + String.format(Locale.ROOT, "%.2f", avg(submitMs))
                + " submit_ms_p95=" + pct(submitMs, 95) + " submit_ms_max=" + pct(submitMs, 100)
                + " feedback_ms_avg=" + String.format(Locale.ROOT, "%.2f", avg(feedbackMs))
                + " completion_ms_avg=" + String.format(Locale.ROOT, "%.2f", avg(completionMs))
                + " completion_ms_max=" + pct(completionMs, 100)
                + " service_rss_kb_start=" + rssStart + " service_rss_kb_peak=" + rssPeak
                + " service_heap_used_bytes_peak=" + heapPeak
                + " service_threads_start=" + threadsStart + " service_threads_peak=" + threadsPeak
                + " actionQueue_max=" + queueMax + " actionHistory_max=" + historyMax
                + " pending_max=" + pendingMax + " requestIdCache_max=" + ridCacheMax
                + " feedbackCount_max=" + feedbackMax
                + " observationsPending_max=" + obsPendingMax
                + " observationsCompleted_max=" + obsCompletedMax
                + " observationsFailed_max=" + obsFailedMax
                + " observationsTimedOut_max=" + obsTimedOutMax
                + " observationsStale_max=" + obsStaleMax
                + " observationsRejected_max=" + obsRejectedMax
                + " reconnects=" + reconnectsMax + " blockIdCache_max=" + blockCacheMax
                + " connected=" + connectedSeen);
        System.out.flush();
        return ok;
    }

    private static String elapsedPhase(long start) {
        long s = (System.currentTimeMillis() - start) / 1000L;
        if (s < 120) return "startup";
        if (s < 240) return "warmup";
        return "stable";
    }
}
