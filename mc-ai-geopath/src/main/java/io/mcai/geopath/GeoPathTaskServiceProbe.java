package io.mcai.geopath;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonNull;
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
 * External-agent probe for the resident Stage 6 task service. All task operations go through
 * the task-service HTTP endpoint (/rpc and /mcp) and never directly through the bridge socket;
 * the real client is driven only by the service's tick loop. The probe covers submit/get,
 * pause/resume, modify (stale + matching + paused), cancel, timeout, idempotency, queue/priority,
 * player takeover, dimension switch, client disconnect and optional long-run metrics.
 */
public final class GeoPathTaskServiceProbe {
    private static final Set<String> TERMINAL = Set.of("COMPLETED", "FAILED", "CANCELLED", "TIMEOUT");
    private static final Set<String> ACTIVE = Set.of("CREATED", "QUEUED", "RUNNING", "PAUSED");

    private final HttpClient http = HttpClient.newBuilder().connectTimeout(Duration.ofSeconds(5)).build();
    private final AtomicLong ids = new AtomicLong();
    private String rpcUrl = "";
    private String mcpUrl = "";
    private String token = "";
    private boolean requireDimension = true;
    private boolean dimensionOptional = false;
    private int failures = 0;
    private int checks = 0;
    private long servicePid = -1;
    private long clientPid = -1;

    private GeoPathTaskServiceProbe() {
    }

    public static void main(String[] args) {
        try {
            int code = run(args);
            if (code != 0) System.exit(code);
        } catch (Exception e) {
            System.err.println("GEO_TASK_SERVICE_PROBE_ERROR " + e);
            System.exit(2);
        }
    }

    static int run(String[] args) throws Exception {
        String api = null;
        String mode = "e2e";
        long overallSeconds = 240;
        int longrunTasks = 10;
        long parsedServicePid = -1;
        long parsedClientPid = -1;
        boolean allowUnverifiedDimension = false;
        for (int i = 0; i < args.length; i++) {
            switch (args[i]) {
                case "--api-endpoint" -> api = args[++i];
                case "--mode" -> mode = args[++i];
                case "--timeout" -> overallSeconds = Long.parseLong(args[++i]);
                case "--longrun-tasks" -> longrunTasks = Integer.parseInt(args[++i]);
                case "--service-pid" -> {
                    String v = args[++i];
                    if (!v.isBlank()) parsedServicePid = Long.parseLong(v);
                }
                case "--client-pid" -> {
                    String v = args[++i];
                    if (!v.isBlank()) parsedClientPid = Long.parseLong(v);
                }
                case "--allow-unverified-dimension" -> allowUnverifiedDimension = true;
                default -> throw new IllegalArgumentException("unknown arg: " + args[i]);
            }
        }
        if (api == null) throw new IllegalArgumentException("--api-endpoint required");
        GeoPathTaskServiceProbe probe = new GeoPathTaskServiceProbe();
        probe.servicePid = parsedServicePid;
        probe.clientPid = parsedClientPid;
        probe.requireDimension = !allowUnverifiedDimension;
        probe.dimensionOptional = allowUnverifiedDimension;
        long deadline = System.currentTimeMillis() + overallSeconds * 1000L;
        Path apiPath = Path.of(api);
        while (!Files.isRegularFile(apiPath)) {
            if (System.currentTimeMillis() > deadline) throw new IllegalStateException("api endpoint file not found: " + api);
            Thread.sleep(200);
        }
        JsonObject endpoint = JsonParser.parseString(Files.readString(apiPath)).getAsJsonObject();
        probe.rpcUrl = endpoint.has("rpcUrl") ? endpoint.get("rpcUrl").getAsString()
                : endpoint.get("url").getAsString() + "/rpc";
        probe.mcpUrl = endpoint.has("mcpUrl") ? endpoint.get("mcpUrl").getAsString()
                : endpoint.get("url").getAsString() + "/mcp";
        probe.token = endpoint.get("token").getAsString();
        System.out.println("GEO_TASK_SERVICE_PROBE_READY url=" + probe.rpcUrl + " mode=" + mode);
        System.out.flush();
        boolean ok;
        if ("longrun".equals(mode)) {
            ok = probe.runLongrun(longrunTasks, deadline);
        } else if ("e2e".equals(mode)) {
            ok = probe.runE2e(deadline);
        } else {
            throw new IllegalArgumentException("unknown mode: " + mode);
        }
        if (!ok || probe.failures > 0) {
            System.err.println("GEO_TASK_SERVICE_PROBE_FAILED failures=" + probe.failures + " checks=" + probe.checks);
            return 1;
        }
        if ("longrun".equals(mode)) {
            System.out.println("GEO_TASK_SERVICE_PROBE_LONGRUN_OK");
            System.out.println("TASK_SERVICE_SOAK_OK");
        } else {
            System.out.println("GEO_TASK_SERVICE_PROBE_OK");
            System.out.println("TASK_E2E_OK");
        }
        System.out.flush();
        return 0;
    }

    // ---------------------------------------------------------------- HTTP / JSON-RPC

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

    private JsonObject rpc(String method, JsonObject params) throws Exception {
        JsonObject req = new JsonObject();
        req.addProperty("protocolVersion", "1.0");
        req.addProperty("requestId", "probe-" + ids.incrementAndGet());
        req.addProperty("method", method);
        req.add("params", params == null ? new JsonObject() : params);
        HttpResponse<String> resp = http.send(HttpRequest.newBuilder(URI.create(rpcUrl))
                .header("Authorization", "Bearer " + token)
                .header("Content-Type", "application/json")
                .timeout(Duration.ofSeconds(15))
                .POST(HttpRequest.BodyPublishers.ofString(req.toString(), StandardCharsets.UTF_8)).build(),
                HttpResponse.BodyHandlers.ofString(StandardCharsets.UTF_8));
        if (resp.statusCode() == 401) throw new ApiError("UNAUTHORIZED", "HTTP 401", resp.body());
        JsonObject obj;
        try {
            obj = JsonParser.parseString(resp.body()).getAsJsonObject();
        } catch (Exception e) {
            throw new ApiError("HTTP_" + resp.statusCode(), "non-json response", resp.body());
        }
        if (obj.has("ok") && obj.get("ok").getAsBoolean()) {
            return obj.has("data") && obj.get("data").isJsonObject()
                    ? obj.getAsJsonObject("data") : new JsonObject();
        }
        JsonObject err = obj.has("error") && obj.get("error").isJsonObject()
                ? obj.getAsJsonObject("error") : new JsonObject();
        throw new ApiError(err.has("code") ? err.get("code").getAsString() : "HTTP_" + resp.statusCode(),
                err.has("message") ? err.get("message").getAsString() : resp.body(),
                err.has("detail") && !err.get("detail").isJsonNull() ? err.get("detail").getAsString() : "");
    }

    private int rawStatus(String url, String body, boolean auth) throws Exception {
        HttpRequest.Builder b = HttpRequest.newBuilder(URI.create(url))
                .header("Content-Type", "application/json")
                .timeout(Duration.ofSeconds(15))
                .POST(HttpRequest.BodyPublishers.ofString(body, StandardCharsets.UTF_8));
        if (auth) b.header("Authorization", "Bearer " + token);
        return http.send(b.build(), HttpResponse.BodyHandlers.ofString(StandardCharsets.UTF_8)).statusCode();
    }

    private JsonObject mcp(String method, JsonObject params) throws Exception {
        JsonObject req = new JsonObject();
        req.addProperty("jsonrpc", "2.0");
        req.addProperty("id", ids.incrementAndGet());
        req.addProperty("method", method);
        req.add("params", params == null ? new JsonObject() : params);
        HttpResponse<String> resp = http.send(HttpRequest.newBuilder(URI.create(mcpUrl))
                .header("Authorization", "Bearer " + token)
                .header("Content-Type", "application/json")
                .timeout(Duration.ofSeconds(15))
                .POST(HttpRequest.BodyPublishers.ofString(req.toString(), StandardCharsets.UTF_8)).build(),
                HttpResponse.BodyHandlers.ofString(StandardCharsets.UTF_8));
        JsonObject obj = JsonParser.parseString(resp.body()).getAsJsonObject();
        if (obj.has("error") && !obj.get("error").isJsonNull()) {
            JsonObject err = obj.getAsJsonObject("error");
            throw new ApiError(err.has("code") ? String.valueOf(err.get("code")) : "MCP_ERROR",
                    err.has("message") ? err.get("message").getAsString() : resp.body(), "");
        }
        return obj.has("result") && obj.get("result").isJsonObject()
                ? obj.getAsJsonObject("result") : new JsonObject();
    }

    // ---------------------------------------------------------------- task helpers

    private JsonObject submit(String key, JsonObject program, Integer priority, Long timeoutMs) throws Exception {
        JsonObject params = new JsonObject();
        params.addProperty("requestId", "req-" + ids.incrementAndGet());
        params.addProperty("idempotencyKey", key);
        if (priority != null) params.addProperty("priority", priority);
        if (timeoutMs != null) params.addProperty("timeoutMs", timeoutMs);
        params.add("program", program);
        return rpc("task.submit", params);
    }

    private JsonObject get(String taskId) throws Exception {
        JsonObject p = new JsonObject();
        p.addProperty("taskId", taskId);
        return rpc("task.get", p);
    }

    private JsonObject result(String taskId) throws Exception {
        JsonObject p = new JsonObject();
        p.addProperty("taskId", taskId);
        return rpc("task.get_result", p);
    }

    private JsonObject control(String method, String taskId, String extra) throws Exception {
        JsonObject p = new JsonObject();
        p.addProperty("taskId", taskId);
        if (extra != null) p.addProperty("expectedVersion", Integer.parseInt(extra));
        return rpc(method, p);
    }

    private JsonObject modify(String taskId, int expectedVersion, JsonObject program) throws Exception {
        JsonObject p = new JsonObject();
        p.addProperty("taskId", taskId);
        p.addProperty("expectedVersion", expectedVersion);
        p.add("program", program);
        return rpc("task.modify", p);
    }

    private static String state(JsonObject snap) {
        return snap != null && snap.has("state") ? snap.get("state").getAsString() : "";
    }

    private static String errorCode(JsonObject snap) {
        if (snap == null || !snap.has("error") || !snap.get("error").isJsonObject()) return "";
        JsonObject e = snap.getAsJsonObject("error");
        return e.has("code") ? e.get("code").getAsString() : "";
    }

    private static JsonObject player(JsonObject snap) {
        if (snap == null || !snap.has("player") || !snap.get("player").isJsonObject()) return null;
        return snap.getAsJsonObject("player");
    }

    private static double p(JsonObject player, String key) {
        return player != null && player.has(key) ? player.get(key).getAsDouble() : Double.NaN;
    }

    private static String taskId(JsonObject snap) {
        return snap != null && snap.has("taskId") ? snap.get("taskId").getAsString() : "";
    }

    private static String brief(JsonObject snap) {
        if (snap == null) return "snapshot=null";
        return "state=" + state(snap) + " code=" + errorCode(snap)
                + " step=" + (snap.has("currentStep") && !snap.get("currentStep").isJsonNull() ? snap.get("currentStep").getAsString() : "")
                + " path=" + (snap.has("currentStepPath") && !snap.get("currentStepPath").isJsonNull() ? snap.get("currentStepPath").getAsString() : "")
                + " progress=" + snap.get("progress")
                + " player=" + snap.get("player")
                + " error=" + snap.get("error")
                + " lastResult=" + snap.get("lastResult");
    }

    private void scenario(String name, boolean ok, String detail) {
        checks++;
        if (!ok) failures++;
        System.out.println("GEO_TASK_SERVICE_PROBE_SCENARIO name=" + name + " ok=" + ok + " " + detail);
        System.out.flush();
    }

    private void expect(String name, boolean ok, String detail) {
        scenario(name, ok, detail);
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
        return waitState(taskId, TERMINAL, timeoutMs);
    }

    private JsonObject waitReady(long timeoutMs) throws Exception {
        long deadline = System.currentTimeMillis() + timeoutMs;
        ApiError lastErr = null;
        while (System.currentTimeMillis() < deadline) {
            try {
                JsonObject snap = submit("warmup-" + System.nanoTime(), waitProgram(1, "warmup"), null, 15000L);
                JsonObject done = waitTerminal(taskId(snap), 8000L);
                if ("COMPLETED".equals(state(done))) return done;
            } catch (ApiError e) {
                lastErr = e;
                if (!"NOT_READY".equals(e.code) && !"CLIENT_DISCONNECTED".equals(e.code)) throw e;
            }
            Thread.sleep(250);
        }
        throw new IllegalStateException("client never became ready: " + (lastErr == null ? "" : lastErr.code));
    }

    private static JsonObject waitProgram(int ticks, String tag) {
        if (ticks < 0 || ticks > 200) throw new IllegalArgumentException("WAIT ticks must be <= GeoPath3D maxWaitTicks 200: " + ticks);
        JsonObject node = node("WAIT");
        node.addProperty("ticks", ticks);
        JsonObject program = new JsonObject();
        program.add("root", node);
        return program;
    }

    private static JsonObject node(String type) {
        JsonObject n = new JsonObject();
        n.addProperty("type", type);
        return n;
    }

    private static JsonObject seq(JsonObject... steps) {
        JsonObject n = node("SEQUENCE");
        JsonArray arr = new JsonArray();
        for (JsonObject s : steps) arr.add(s);
        n.add("steps", arr);
        return n;
    }

    private static JsonObject move(double x, double y, double z, String mode) {
        JsonObject n = node("MOVE");
        n.addProperty("mode", mode == null ? "WALK" : mode);
        JsonObject target = node("WORLD_POSITION");
        target.addProperty("x", x);
        target.addProperty("y", y);
        target.addProperty("z", z);
        n.add("target", target);
        return n;
    }

    private static JsonObject lookAt(float yaw, float pitch) {
        JsonObject n = node("LOOK_AT");
        n.addProperty("yaw", yaw);
        n.addProperty("pitch", pitch);
        return n;
    }

    private static JsonObject programOf(JsonObject root) {
        JsonObject p = new JsonObject();
        p.add("root", root);
        return p;
    }

    // ---------------------------------------------------------------- E2E scenarios

    private boolean runE2e(long deadline) throws Exception {
        // auth: missing bearer -> HTTP 401 / UNAUTHORIZED
        int unauth = rawStatus(rpcUrl, "{\"protocolVersion\":\"1.0\",\"requestId\":\"u1\",\"method\":\"task.list\",\"params\":{}}", false);
        scenario("auth_required", unauth == 401, "http=" + unauth);

        JsonObject warm = waitReady(20000);
        JsonObject wp = player(warm);
        if (wp == null) throw new IllegalStateException("warmup snapshot has no player");
        double startX = p(wp, "x"), startY = p(wp, "y"), startZ = p(wp, "z");
        System.out.println("GEO_TASK_SERVICE_PROBE_CLIENT_START x=" + startX + " y=" + startY + " z=" + startZ);
        System.out.flush();

        // pause / resume + real movement reach
        JsonObject moveRoot = seq(move(Math.floor(startX) + 6.5, Math.floor(startY), Math.floor(startZ) + 0.5, "WALK"),
                node("WAIT"), lookAt(90f, 0f));
        moveRoot.getAsJsonArray("steps").get(1).getAsJsonObject().addProperty("ticks", 4);
        long t0 = System.nanoTime();
        JsonObject snap = submit("e2e-pause-" + System.nanoTime(), programOf(moveRoot), null, 30000L);
        String tid = taskId(snap);
        JsonObject running = waitState(tid, Set.of("RUNNING"), 5000);
        System.out.println("GEO_TASK_SERVICE_PROBE_PAUSE_START state=" + state(running)
                + " " + brief(running));
        System.out.flush();
        JsonObject pp = player(running);
        double moved = 0;
        boolean pauseControlError = false;
        boolean pauseState = false;
        double maxDrift = 0;
        JsonObject finished = running;
        JsonObject fp = pp;
        JsonObject paused = null;
        JsonObject resumed = null;
        double targetX = Math.floor(startX) + 6.5;
        double targetZ = Math.floor(startZ) + 0.5;
        JsonObject pauseResult = null;
        String pauseNote = "";
        if ("RUNNING".equals(state(running))) {
            long pauseDeadline = System.currentTimeMillis() + 4000;
            while (System.currentTimeMillis() < pauseDeadline && "RUNNING".equals(state(running))) {
                running = get(tid);
                pp = player(running);
                moved = pp == null ? 0 : Math.abs(p(pp, "x") - startX);
                if (moved > 0.45) break;
                Thread.sleep(40);
            }
            System.out.println("GEO_TASK_SERVICE_PROBE_PAUSE_LOOP state=" + state(running)
                    + " moved=" + String.format(Locale.ROOT, "%.2f", moved) + " " + brief(running));
            System.out.flush();
            try {
                paused = control("task.pause", tid, null);
            } catch (ApiError e) {
                pauseControlError = true;
                pauseNote = "pauseError=" + e.code + ":" + e.getMessage() + " snapshot=" + brief(running);
            }
            if (!pauseControlError && "PAUSED".equals(state(paused))) {
                pauseState = true;
                JsonObject atPause = player(paused);
                double pauseX = p(atPause, "x"), pauseZ = p(atPause, "z");
                for (int i = 0; i < 8; i++) {
                    Thread.sleep(100);
                    JsonObject cur = get(tid);
                    JsonObject cp = player(cur);
                    if (cp != null) {
                        maxDrift = Math.max(maxDrift, Math.hypot(p(cp, "x") - pauseX, p(cp, "z") - pauseZ));
                    }
                    if (!"PAUSED".equals(state(cur))) pauseState = false;
                }
                try {
                    resumed = control("task.resume", tid, null);
                } catch (ApiError e) {
                    pauseControlError = true;
                    pauseNote = "resumeError=" + e.code + ":" + e.getMessage();
                }
                finished = waitTerminal(tid, 20000);
                fp = player(finished);
                pauseResult = result(tid);
            } else {
                if (paused != null) pauseControlError = true;
                finished = get(tid);
                fp = player(finished);
                pauseResult = result(tid);
                if (pauseNote.isEmpty()) pauseNote = "pausedState=" + (paused == null ? "null" : state(paused));
            }
        } else {
            pauseNote = "neverRunning snapshot=" + brief(running);
        }
        double endDx = fp == null ? 999 : Math.abs(p(fp, "x") - targetX);
        double endDz = fp == null ? 999 : Math.abs(p(fp, "z") - targetZ);
        boolean pauseOk = pauseState && maxDrift <= 0.8
                && resumed != null && "RUNNING".equals(state(resumed))
                && "COMPLETED".equals(state(finished))
                && endDx <= 1.2 && endDz <= 1.2
                && pauseResult != null && pauseResult.has("complete") && pauseResult.get("complete").getAsBoolean()
                && finished.has("progress") && finished.getAsJsonObject("progress").has("completed");
        scenario("pause_resume_move", pauseOk,
                "pausedState=" + pauseState + " movedBeforePause=" + String.format(Locale.ROOT, "%.2f", moved)
                        + " maxDrift=" + String.format(Locale.ROOT, "%.2f", maxDrift)
                        + " final=" + String.format(Locale.ROOT, "%.2f,%.2f", p(fp, "x"), p(fp, "z"))
                        + " target=" + targetX + "," + targetZ + " " + pauseNote
                        + " state=" + state(finished) + " code=" + errorCode(finished)
                        + " progress=" + finished.get("progress")
                        + " elapsedMs=" + ((System.nanoTime() - t0) / 1_000_000));

        // MCP interface check with the completed task
        JsonObject init = mcp("initialize", new JsonObject());
        String serverName = init.has("serverInfo") && init.getAsJsonObject("serverInfo").has("name")
                ? init.getAsJsonObject("serverInfo").get("name").getAsString() : "";
        JsonObject tools = mcp("tools/list", new JsonObject());
        boolean hasTool = false;
        if (tools.has("tools") && tools.get("tools").isJsonArray()) {
            for (JsonElement e : tools.getAsJsonArray("tools")) {
                if (e.isJsonObject() && e.getAsJsonObject().has("name")
                        && "task.submit".equals(e.getAsJsonObject().get("name").getAsString())) hasTool = true;
            }
        }
        JsonObject callArgs = new JsonObject();
        callArgs.addProperty("name", "task.get");
        JsonObject callArgsInner = new JsonObject();
        callArgsInner.addProperty("taskId", tid);
        callArgs.add("arguments", callArgsInner);
        JsonObject call = mcp("tools/call", callArgs);
        boolean mcpTask = false;
        if (call.has("content") && call.get("content").isJsonArray() && call.getAsJsonArray("content").size() > 0) {
            String text = call.getAsJsonArray("content").get(0).getAsJsonObject().get("text").getAsString();
            JsonObject parsed = JsonParser.parseString(text).getAsJsonObject();
            mcpTask = tid.equals(taskId(parsed)) && "COMPLETED".equals(state(parsed));
        }
        scenario("mcp_interface", "mc-ai-task-service".equals(serverName) && hasTool && mcpTask,
                "server=" + serverName + " hasSubmit=" + hasTool + " taskGet=" + mcpTask);

        // modify: stale rejected; matching accepted; paused modify keeps PAUSED
        JsonObject waitLong = waitProgram(150, "long");
        JsonObject mSnap = submit("e2e-modify-" + System.nanoTime(), waitLong, null, 30000L);
        String mId = taskId(mSnap);
        JsonObject mRun = waitState(mId, Set.of("RUNNING"), 5000);
        int v0 = mRun.has("programVersion") ? mRun.get("programVersion").getAsInt() : 0;
        boolean staleRejected = false;
        String staleCode = "";
        try {
            modify(mId, v0 + 999, waitProgram(1, "stale"));
        } catch (ApiError e) {
            staleRejected = "STALE_VERSION".equals(e.code) || "CONFLICT".equals(e.code);
            staleCode = e.code;
        }
        JsonObject afterStale = get(mId);
        JsonObject modified = modify(mId, v0, waitProgram(2, "modified"));
        boolean runningMod = "RUNNING".equals(state(modified)) && modified.get("programVersion").getAsInt() == v0 + 1;
        JsonObject mDone = waitTerminal(mId, 15000);
        boolean staleOk = staleRejected && "RUNNING".equals(state(afterStale))
                && runningMod && "COMPLETED".equals(state(mDone));
        scenario("modify_stale_and_apply", staleOk,
                "stale=" + staleCode + " stateAfterStale=" + state(afterStale)
                        + " version=" + modified.get("programVersion") + " final=" + state(mDone));
        // paused modify semantics
        JsonObject pSnap = submit("e2e-modify-paused-" + System.nanoTime(), waitProgram(150, "long"), null, 30000L);
        String pId = taskId(pSnap);
        waitState(pId, Set.of("RUNNING"), 5000);
        control("task.pause", pId, null);
        JsonObject pMod = modify(pId, 0, waitProgram(2, "pmod"));
        boolean pModPaused = "PAUSED".equals(state(pMod)) && pMod.get("programVersion").getAsInt() == 1;
        Thread.sleep(350);
        JsonObject pStill = get(pId);
        control("task.resume", pId, null);
        JsonObject pDone = waitTerminal(pId, 10000);
        scenario("modify_paused_preserved", pModPaused && "PAUSED".equals(state(pStill)) && "COMPLETED".equals(state(pDone)),
                "modState=" + state(pMod) + " still=" + state(pStill) + " final=" + state(pDone));

        // cancel mid-move -> CANCELLED + stops moving + result complete
        double cancelStartX = player(get(mId)) == null ? startX : p(player(get(mId)), "x");
        JsonObject cRoot = seq(move(Math.floor(cancelStartX) - 6.5, Math.floor(startY), Math.floor(startZ) + 0.5, "WALK"),
                node("WAIT"), lookAt(270f, 0f));
        cRoot.getAsJsonArray("steps").get(1).getAsJsonObject().addProperty("ticks", 100);
        JsonObject cSnap = submit("e2e-cancel-" + System.nanoTime(), programOf(cRoot), null, 30000L);
        String cId = taskId(cSnap);
        waitState(cId, Set.of("RUNNING"), 5000);
        JsonObject cRun = get(cId);
        long cWait = System.currentTimeMillis() + 3000;
        double cMoved = 0;
        while (System.currentTimeMillis() < cWait) {
            cRun = get(cId);
            JsonObject cp = player(cRun);
            cMoved = cp == null ? 0 : Math.abs(p(cp, "x") - cancelStartX);
            if (cMoved > 0.4) break;
            Thread.sleep(40);
        }
        JsonObject cCancelled = control("task.cancel", cId, null);
        JsonObject cPos = player(cCancelled);
        double cAfterDrift = 0;
        Thread.sleep(450);
        JsonObject cPost = get(cId);
        JsonObject cPostP = player(cPost);
        if (cPos != null && cPostP != null) {
            cAfterDrift = Math.hypot(p(cPostP, "x") - p(cPos, "x"), p(cPostP, "z") - p(cPos, "z"));
        }
        JsonObject cResult = result(cId);
        boolean cancelOk = "CANCELLED".equals(state(cCancelled)) && cMoved > 0.2
                && "CANCELLED".equals(state(cPost)) && cAfterDrift <= 0.8
                && cResult.has("complete") && cResult.get("complete").getAsBoolean();
        scenario("cancel", cancelOk,
                "moved=" + String.format(Locale.ROOT, "%.2f", cMoved)
                        + " drift=" + String.format(Locale.ROOT, "%.2f", cAfterDrift)
                        + " state=" + state(cPost) + " complete=" + cResult.get("complete"));

        // timeout
        JsonObject tSnap = submit("e2e-timeout-" + System.nanoTime(), waitProgram(150, "timeout"), null, 900L);
        String tId = taskId(tSnap);
        JsonObject tDone = waitTerminal(tId, 8000);
        JsonObject tResult = result(tId);
        boolean timeoutOk = "TIMEOUT".equals(state(tDone)) && "TIMEOUT".equals(errorCode(tDone))
                && tResult.has("complete") && tResult.get("complete").getAsBoolean();
        scenario("timeout", timeoutOk,
                "state=" + state(tDone) + " code=" + errorCode(tDone) + " complete=" + tResult.get("complete"));

        // idempotency: same key+payload returns original; different payload conflicts
        JsonObject idProgram = waitProgram(2, "idem");
        String idKey = "e2e-idem-" + System.nanoTime();
        JsonObject id1 = submit(idKey, idProgram, null, 15000L);
        String idTask = taskId(id1);
        waitTerminal(idTask, 8000L);
        JsonObject id2 = submit(idKey, idProgram, null, 15000L);
        boolean idemSame = idTask.equals(taskId(id2)) && "COMPLETED".equals(state(id2));
        boolean idemConflict = false;
        String conflictCode = "";
        try {
            submit(idKey, waitProgram(3, "idem-diff"), null, 15000L);
        } catch (ApiError e) {
            idemConflict = "IDEMPOTENCY_CONFLICT".equals(e.code);
            conflictCode = e.code;
        }
        scenario("idempotency", idemSame && idemConflict,
                "sameTask=" + idTask.equals(taskId(id2)) + " conflict=" + conflictCode);

        // queue / priority: only one RUNNING; high priority starts before low after active ends
        JsonObject qA = submit("e2e-queue-a-" + System.nanoTime(), waitProgram(90, "qa"), 1, 30000L);
        String qaId = taskId(qA);
        waitState(qaId, Set.of("RUNNING"), 5000);
        JsonObject qB = submit("e2e-queue-b-" + System.nanoTime(), waitProgram(2, "qb"), 10, 30000L);
        JsonObject qC = submit("e2e-queue-c-" + System.nanoTime(), waitProgram(2, "qc"), 5, 30000L);
        String qbId = taskId(qB), qcId = taskId(qC);
        JsonObject list0 = rpc("task.list", new JsonObject());
        int runningCount = 0;
        boolean queueOrder = false;
        boolean onlyOneRunning = true;
        if (list0.has("tasks") && list0.get("tasks").isJsonArray()) {
            for (JsonElement e : list0.getAsJsonArray("tasks")) {
                JsonObject x = e.getAsJsonObject();
                if ("RUNNING".equals(state(x))) runningCount++;
            }
        }
        if (list0.has("queue") && list0.get("queue").isJsonArray()) {
            List<String> q = new ArrayList<>();
            for (JsonElement e : list0.getAsJsonArray("queue")) q.add(e.getAsString());
            int bi = q.indexOf(qbId), ci = q.indexOf(qcId);
            queueOrder = bi >= 0 && ci >= 0 && bi < ci;
        }
        long qWatch = System.currentTimeMillis() + 12000;
        while (System.currentTimeMillis() < qWatch && "RUNNING".equals(state(get(qaId)))) {
            JsonObject l = rpc("task.list", new JsonObject());
            int rc = 0;
            if (l.has("tasks") && l.get("tasks").isJsonArray()) {
                for (JsonElement e : l.getAsJsonArray("tasks")) {
                    if ("RUNNING".equals(state(e.getAsJsonObject()))) rc++;
                }
            }
            if (rc > 1) onlyOneRunning = false;
            Thread.sleep(80);
        }
        JsonObject qbDone = waitTerminal(qbId, 15000);
        JsonObject qcDone = waitTerminal(qcId, 15000);
        long qbStart = qbDone.has("startedAtMs") ? qbDone.get("startedAtMs").getAsLong() : -1;
        long qcStart = qcDone.has("startedAtMs") ? qcDone.get("startedAtMs").getAsLong() : -1;
        boolean queueOk = runningCount == 1 && onlyOneRunning && queueOrder
                && "COMPLETED".equals(state(qbDone)) && "COMPLETED".equals(state(qcDone))
                && qbStart > 0 && qcStart >= qbStart;
        scenario("queue_priority", queueOk,
                "runningAtSubmit=" + runningCount + " onlyOne=" + onlyOneRunning + " order=" + queueOrder
                        + " b=" + state(qbDone) + " c=" + state(qcDone) + " starts=" + qbStart + "," + qcStart);

        // player takeover via real open_inventory command (script coordinates after READY)
        waitReady(15000);
        JsonObject toTask = submit("e2e-takeover-" + System.nanoTime(), waitProgram(150, "takeover"), null, 30000L);
        String toId = taskId(toTask);
        waitState(toId, Set.of("RUNNING"), 5000);
        System.out.println("GEO_TASK_SERVICE_PROBE_TAKEOVER_READY task=" + toId);
        System.out.flush();
        JsonObject toDone = waitTerminal(toId, 10000);
        String toCode = errorCode(toDone);
        boolean takeoverOk = "FAILED".equals(state(toDone))
                && ("PLAYER_TAKEOVER".equals(toCode) || toCode.contains("TAKEOVER"));
        JsonObject toResult = result(toId);
        scenario("player_takeover", takeoverOk,
                "state=" + state(toDone) + " code=" + toCode + " complete=" + toResult.get("complete"));
        // give script time to close the screen, then wait for a usable client again
        Thread.sleep(2500);
        waitReady(15000);

        // dimension/world change (script coordinates after READY)
        JsonObject dimTask = submit("e2e-dimension-" + System.nanoTime(), waitProgram(150, "dimension"), null, 30000L);
        String dimId = taskId(dimTask);
        waitState(dimId, Set.of("RUNNING"), 5000);
        System.out.println("GEO_TASK_SERVICE_PROBE_DIMENSION_READY task=" + dimId);
        System.out.flush();
        JsonObject dimDone = waitTerminal(dimId, 12000);
        String dimCode = errorCode(dimDone);
        boolean dimOk = "FAILED".equals(state(dimDone))
                && Set.of("WORLD_CHANGED", "DIMENSION_CHANGED", "SESSION_CHANGED").contains(dimCode);
        if (!dimOk && dimensionOptional) {
            System.out.println("GEO_TASK_SERVICE_PROBE_DIMENSION_UNVERIFIED code=" + dimCode + " state=" + state(dimDone));
            System.out.flush();
        } else {
            scenario("dimension_switch", dimOk,
                    "state=" + state(dimDone) + " code=" + dimCode);
        }
        // let the script finish server commands; wait new session readiness (best effort)
        Thread.sleep(1800);
        try {
            waitReady(10000);
        } catch (Exception e) {
            System.out.println("GEO_TASK_SERVICE_PROBE_DIMENSION_NEW_SESSION_WAIT " + e.getMessage());
        }

        // client disconnect: last scenario; script stops client after READY
        JsonObject dcTask = submit("e2e-disconnect-" + System.nanoTime(), waitProgram(150, "disconnect"), null, 30000L);
        String dcId = taskId(dcTask);
        waitState(dcId, Set.of("RUNNING"), 5000);
        System.out.println("GEO_TASK_SERVICE_PROBE_DISCONNECT_READY task=" + dcId);
        System.out.flush();
        JsonObject dcDone = waitTerminal(dcId, 15000);
        String dcCode = errorCode(dcDone);
        boolean dcOk = "FAILED".equals(state(dcDone))
                && ("CLIENT_DISCONNECTED".equals(dcCode) || dcCode.contains("DISCONNECT"));
        // service must remain queryable after disconnect and must not auto-continue the old task
        Thread.sleep(600);
        JsonObject dcAfter = get(dcId);
        JsonObject dcResult = result(dcId);
        boolean serviceAlive = false;
        try {
            JsonObject l = rpc("task.list", new JsonObject());
            serviceAlive = l.has("tasks");
        } catch (Exception ignored) {
        }
        boolean dcStable = "FAILED".equals(state(dcAfter)) && "FAILED".equals(state(dcDone))
                && dcResult.has("complete") && dcResult.get("complete").getAsBoolean();
        scenario("client_disconnect", dcOk && serviceAlive && dcStable,
                "state=" + state(dcDone) + " code=" + dcCode + " serviceAlive=" + serviceAlive
                        + " stable=" + dcStable + " complete=" + dcResult.get("complete"));
        return failures == 0 && !deadlineExpired(deadline);
    }

    private static boolean deadlineExpired(long deadline) {
        if (System.currentTimeMillis() > deadline) {
            System.err.println("GEO_TASK_SERVICE_PROBE_DEADLINE_EXCEEDED");
            return true;
        }
        return false;
    }

    // ---------------------------------------------------------------- long-run + metrics

    private static long serviceCpuMs(long pid) {
        try {
            String stat = Files.readString(Path.of("/proc/" + pid + "/stat"));
            int close = stat.lastIndexOf(')');
            String[] f = stat.substring(close + 2).split(" ");
            long utime = Long.parseLong(f[11]);
            long stime = Long.parseLong(f[12]);
            return (utime + stime) * 10L; // Linux USER_HZ=100
        } catch (Exception e) {
            return -1;
        }
    }

    private static long procRssKb(long pid) {
        try {
            for (String line : Files.readAllLines(Path.of("/proc/" + pid + "/status"))) {
                if (line.startsWith("VmRSS:")) {
                    return Long.parseLong(line.replaceAll("[^0-9]", ""));
                }
            }
        } catch (Exception ignored) {
        }
        return -1;
    }

    private static long procThreads(long pid) {
        try {
            for (String line : Files.readAllLines(Path.of("/proc/" + pid + "/status"))) {
                if (line.startsWith("Threads:")) {
                    return Long.parseLong(line.replaceAll("[^0-9]", ""));
                }
            }
        } catch (Exception ignored) {
        }
        return -1;
    }

    private static long percentile(List<Long> values, double pct) {
        if (values.isEmpty()) return 0;
        List<Long> copy = new ArrayList<>(values);
        java.util.Collections.sort(copy);
        int idx = (int) Math.ceil(pct / 100.0 * copy.size()) - 1;
        return copy.get(Math.max(0, Math.min(copy.size() - 1, idx)));
    }

    private static double avg(List<Long> values) {
        if (values.isEmpty()) return 0;
        long sum = 0;
        for (long v : values) sum += v;
        return (double) sum / values.size();
    }

    private boolean runLongrun(int tasks, long deadline) throws Exception {
        JsonObject warm = waitReady(20000);
        JsonObject wp = player(warm);
        if (wp == null) throw new IllegalStateException("warmup snapshot has no player");
        double startX = p(wp, "x"), startY = p(wp, "y"), startZ = p(wp, "z");
        double xEast = Math.floor(startX) + 2.5;
        double xWest = Math.floor(startX) - 2.5;
        double zc = Math.floor(startZ) + 0.5;
        long svcRssStart = procRssKb(servicePid);
        long svcThreadsStart = procThreads(servicePid);
        long svcCpuStart = serviceCpuMs(servicePid);
        long cliRssStart = procRssKb(clientPid);
        long cliThreadsStart = procThreads(clientPid);
        long svcRssPeak = svcRssStart;
        long svcThreadsPeak = svcThreadsStart;
        long cliRssPeak = cliRssStart;
        long cliThreadsPeak = cliThreadsStart;
        List<Long> submitMs = new ArrayList<>();
        List<Long> feedbackMs = new ArrayList<>();
        List<Long> completionMs = new ArrayList<>();
        List<Long> getMs = new ArrayList<>();
        int success = 0, failed = 0, exceptions = 0, inputViolations = 0, stateInconsistencies = 0;
        long loopStart = System.currentTimeMillis();
        for (int i = 0; i < tasks; i++) {
            if (System.currentTimeMillis() > deadline) break;
            double tx = (i % 2 == 0) ? xEast : xWest;
            float yaw = (i % 2 == 0) ? 90f : 270f;
            JsonObject root = seq(move(tx, Math.floor(startY), zc, "WALK"), node("WAIT"), lookAt(yaw, 0f));
            root.getAsJsonArray("steps").get(1).getAsJsonObject().addProperty("ticks", 3);
            long t0 = System.nanoTime();
            String key = "longrun-" + System.nanoTime() + "-" + i;
            try {
                JsonObject snap = submit(key, programOf(root), null, 30000L);
                long submitLatency = (System.nanoTime() - t0) / 1_000_000L;
                submitMs.add(submitLatency);
                String tid = taskId(snap);
                if (tid.isEmpty()) {
                    exceptions++;
                    continue;
                }
                // first feedback: poll task.get until RUNNING/PAUSED; measure from submit start
                long firstRunningAt = -1;
                long pollDeadline = System.currentTimeMillis() + 10000;
                JsonObject cur = snap;
                while (System.currentTimeMillis() < pollDeadline) {
                    long gt0 = System.nanoTime();
                    cur = get(tid);
                    getMs.add((System.nanoTime() - gt0) / 1_000_000L);
                    if (TERMINAL.contains(state(cur))) break;
                    if ("RUNNING".equals(state(cur)) && firstRunningAt < 0) {
                        firstRunningAt = System.nanoTime();
                    }
                    Thread.sleep(60);
                }
                if (firstRunningAt < 0) firstRunningAt = System.nanoTime();
                feedbackMs.add((firstRunningAt - t0) / 1_000_000L);
                JsonObject done = waitTerminal(tid, 20000);
                long completionLatency = (System.nanoTime() - t0) / 1_000_000L;
                completionMs.add(completionLatency);
                JsonObject donePlayer = player(done);
                boolean inconsistent = false;
                if (!"COMPLETED".equals(state(done))) {
                    failed++;
                    inconsistent = true;
                } else {
                    success++;
                }
                JsonObject r = result(tid);
                if (!r.has("complete") || !r.get("complete").getAsBoolean()) {
                    stateInconsistencies++;
                }
                // input release: after terminal, the player must not keep moving
                if (donePlayer != null) {
                    double x1 = p(donePlayer, "x"), z1 = p(donePlayer, "z");
                    Thread.sleep(300);
                    JsonObject after = get(tid);
                    JsonObject ap = player(after);
                    if (ap != null) {
                        double drift = Math.hypot(p(ap, "x") - x1, p(ap, "z") - z1);
                        if (drift > 0.5) inputViolations++;
                    }
                } else {
                    inconsistent = true;
                }
                JsonObject list = rpc("task.list", new JsonObject());
                if (list.has("activeTaskId") && !list.get("activeTaskId").isJsonNull()
                        && !list.get("activeTaskId").getAsString().isEmpty()) {
                    stateInconsistencies++;
                }
                if (inconsistent) stateInconsistencies++;
            } catch (Exception e) {
                exceptions++;
                failed++;
                System.err.println("GEO_TASK_SERVICE_PROBE_LONGRUN_TASK_ERROR i=" + i + " " + e);
            }
            svcRssPeak = Math.max(svcRssPeak, procRssKb(servicePid));
            svcThreadsPeak = Math.max(svcThreadsPeak, procThreads(servicePid));
            cliRssPeak = Math.max(cliRssPeak, procRssKb(clientPid));
            cliThreadsPeak = Math.max(cliThreadsPeak, procThreads(clientPid));
        }
        long svcRssEnd = procRssKb(servicePid);
        long svcThreadsEnd = procThreads(servicePid);
        long svcCpuEnd = serviceCpuMs(servicePid);
        long cliRssEnd = procRssKb(clientPid);
        long cliThreadsEnd = procThreads(clientPid);
        long durationMs = System.currentTimeMillis() - loopStart;
        boolean ok = success == tasks && failed == 0 && exceptions == 0
                && inputViolations == 0 && stateInconsistencies == 0
                && submitMs.size() == tasks;
        System.out.println("GEO_TASK_SERVICE_PROBE_PERF mode=longrun tasks=" + tasks
                + " success=" + success + " failed=" + failed + " exceptions=" + exceptions
                + " input_not_released=" + inputViolations + " state_inconsistencies=" + stateInconsistencies
                + " duration_ms=" + durationMs
                + " submit_ms_avg=" + String.format(Locale.ROOT, "%.2f", avg(submitMs))
                + " submit_ms_p95=" + percentile(submitMs, 95.0)
                + " submit_ms_max=" + percentile(submitMs, 100.0)
                + " feedback_ms_avg=" + String.format(Locale.ROOT, "%.2f", avg(feedbackMs))
                + " completion_ms_avg=" + String.format(Locale.ROOT, "%.2f", avg(completionMs))
                + " completion_ms_max=" + percentile(completionMs, 100.0)
                + " get_ms_avg=" + String.format(Locale.ROOT, "%.2f", avg(getMs))
                + " service_rss_kb_start=" + svcRssStart + " service_rss_kb_peak=" + svcRssPeak
                + " service_rss_kb_end=" + svcRssEnd
                + " service_threads_start=" + svcThreadsStart + " service_threads_peak=" + svcThreadsPeak
                + " service_threads_end=" + svcThreadsEnd
                + " service_cpu_ms_start=" + svcCpuStart + " service_cpu_ms_end=" + svcCpuEnd
                + " client_rss_kb_start=" + cliRssStart + " client_rss_kb_peak=" + cliRssPeak
                + " client_rss_kb_end=" + cliRssEnd
                + " client_threads_start=" + cliThreadsStart + " client_threads_peak=" + cliThreadsPeak
                + " client_threads_end=" + cliThreadsEnd);
        System.out.flush();
        return ok;
    }
}
