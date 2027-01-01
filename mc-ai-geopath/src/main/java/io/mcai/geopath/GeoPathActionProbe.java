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
public final class GeoPathActionProbe {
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
    private int fixtureWaitMs = 700;
    private Path snapshotsLog;
    private long servicePid = -1;

    private GeoPathActionProbe() {
    }

    public static void main(String[] args) throws Exception {
        try {
            int code = run(args);
            if (code != 0) System.exit(code);
        } catch (Exception e) {
            System.err.println("GEO_ACTION_PROBE_ERROR " + e);
            System.exit(2);
        }
    }

    static int run(String[] args) throws Exception {
        String api = null;
        String mode = "e2e";
        long overall = 420;
        long soakSeconds = 930;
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
        GeoPathActionProbe p = new GeoPathActionProbe();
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
        System.out.println("GEO_ACTION_PROBE_READY url=" + p.rpcUrl + " mode=" + mode);
        System.out.flush();
        boolean ok;
        if ("e2e".equals(mode)) ok = p.runE2e(deadline);
        else if ("soak".equals(mode)) ok = p.runSoak(deadline, soakSeconds);
        else throw new IllegalArgumentException("unknown mode: " + mode);
        if (!ok || p.failures > 0) {
            System.err.println("GEO_ACTION_PROBE_FAILED failures=" + p.failures + " checks=" + p.checks);
            return 1;
        }
        System.out.println("e2e".equals(mode) ? "GEO_ACTION_PROBE_OK" : "GEO_ACTION_PROBE_SOAK_OK");
        System.out.println("e2e".equals(mode) ? "TASK_ACTION_E2E_OK" : "TASK_ACTION_SOAK_OK");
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
        System.out.println("GEO_ACTION_PROBE_SCENARIO name=" + name + " ok=" + ok + " " + detail);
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
        cmds.add("kill @e[type=minecraft:cow]");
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

    // ---------------------------------------------------------------- E2E

    private boolean runE2e(long deadline) throws Exception {
        int unauth = 0;
        try {
            post(rpcUrl, "{\"protocolVersion\":\"1.0\",\"requestId\":\"u1\",\"method\":\"task.list\",\"params\":{}}", false);
        } catch (ApiError e) {
            unauth = "UNAUTHORIZED".equals(e.code) ? 401 : 0;
        }
        scenario("auth_required", unauth == 401, "http=" + unauth);

        JsonObject warm = waitReady(25000);
        JsonObject wp = player(warm);
        if (wp == null) throw new IllegalStateException("warmup has no player");
        int bx = (int) Math.floor(pd(wp, "x"));
        int by = (int) Math.floor(pd(wp, "y"));
        int bz = (int) Math.floor(pd(wp, "z"));
        System.out.println("GEO_ACTION_PROBE_CLIENT_START x=" + pd(wp, "x") + " y=" + pd(wp, "y")
                + " z=" + pd(wp, "z") + " bx=" + bx + " by=" + by + " bz=" + bz);
        System.out.flush();
        int breakPosX = bx + 2, breakPosY = by, breakPosZ = bz;
        int placeX = bx + 2, placeY = by, placeZ = bz + 2;
        int occupiedX = bx + 2, occupiedY = by, occupiedZ = bz - 2;

        // 1) main mixed task submitted through MCP: select/break/place/use/interact
        fixture(resetBase(bx, by, bz));
        JsonObject expectMilk = new JsonObject();
        JsonObject gain = new JsonObject();
        gain.addProperty("minecraft:milk_bucket", 1);
        expectMilk.add("itemGain", gain);
        JsonObject mainRoot = seq(
                selectSlot(0),
                breakBlock(breakPosX, breakPosY, breakPosZ, "UP", 15000L),
                waitNode(4),
                selectSlot(1),
                placeBlock(placeX, placeY, placeZ, "minecraft:cobblestone", "UP", 1, 15000L),
                selectSlot(2),
                lookAt(0f, -90f),
                useItem("minecraft:milk_bucket", "main", 40, 20000L),
                selectSlot(3),
                lookAt(0f, 0f),
                interactEntity(null, "minecraft:cow", "main", expectMilk, 15000L));
        String mainKey = "action-main-" + System.nanoTime();
        JsonObject mcpSnap = mcpSubmit(mainKey, programOf(mainRoot), null, 45000L);
        String mainId = taskId(mcpSnap);
        JsonObject mainDone = waitTerminal(mainId, 35000L);
        saveSnapshot("main", mainDone);
        JsonObject mainResult = getResult(mainId);
        boolean mainOk = "COMPLETED".equals(state(mainDone))
                && mainResult.has("complete") && mainResult.get("complete").getAsBoolean()
                && allVerified(mainDone, "select_slot", "break_block", "place_block", "interact_entity")
                && "VERIFIED".equals(actionVerification(mainDone, "use_item"));
        if (mainOk) {
            // actions count should include all operation types exercised in the main task
            Map<String, JsonObject> map = actionsByType(mainDone);
            mainOk = map.containsKey("select_slot") && map.containsKey("break_block")
                    && map.containsKey("place_block") && map.containsKey("use_item")
                    && map.containsKey("interact_entity");
        }
        scenario("main_combined_mcp", mainOk,
                "task=" + mainId + " state=" + state(mainDone) + " error=" + errorCode(mainDone)
                        + " verified=[" + verificationDetail(mainDone) + "] complete=" + mainResult.get("complete"));
        if (!mainOk) {
            // continue other scenarios so we collect all evidence in one run
        }
        // verify actions history field exists and bounded metadata if present
        boolean historyOk = mainDone.has("actions") && mainDone.get("actions").isJsonArray()
                && mainDone.getAsJsonArray("actions").size() <= 32;
        scenario("action_history_bounded", historyOk,
                "actions=" + (mainDone.has("actions") ? mainDone.getAsJsonArray("actions").size() : -1));

        // 2) failure: break air target, place missing item, interact missing entity
        fixture(resetBase(bx, by, bz));
        JsonObject failAirTask = submit("action-fail-air-" + System.nanoTime(), programOf(seq(
                selectSlot(0),
                breakBlock(bx + 2, by, bz + 3, "UP", 3000L))), null, 15000L);
        JsonObject failAirDone = waitTerminal(taskId(failAirTask), 12000L);
        saveSnapshot("fail_air", failAirDone);
        boolean failAirOk = "FAILED".equals(state(failAirDone))
                && !errorCode(failAirDone).isBlank()
                && !"COMPLETED".equals(actionState(failAirDone, "break_block"))
                && !"VERIFIED".equals(actionVerification(failAirDone, "break_block"));
        scenario("failure_break_air", failAirOk,
                "state=" + state(failAirDone) + " errorCode=" + errorCode(failAirDone)
                        + " actions=[" + verificationDetail(failAirDone) + "]");

        fixture(resetBase(bx, by, bz));
        JsonObject failEntityTask = submit("action-fail-entity-" + System.nanoTime(), programOf(seq(
                interactEntity(new com.google.gson.JsonPrimitive(999999), null, "main", null, 3000L))),
                null, 15000L);
        JsonObject failEntityDone = waitTerminal(taskId(failEntityTask), 12000L);
        saveSnapshot("fail_entity", failEntityDone);
        boolean failEntityOk = "FAILED".equals(state(failEntityDone))
                && !errorCode(failEntityDone).isBlank()
                && !"COMPLETED".equals(actionState(failEntityDone, "interact_entity"));
        scenario("failure_missing_entity", failEntityOk,
                "state=" + state(failEntityDone) + " errorCode=" + errorCode(failEntityDone)
                        + " actions=[" + verificationDetail(failEntityDone) + "]");

        fixture(resetBase(bx, by, bz));
        JsonObject failItemTask = submit("action-fail-item-" + System.nanoTime(), programOf(seq(
                selectSlot(0),
                useItem("minecraft:diamond_sword", "main", 1, 3000L))), null, 15000L);
        JsonObject failItemDone = waitTerminal(taskId(failItemTask), 12000L);
        saveSnapshot("fail_item", failItemDone);
        boolean failItemOk = "FAILED".equals(state(failItemDone))
                && !errorCode(failItemDone).isBlank()
                && !"COMPLETED".equals(actionState(failItemDone, "use_item"));
        scenario("failure_wrong_item", failItemOk,
                "state=" + state(failItemDone) + " errorCode=" + errorCode(failItemDone)
                        + " actions=[" + verificationDetail(failItemDone) + "]");

        // 3) mismatch: place cobblestone on an already-occupied stone target
        fixture(resetBase(bx, by, bz));
        JsonObject mismatchTask = submit("action-mismatch-" + System.nanoTime(), programOf(seq(
                selectSlot(1),
                placeBlock(occupiedX, occupiedY, occupiedZ, "minecraft:cobblestone", "UP", 1, 6000L))),
                null, 15000L);
        JsonObject mismatchDone = waitTerminal(taskId(mismatchTask), 12000L);
        saveSnapshot("mismatch_place_occupied", mismatchDone);
        String mismatchCode = errorCode(mismatchDone);
        boolean mismatchOk = "FAILED".equals(state(mismatchDone))
                && !mismatchCode.isBlank()
                && !"VERIFIED".equals(actionVerification(mismatchDone, "place_block"))
                && !"COMPLETED".equals(state(mismatchDone));
        scenario("mismatch_place_occupied", mismatchOk,
                "state=" + state(mismatchDone) + " errorCode=" + mismatchCode
                        + " actions=[" + verificationDetail(mismatchDone) + "]");

        // 4) pause/resume around a navigation+action task
        fixture(resetBase(bx, by, bz));
        JsonObject pauseRoot = seq(
                moveNode(bx + 1.5, by, bz + 0.5),
                selectSlot(0),
                breakBlock(breakPosX, breakPosY, breakPosZ, "UP", 15000L),
                waitNode(4));
        JsonObject pauseSnap = submit("action-pause-" + System.nanoTime(), programOf(pauseRoot), null, 30000L);
        String pauseId = taskId(pauseSnap);
        waitState(pauseId, Set.of("RUNNING"), 5000);
        JsonObject pauseRun = get(pauseId);
        double pauseX = pd(player(pauseRun), "x");
        JsonObject paused = pauseTask(pauseId);
        boolean pausedOk = "PAUSED".equals(state(paused));
        JsonObject atPause = player(paused);
        double pauseDrift = 0;
        if (atPause != null) {
            for (int i = 0; i < 6; i++) {
                Thread.sleep(100);
                JsonObject cur = get(pauseId);
                JsonObject cp = player(cur);
                if (cp != null) {
                    pauseDrift = Math.max(pauseDrift, Math.hypot(pd(cp, "x") - pd(atPause, "x"),
                            pd(cp, "z") - pd(atPause, "z")));
                }
                if (!"PAUSED".equals(state(cur))) pausedOk = false;
            }
        }
        JsonObject resumed = resumeTask(pauseId);
        JsonObject pauseDone = waitTerminal(pauseId, 25000L);
        saveSnapshot("pause_move_action", pauseDone);
        boolean pauseOk = pausedOk && pauseDrift <= 0.8 && "RUNNING".equals(state(resumed))
                && "COMPLETED".equals(state(pauseDone))
                && "VERIFIED".equals(actionVerification(pauseDone, "break_block"));
        scenario("pause_resume_move_action", pauseOk,
                "paused=" + state(paused) + " drift=" + String.format(Locale.ROOT, "%.2f", pauseDrift)
                        + " final=" + state(pauseDone) + " actions=[" + verificationDetail(pauseDone) + "]");

        // in-flight action pause policy: contract allows TASK_STATE_INVALID rejection or safe cancel.
        fixture(resetBase(bx, by, bz));
        fixture(List.of("setblock " + breakPosX + " " + breakPosY + " " + breakPosZ + " minecraft:obsidian"));
        JsonObject inFlightPauseTask = submit("action-inflight-pause-" + System.nanoTime(), programOf(seq(
                selectSlot(0), breakBlock(breakPosX, breakPosY, breakPosZ, "UP", 30000L))), null, 35000L);
        String ifpId = taskId(inFlightPauseTask);
        JsonObject ifpRunning = waitActionRunning(ifpId, "break_block", 8000);
        String ifpPolicy = "not-started";
        boolean ifpOk = false;
        if (ifpRunning != null && "RUNNING".equals(state(ifpRunning))
                && ifpRunning.has("currentAction")) {
            try {
                JsonObject p = pauseTask(ifpId);
                if ("PAUSED".equals(state(p))) {
                    ifpPolicy = "accepted-paused";
                    // safe-termination policy: task must not keep running an in-flight action
                    JsonObject c = cancelTask(ifpId);
                    JsonObject d = waitTerminal(ifpId, 8000);
                    ifpOk = ("CANCELLED".equals(state(c)) || "CANCELLED".equals(state(d)))
                            && !"VERIFIED".equals(actionVerification(d, "break_block"));
                } else {
                    ifpPolicy = "accepted-other:" + state(p);
                }
            } catch (ApiError e) {
                ifpPolicy = "rejected:" + e.code;
                if ("TASK_STATE_INVALID".equals(e.code)) {
                    JsonObject still = get(ifpId);
                    JsonObject c = cancelTask(ifpId);
                    JsonObject d = waitTerminal(ifpId, 8000);
                    saveSnapshot("inflight_pause", d);
                    ifpOk = "RUNNING".equals(state(still))
                            && ("CANCELLED".equals(state(c)) || "CANCELLED".equals(state(d)))
                            && !"VERIFIED".equals(actionVerification(d, "break_block"));
                }
            }
        }
        if (ifpOk) saveSnapshot("inflight_pause", get(ifpId));
        scenario("inflight_action_pause_policy", ifpOk,
                "policy=" + ifpPolicy + " state=" + state(get(ifpId)) + " error=" + errorCode(get(ifpId)));

        // 5) in-flight break cancel via task.cancel -> action_cancel
        fixture(resetBase(bx, by, bz));
        fixture(List.of("setblock " + breakPosX + " " + breakPosY + " " + breakPosZ + " minecraft:obsidian"));
        JsonObject cancelBreakTask = submit("action-cancel-break-" + System.nanoTime(), programOf(seq(
                selectSlot(0), breakBlock(breakPosX, breakPosY, breakPosZ, "UP", 30000L))), null, 35000L);
        String cbId = taskId(cancelBreakTask);
        waitActionRunning(cbId, "break_block", 8000);
        JsonObject cbCancel = cancelTask(cbId);
        JsonObject cbDone = waitTerminal(cbId, 6000L);
        saveSnapshot("cancel_break", cbDone);
        boolean cancelBreakOk = "CANCELLED".equals(state(cbCancel)) && "CANCELLED".equals(state(cbDone))
                && !"VERIFIED".equals(actionVerification(cbDone, "break_block"));
        scenario("cancel_inflight_break", cancelBreakOk,
                "state=" + state(cbDone) + " error=" + errorCode(cbDone)
                        + " actions=[" + verificationDetail(cbDone) + "]");
        Thread.sleep(400);
        // after cancellation the client must not keep breaking: a fresh task can run
        fixture(resetBase(bx, by, bz));
        JsonObject afterCancelTask = submit("action-after-cancel-" + System.nanoTime(), programOf(seq(
                selectSlot(0), selectSlot(1))), null, 15000L);
        JsonObject afterCancelDone = waitTerminal(taskId(afterCancelTask), 10000L);
        scenario("after_cancel_new_task", "COMPLETED".equals(state(afterCancelDone)),
                "state=" + state(afterCancelDone) + " error=" + errorCode(afterCancelDone));

        // 6) in-flight use_hold cancel via task.cancel -> action_cancel
        fixture(resetBase(bx, by, bz));
        JsonObject cancelHoldTask = submit("action-cancel-hold-" + System.nanoTime(), programOf(seq(
                selectSlot(2), lookAt(0f, -90f), useItem("minecraft:milk_bucket", "main", 200, 30000L))), null, 35000L);
        String chId = taskId(cancelHoldTask);
        JsonObject chRunning = waitActionRunning(chId, "use_item", 8000);
        JsonObject chCancel = cancelTask(chId);
        JsonObject chDone = waitTerminal(chId, 6000L);
        saveSnapshot("cancel_hold", chDone);
        boolean cancelHoldOk = "CANCELLED".equals(state(chCancel)) && "CANCELLED".equals(state(chDone))
                && !"VERIFIED".equals(actionVerification(chDone, "use_item"));
        scenario("cancel_inflight_use_hold", cancelHoldOk,
                "startedState=" + state(chRunning) + " state=" + state(chDone)
                        + " error=" + errorCode(chDone) + " actions=[" + verificationDetail(chDone) + "]");
        Thread.sleep(400);

        // 7) action timeout
        fixture(resetBase(bx, by, bz));
        fixture(List.of("setblock " + breakPosX + " " + breakPosY + " " + breakPosZ + " minecraft:obsidian"));
        JsonObject timeoutTask = submit("action-timeout-" + System.nanoTime(), programOf(seq(
                selectSlot(0), breakBlock(breakPosX, breakPosY, breakPosZ, "UP", 700L))), null, 15000L);
        JsonObject timeoutDone = waitTerminal(taskId(timeoutTask), 12000L);
        saveSnapshot("action_timeout", timeoutDone);
        String toCode = errorCode(timeoutDone);
        String toActionCode = actionErrorCode(timeoutDone, "break_block");
        boolean timeoutOk = "FAILED".equals(state(timeoutDone))
                && (toCode.contains("TIMEOUT") || lastErrorCode(timeoutDone).contains("TIMEOUT"))
                && !"VERIFIED".equals(actionVerification(timeoutDone, "break_block"));
        scenario("action_timeout", timeoutOk,
                "state=" + state(timeoutDone) + " errorCode=" + toCode
                        + " actionErrorCode=" + toActionCode
                        + " actions=[" + verificationDetail(timeoutDone) + "]");

        // 8) idempotency with action AST
        fixture(resetBase(bx, by, bz));
        JsonObject idemProg = programOf(seq(selectSlot(0), selectSlot(1)));
        String idemKey = "action-idem-" + System.nanoTime();
        JsonObject idem1 = submit(idemKey, idemProg, null, 15000L);
        String idemId = taskId(idem1);
        JsonObject idemDone = waitTerminal(idemId, 10000L);
        JsonObject idem2 = submit(idemKey, idemProg, null, 15000L);
        boolean idemSame = idemId.equals(taskId(idem2)) && "COMPLETED".equals(state(idem2));
        boolean idemConflict = false;
        String conflictCode = "";
        try {
            submit(idemKey, programOf(seq(selectSlot(0), selectSlot(2))), null, 15000L);
        } catch (ApiError e) {
            idemConflict = "IDEMPOTENCY_CONFLICT".equals(e.code);
            conflictCode = e.code;
        }
        scenario("action_idempotency", idemSame && idemConflict,
                "same=" + idemSame + " conflict=" + conflictCode + " completed=" + state(idemDone));

        // 9) real DIMENSION_CHANGED: in-flight action when crossing into the nether.
        // Script grants effects, teleports to a safe nether platform, fills after tp and closes
        // residual loading screen via the test-only client.command (not an operation result).
        fixture(resetBase(bx, by, bz));
        JsonObject dimRoot = seq(selectSlot(2), lookAt(0f, -90f), useItem("minecraft:milk_bucket", "main", 200, 30000L));
        JsonObject dimTask = submit("action-dimension-" + System.nanoTime(), programOf(dimRoot), null, 35000L);
        String dimId = taskId(dimTask);
        JsonObject dimRunning = waitActionRunning(dimId, "use_item", 8000);
        System.out.println("GEO_ACTION_PROBE_DIMENSION_READY task=" + dimId);
        System.out.flush();
        JsonObject dimDone = waitTerminal(dimId, 18000L);
        saveSnapshot("dimension_changed", dimDone);
        String dimCode = errorCode(dimDone);
        boolean dimOk = "FAILED".equals(state(dimDone))
                && "DIMENSION_CHANGED".equals(dimCode)
                && !"VERIFIED".equals(actionVerification(dimDone, "use_item"));
        scenario("real_dimension_changed", dimOk,
                "state=" + state(dimDone) + " errorCode=" + dimCode
                        + " actions=[" + verificationDetail(dimDone) + "]");
        // wait for script close_screen and verify a fresh task works in the new dimension
        Thread.sleep(3200);
        JsonObject newDimWarm = null;
        try {
            newDimWarm = waitReady(15000);
        } catch (Exception e) {
            System.out.println("GEO_ACTION_PROBE_DIM_NEW_SESSION_WAIT " + e.getMessage());
        }
        boolean newDimOk = false;
        String newDimDetail = "warmup-failed";
        if (newDimWarm != null) {
            JsonObject newDimTask = submit("action-new-dim-" + System.nanoTime(), programOf(seq(
                    selectSlot(0), selectSlot(1))), null, 15000L);
            String ndId = taskId(newDimTask);
            JsonObject ndDone = waitTerminal(ndId, 12000L);
            saveSnapshot("new_dimension_task", ndDone);
            newDimOk = "COMPLETED".equals(state(ndDone))
                    && allVerified(ndDone, "select_slot");
            newDimDetail = "state=" + state(ndDone) + " error=" + errorCode(ndDone)
                    + " verified=[" + verificationDetail(ndDone) + "]";
        }
        scenario("new_dimension_task", newDimOk, newDimDetail);

        // 10) disconnect with an in-flight action
        fixture(resetBase(bx, by, bz));
        JsonObject dcTask = submit("action-disconnect-" + System.nanoTime(), programOf(seq(
                selectSlot(2), lookAt(0f, -90f), useItem("minecraft:milk_bucket", "main", 200, 30000L))), null, 35000L);
        String dcId = taskId(dcTask);
        waitActionRunning(dcId, "use_item", 8000);
        System.out.println("GEO_ACTION_PROBE_DISCONNECT_READY task=" + dcId);
        System.out.flush();
        JsonObject dcDone = waitTerminal(dcId, 18000L);
        saveSnapshot("client_disconnect", dcDone);
        String dcCode = errorCode(dcDone);
        boolean dcOk = "FAILED".equals(state(dcDone))
                && ("CLIENT_DISCONNECTED".equals(dcCode) || dcCode.contains("DISCONNECT"))
                && !"VERIFIED".equals(actionVerification(dcDone, "use_item"));
        Thread.sleep(500);
        JsonObject dcAfter = get(dcId);
        JsonObject metrics = null;
        boolean metricsOk = false;
        try {
            metrics = serviceMetrics();
            metricsOk = metrics.has("rssBytes") || metrics.has("threads") || metrics.has("tasks");
        } catch (Exception e) {
            metricsOk = false;
        }
        boolean dcStable = "FAILED".equals(state(dcAfter));
        scenario("client_disconnect", dcOk && dcStable && metricsOk,
                "state=" + state(dcDone) + " errorCode=" + dcCode + " stable=" + dcStable
                        + " serviceMetrics=" + metricsOk + " error=" + errorCode(dcDone));
        return failures == 0 && !deadlineExpired(deadline);
    }

    private static boolean deadlineExpired(long deadline) {
        if (System.currentTimeMillis() > deadline) {
            System.err.println("GEO_ACTION_PROBE_DEADLINE_EXCEEDED");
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
        // Simple pattern: reset fixture, submit a mixed operation task, verify, sample metrics.
        long start = System.currentTimeMillis();
        long targetEnd = start + soakSeconds * 1000L;
        JsonObject warm = waitReady(25000);
        JsonObject wp = player(warm);
        if (wp == null) throw new IllegalStateException("warmup has no player");
        int bx = (int) Math.floor(pd(wp, "x"));
        int by = (int) Math.floor(pd(wp, "y"));
        int bz = (int) Math.floor(pd(wp, "z"));
        System.out.println("GEO_ACTION_PROBE_SOAK_START soakSeconds=" + soakSeconds + " bx=" + bx + " by=" + by + " bz=" + bz);
        System.out.flush();
        JsonObject expectMilk = new JsonObject();
        JsonObject gain = new JsonObject();
        gain.addProperty("minecraft:milk_bucket", 1);
        expectMilk.add("itemGain", gain);
        List<Long> submitMs = new ArrayList<>();
        List<Long> feedbackMs = new ArrayList<>();
        List<Long> completionMs = new ArrayList<>();
        long success = 0, failed = 0, exceptions = 0, inputViolations = 0, stateInconsistencies = 0;
        long taskCount = 0;
        long historyMax = 0, queueMax = 0, pendingMax = 0, ridCacheMax = 0, feedbackMax = 0;
        long rssStart = -1, rssPeak = 0, heapPeak = 0, threadsStart = -1, threadsPeak = 0;
        Map<String, long[]> phases = new LinkedHashMap<>(); // count, success, failed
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
                // Rotate full mix with navigation on odd iterations.
                JsonObject root;
                if (iter % 2 == 0) {
                    root = seq(
                            moveNode(bx + 1.5, by, bz + 0.5),
                            selectSlot(0),
                            breakBlock(bx + 2, by, bz, "UP", 15000L),
                            waitNode(2),
                            selectSlot(1),
                            placeBlock(bx + 2, by, bz + 2, "minecraft:cobblestone", "UP", 1, 15000L),
                            selectSlot(2),
                            lookAt(0f, -90f),
                            useItem("minecraft:milk_bucket", "main", 40, 20000L),
                            selectSlot(3),
                            lookAt(0f, 0f),
                            interactEntity(null, "minecraft:cow", "main", expectMilk, 15000L));
                } else {
                    root = seq(
                            selectSlot(0),
                            breakBlock(bx + 2, by, bz, "UP", 15000L),
                            selectSlot(1),
                            placeBlock(bx + 2, by, bz + 2, "minecraft:cobblestone", "UP", 1, 15000L),
                            selectSlot(2),
                            lookAt(0f, -90f),
                            useItem("minecraft:milk_bucket", "main", 40, 20000L),
                            selectSlot(3),
                            lookAt(0f, 0f),
                            interactEntity(null, "minecraft:cow", "main", expectMilk, 15000L));
                }
                String key = "soak-" + System.nanoTime() + "-" + iter;
                long t0 = System.nanoTime();
                JsonObject snap = submit(key, programOf(root), null, 30000L);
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
                JsonObject done = waitTerminal(tid, 30000L);
                completionMs.add((System.nanoTime() - t0) / 1_000_000L);
                if (done != null) saveSnapshot("soak-" + iter, done);
                taskCount++;
                pcount[0]++;
                if ("COMPLETED".equals(state(done))
                        && allVerified(done, "select_slot", "break_block", "place_block", "interact_entity")
                        && "VERIFIED".equals(actionVerification(done, "use_item"))) {
                    success++;
                    pcount[1]++;
                } else {
                    failed++;
                    pcount[2]++;
                    System.err.println("GEO_ACTION_PROBE_SOAK_TASK_FAIL iter=" + iter + " " + brief(done));
                }
                // input release: after terminal, player position should stay put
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
            } catch (Exception e) {
                exceptions++;
                failed++;
                pcount[2]++;
                System.err.println("GEO_ACTION_PROBE_SOAK_ERROR iter=" + iter + " " + e);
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
                    if (rssStart < 0) rssStart = rss;
                    if (threadsStart < 0) threadsStart = threads;
                    rssPeak = Math.max(rssPeak, rss);
                    heapPeak = Math.max(heapPeak, heap);
                    threadsPeak = Math.max(threadsPeak, threads);
                    if (queue > queueMax) queueMax = queue;
                    if (history > historyMax) historyMax = history;
                    if (pending > pendingMax) pendingMax = pending;
                    if (rid > ridCacheMax) ridCacheMax = rid;
                    if (fb > feedbackMax) feedbackMax = fb;
                    System.out.println("GEO_ACTION_PROBE_SOAK_SAMPLE t=" + ((now - start) / 1000)
                            + " phase=" + elapsedPhase(start) + " iter=" + iter + " tasks=" + tasks
                            + " ok=" + success + " fail=" + failed
                            + " rssKb=" + rss + " heapUsedBytes=" + heap + " threads=" + threads
                            + " actionQueue=" + queue + " actionHistory=" + history
                            + " pending=" + pending + " requestIdCache=" + rid + " feedbackCount=" + fb);
                    System.out.flush();
                } catch (Exception e) {
                    System.err.println("GEO_ACTION_PROBE_SOAK_METRICS_ERROR " + e);
                }
            }
            if (System.currentTimeMillis() >= targetEnd) break;
        }
        long elapsedMs = System.currentTimeMillis() - start;
        boolean durationOk = elapsedMs >= soakSeconds * 1000L && elapsedMs >= 900_000L;
        boolean ok = durationOk && failed == 0 && exceptions == 0 && inputViolations == 0 && stateInconsistencies == 0;
        StringBuilder ph = new StringBuilder();
        for (var e : phases.entrySet()) {
            if (ph.length() > 0) ph.append(',');
            long[] v = e.getValue();
            ph.append(e.getKey()).append(':').append(v[1]).append('/').append(v[0]);
        }
        System.out.println("GEO_ACTION_PROBE_SOAK_PERF tasks=" + taskCount + " success=" + success
                + " failed=" + failed + " exceptions=" + exceptions
                + " input_not_released=" + inputViolations + " state_inconsistencies=" + stateInconsistencies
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
                + " feedbackCount_max=" + feedbackMax);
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
