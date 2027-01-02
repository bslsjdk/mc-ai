package io.mcai.task;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;

import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.ExecutionException;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.TimeoutException;
import java.util.concurrent.atomic.AtomicLong;
import java.util.function.Consumer;

/**
 * Real-game observation facade for the resident task service.
 *
 * <p>Requests are sent on the single service main loop through the supplied outbox consumer; this
 * class never reads the bridge or writes the socket. Responses are correlated by requestId and
 * rejected as stale when the client/session/world/dimension changed while the request was pending.
 * HTTP worker threads wait on bounded futures; no per-observation thread is created.
 */
public final class ObservationBroker {
    public static final int MAX_PENDING = 32;
    public static final int MAX_BLOCKS_VOLUME = 7497; // 21 x 17 x 21 = 7497 <= agent BlockSampler MAX_VOLUME 8192
    public static final int MAX_ENTITY_RADIUS = 32;
    public static final long DEFAULT_TIMEOUT_MS = 3000L;
    public static final long MAX_TIMEOUT_MS = 9000L;

    public record Session(String clientId, String sessionId, String worldToken, String dimension,
                          boolean connected) {
        public static final Session EMPTY = new Session("", "", "", "", false);

        public boolean ready() {
            return connected && clientId != null && !clientId.isBlank()
                    && sessionId != null && !sessionId.isBlank()
                    && worldToken != null && !worldToken.isBlank()
                    && dimension != null && !dimension.isBlank();
        }
    }

    private static final class Pending {
        final String requestId;
        final String kind;
        final String clientId;
        final String sessionId;
        final String worldToken;
        final String dimension;
        final long startedAtMs;
        final long deadlineMs;
        final CompletableFuture<JsonObject> future = new CompletableFuture<>();

        Pending(String requestId, String kind, String clientId, String sessionId, String worldToken,
                String dimension, long startedAtMs, long deadlineMs) {
            this.requestId = requestId;
            this.kind = kind;
            this.clientId = clientId;
            this.sessionId = sessionId;
            this.worldToken = worldToken;
            this.dimension = dimension;
            this.startedAtMs = startedAtMs;
            this.deadlineMs = deadlineMs;
        }
    }

    private final Consumer<JsonObject> sender;
    private final AtomicLong sequence = new AtomicLong();
    private final Map<String, Pending> pending = new LinkedHashMap<>();
    private final Map<Integer, String> blockIds = new LinkedHashMap<>();
    private volatile Session session = Session.EMPTY;
    private volatile JsonObject latestPlayer;
    private volatile long latestPlayerAtMs = -1L;
    private volatile long latestPlayerTick = -1L;
    private long completed;
    private long failed;
    private long timedOut;
    private long stale;
    private long ignored;
    private long rejected;
    private int maxPendingSeen;

    public ObservationBroker(Consumer<JsonObject> sender) {
        this.sender = sender;
    }

    public void updateSession(String clientId, String sessionId, String worldToken, String dimension,
                              boolean connected, long nowMs) {
        List<Pending> invalidated = new ArrayList<>();
        synchronized (pending) {
            Session next = new Session(clientId == null ? "" : clientId,
                    sessionId == null ? "" : sessionId,
                    worldToken == null ? "" : worldToken,
                    dimension == null ? "" : dimension, connected);
            Session previous = this.session;
            if (previous != null && previous.ready()
                    && !(previous.clientId().equals(next.clientId())
                    && previous.sessionId().equals(next.sessionId())
                    && previous.worldToken().equals(next.worldToken())
                    && previous.dimension().equals(next.dimension()))) {
                for (Pending p : pending.values()) invalidated.add(p);
                pending.clear();
                blockIds.clear();
            }
            this.session = next;
        }
        for (Pending p : invalidated) {
            stale++;
            p.future.completeExceptionally(new TaskException(TaskErrorCode.STALE_OBSERVATION,
                    "world/session changed while observation was pending",
                    "requestId=" + p.requestId + " worldToken=" + p.worldToken
                            + "->" + sessionInfo().worldToken()));
        }
    }

    public void onDisconnected(long nowMs) {
        Session current = session;
        Session disconnected = new Session(current.clientId(), current.sessionId(),
                current.worldToken(), current.dimension(), false);
        List<Pending> pendingCopy;
        synchronized (pending) {
            session = disconnected;
            pendingCopy = new ArrayList<>(pending.values());
            pending.clear();
            blockIds.clear();
        }
        for (Pending p : pendingCopy) {
            failed++;
            p.future.completeExceptionally(new TaskException(TaskErrorCode.CLIENT_DISCONNECTED,
                    "client disconnected while observation was pending", p.requestId));
        }
    }

    public void expire(long nowMs) {
        List<Pending> expired = new ArrayList<>();
        synchronized (pending) {
            var it = pending.entrySet().iterator();
            while (it.hasNext()) {
                Pending p = it.next().getValue();
                if (nowMs >= p.deadlineMs) {
                    it.remove();
                    expired.add(p);
                }
            }
        }
        for (Pending p : expired) {
            timedOut++;
            p.future.completeExceptionally(new TaskException(TaskErrorCode.OBSERVATION_TIMEOUT,
                    "observation timed out", p.requestId));
        }
    }

    /** Main-loop hook: captures the latest player state and resolves matching snapshots. */
    public void onMessage(JsonObject msg, long nowMs) {
        String type = msg.has("type") && msg.get("type").isJsonPrimitive()
                ? msg.get("type").getAsString() : "";
        if ("shape_entry".equals(type) && msg.has("stateId") && msg.has("blockId")) {
            synchronized (blockIds) {
                blockIds.put(msg.get("stateId").getAsInt(), msg.get("blockId").getAsString());
                while (blockIds.size() > 4096) {
                    blockIds.remove(blockIds.keySet().iterator().next());
                }
            }
            return;
        }
        if ("player_state".equals(type)) {
            latestPlayer = msg.deepCopy();
            latestPlayerAtMs = nowMs;
            if (msg.has("tick") && msg.get("tick").isJsonPrimitive()
                    && msg.get("tick").getAsJsonPrimitive().isNumber()) {
                latestPlayerTick = msg.get("tick").getAsLong();
            }
            return;
        }
        String requestId = msg.has("requestId") && msg.get("requestId").isJsonPrimitive()
                ? msg.get("requestId").getAsString() : "";
        if (requestId.isEmpty() || !requestId.startsWith("obs-api-")) return;
        Pending p;
        synchronized (pending) {
            p = pending.get(requestId);
            if (p == null) {
                ignored++;
                return;
            }
            if ("inventory_snapshot".equals(type) && "inventory".equals(p.kind)
                    || "blocks_snapshot".equals(type) && "blocks".equals(p.kind)
                    || "entities_snapshot".equals(type) && "entities".equals(p.kind)
                    || "container_snapshot".equals(type) && "container".equals(p.kind)) {
                pending.remove(requestId);
                completeSnapshot(p, msg, nowMs);
                return;
            }
            if (type.endsWith("_error")) {
                pending.remove(requestId);
                failed++;
                p.future.completeExceptionally(new TaskException(TaskErrorCode.OBSERVATION_FAILED,
                        "bridge returned observation error", requestId + " " + msg));
                return;
            }
        }
    }

    private void completeSnapshot(Pending p, JsonObject msg, long nowMs) {
        Session current = session;
        if (!current.connected()
                || !equal(current.clientId(), p.clientId) || !equal(current.sessionId(), p.sessionId)
                || !equal(current.worldToken(), p.worldToken) || !equal(current.dimension(), p.dimension)) {
            stale++;
            p.future.completeExceptionally(new TaskException(TaskErrorCode.STALE_OBSERVATION,
                    "world/session changed before observation response", p.requestId));
            return;
        }
        JsonObject result = msg.deepCopy();
        if ("blocks".equals(p.kind)) {
            JsonObject names = new JsonObject();
            Map<Integer, String> snapshotMap;
            synchronized (blockIds) {
                snapshotMap = new LinkedHashMap<>(blockIds);
                for (Map.Entry<Integer, String> e : snapshotMap.entrySet()) {
                    names.addProperty(String.valueOf(e.getKey()), e.getValue());
                }
            }
            result.add("blockIds", names);
            if (result.has("minX") && result.has("minY") && result.has("minZ")
                    && result.has("sizeX") && result.has("sizeY") && result.has("sizeZ") && result.has("states")) {
                int minX = result.get("minX").getAsInt(), minY = result.get("minY").getAsInt(), minZ = result.get("minZ").getAsInt();
                int sx = result.get("sizeX").getAsInt(), sy = result.get("sizeY").getAsInt(), sz = result.get("sizeZ").getAsInt();
                JsonArray states = result.getAsJsonArray("states");
                JsonArray blocks = new JsonArray();
                int idx = 0;
                for (int y = minY; y < minY + sy; y++) {
                    for (int z = minZ; z < minZ + sz; z++) {
                        for (int x = minX; x < minX + sx; x++) {
                            int sid = idx < states.size() ? states.get(idx).getAsInt() : 0;
                            idx++;
                            String id = sid <= 0 ? "minecraft:air" : snapshotMap.getOrDefault(sid, "unknown#" + sid);
                            JsonObject b = new JsonObject();
                            b.addProperty("x", x); b.addProperty("y", y); b.addProperty("z", z); b.addProperty("blockId", id);
                            blocks.add(b);
                        }
                    }
                }
                result.add("blocks", blocks);
            }
        }
        result.addProperty("observedAtMs", nowMs);
        result.addProperty("clientId", p.clientId);
        result.addProperty("sessionId", p.sessionId);
        result.addProperty("worldToken", p.worldToken);
        result.addProperty("dimension", p.dimension);
        result.addProperty("fresh", true);
        completed++;
        p.future.complete(result);
    }

    public JsonObject stateGet(long nowMs) {
        JsonObject player = latestPlayer;
        if (player == null) {
            throw new TaskException(TaskErrorCode.NOT_READY, "no player_state observed yet");
        }
        Session s = session;
        JsonObject out = new JsonObject();
        out.addProperty("type", "state");
        out.addProperty("clientId", s.clientId());
        out.addProperty("sessionId", s.sessionId());
        out.addProperty("worldToken", s.worldToken());
        out.addProperty("dimension", s.dimension());
        out.addProperty("connected", s.connected());
        out.addProperty("observedAtMs", latestPlayerAtMs);
        out.addProperty("ageMs", latestPlayerAtMs < 0 ? -1 : Math.max(0L, nowMs - latestPlayerAtMs));
        out.addProperty("fresh", s.connected() && latestPlayerAtMs >= 0 && nowMs - latestPlayerAtMs <= 1000L);
        out.addProperty("tick", latestPlayerTick);
        out.add("player", player.deepCopy());
        return out;
    }

    public JsonObject inventoryGet(JsonObject params) {
        long waitMs = timeoutMs(params);
        return request("inventory", "inventory", new JsonObject(), waitMs);
    }

    public JsonObject entitiesGet(JsonObject params) {
        int radius = params != null && params.has("radius") ? params.get("radius").getAsInt() : 8;
        if (radius < 1 || radius > MAX_ENTITY_RADIUS) {
            throw new TaskException(TaskErrorCode.INVALID_ARGUMENT,
                    "radius out of range 1.." + MAX_ENTITY_RADIUS, "radius=" + radius);
        }
        JsonObject req = new JsonObject();
        req.addProperty("type", "request_entities");
        req.addProperty("radius", radius);
        long waitMs = timeoutMs(params);
        return request("entities", "entities", req, waitMs);
    }

    /** mc-ai capability query: GeoPath3D capability matrix + mc-ai action/observation/protocol surface. */
    public JsonObject capabilitiesGet() {
        JsonObject out = new JsonObject();
        out.addProperty("protocolVersion", "1.0");
        out.addProperty("geopath3dVersion", "0.6.0");
        out.addProperty("mcaiVersion", "0.1.0");
        io.geopath3d.api.CapabilityMatrix matrix = new io.geopath3d.api.GeoPath3D().capabilityMatrix();
        JsonObject geo = new JsonObject();
        JsonArray entries = new JsonArray();
        JsonArray supported = new JsonArray();
        JsonArray unverified = new JsonArray();
        JsonArray unsupported = new JsonArray();
        for (io.geopath3d.api.CapabilityEntry e : matrix.entries()) {
            JsonObject je = new JsonObject();
            je.addProperty("id", e.id());
            je.addProperty("status", e.status().name());
            je.addProperty("reason", e.reason() == null ? "" : e.reason());
            entries.add(je);
            switch (e.status()) {
                case SUPPORTED -> supported.add(e.id());
                case UNVERIFIED -> unverified.add(e.id());
                case UNSUPPORTED -> unsupported.add(e.id());
            }
        }
        geo.add("entries", entries);
        geo.add("supported", supported);
        geo.add("unverified", unverified);
        geo.add("unsupported", unsupported);
        JsonObject requestModes = new JsonObject();
        for (io.geopath3d.api.MovementMode m : new io.geopath3d.api.MovementMode[]{
                io.geopath3d.api.MovementMode.WALK, io.geopath3d.api.MovementMode.SPRINT,
                io.geopath3d.api.MovementMode.SNEAK, io.geopath3d.api.MovementMode.SWIM,
                io.geopath3d.api.MovementMode.CLIMB}) {
            requestModes.addProperty(m.name(), matrix.requestModeSupported(m));
        }
        geo.add("requestModeSupported", requestModes);
        out.add("geopath3d", geo);
        JsonObject mcai = new JsonObject();
        JsonArray actions = new JsonArray();
        for (String a : List.of("select_slot", "break_block", "place_block", "use_item", "interact_entity",
                "drop_item", "open_inventory", "close_screen", "click_slot", "move_item", "equip_item",
                "attack_entity", "use_block")) actions.add(a);
        mcai.add("actions", actions);
        JsonArray obs = new JsonArray();
        for (String o : List.of("state.get", "inventory.get", "entities.get", "blocks.get", "container.get")) obs.add(o);
        mcai.add("observationTools", obs);
        mcai.addProperty("taskTools", 8);
        mcai.addProperty("testCommands", "rpc-only --allow-test-commands");
        out.add("mcai", mcai);
        return out;
    }

    public JsonObject containerGet(JsonObject params) {
        JsonObject req = new JsonObject();
        if (params != null) {
            if (params.has("x")) req.addProperty("x", intReq(params, "x"));
            if (params.has("y")) req.addProperty("y", intReq(params, "y"));
            if (params.has("z")) req.addProperty("z", intReq(params, "z"));
        }
        long waitMs = timeoutMs(params);
        return request("container", "container", req, waitMs);
    }

    public JsonObject blocksGet(JsonObject params) {
        if (params == null) throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "block bounds required");
        int minX = intReq(params, "minX");
        int minY = intReq(params, "minY");
        int minZ = intReq(params, "minZ");
        int maxX = intReq(params, "maxX");
        int maxY = intReq(params, "maxY");
        int maxZ = intReq(params, "maxZ");
        int sx = maxX - minX + 1;
        int sy = maxY - minY + 1;
        int sz = maxZ - minZ + 1;
        if (sx <= 0 || sy <= 0 || sz <= 0) {
            throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, "block bounds are empty or reversed");
        }
        long volume = (long) sx * sy * sz;
        if (volume > MAX_BLOCKS_VOLUME) {
            throw new TaskException(TaskErrorCode.INVALID_ARGUMENT,
                    "block observation volume exceeds limit", "volume=" + volume + " max=" + MAX_BLOCKS_VOLUME);
        }
        JsonObject player = latestPlayer;
        if (player == null || !session.connected()) {
            throw new TaskException(session.connected() ? TaskErrorCode.NOT_READY : TaskErrorCode.CLIENT_DISCONNECTED,
                    "no live player for block observation");
        }
        double px = player.has("x") ? player.get("x").getAsDouble() : 0;
        double py = player.has("y") ? player.get("y").getAsDouble() : 0;
        double pz = player.has("z") ? player.get("z").getAsDouble() : 0;
        int fx = (int) Math.floor(px), fy = (int) Math.floor(py), fz = (int) Math.floor(pz);
        if (minX < fx - 10 || maxX > fx + 10 || minY < fy - 8 || maxY > fy + 8
                || minZ < fz - 10 || maxZ > fz + 10) {
            throw new TaskException(TaskErrorCode.INVALID_ARGUMENT,
                    "block observation outside tracked player window",
                    "player=" + fx + "," + fy + "," + fz + " window=+-10,+-8,+-10");
        }
        JsonObject req = new JsonObject();
        req.addProperty("type", "request_blocks");
        req.addProperty("minX", minX);
        req.addProperty("minY", minY);
        req.addProperty("minZ", minZ);
        req.addProperty("maxX", maxX);
        req.addProperty("maxY", maxY);
        req.addProperty("maxZ", maxZ);
        long waitMs = timeoutMs(params);
        return request("blocks", "blocks", req, waitMs);
    }

    private JsonObject request(String kind, String responseKind, JsonObject request, long waitMs) {
        Session s = session;
        if (!s.connected()) {
            rejected++;
            throw new TaskException(TaskErrorCode.CLIENT_DISCONNECTED, "client is not connected");
        }
        if (!s.ready()) {
            rejected++;
            throw new TaskException(TaskErrorCode.NOT_READY, "session/world identity not ready");
        }
        long now = System.currentTimeMillis();
        String requestId = "obs-api-" + sequence.incrementAndGet();
        request.addProperty("type", "request_" + kind);
        request.addProperty("requestId", requestId);
        Pending p = new Pending(requestId, responseKind, s.clientId(), s.sessionId(),
                s.worldToken(), s.dimension(), now, now + waitMs);
        synchronized (pending) {
            if (pending.size() >= MAX_PENDING) {
                rejected++;
                throw new TaskException(TaskErrorCode.OBSERVATION_LIMIT,
                        "too many pending observations", "max=" + MAX_PENDING);
            }
            pending.put(requestId, p);
            maxPendingSeen = Math.max(maxPendingSeen, pending.size());
        }
        try {
            sender.accept(request);
        } catch (RuntimeException e) {
            synchronized (pending) {
                pending.remove(requestId);
            }
            rejected++;
            throw new TaskException(TaskErrorCode.OBSERVATION_FAILED,
                    "failed to queue observation request", String.valueOf(e));
        }
        try {
            return p.future.get(waitMs, TimeUnit.MILLISECONDS);
        } catch (TimeoutException e) {
            boolean removed;
            synchronized (pending) {
                removed = pending.remove(requestId) != null;
            }
            timedOut++;
            throw new TaskException(TaskErrorCode.OBSERVATION_TIMEOUT,
                    "observation timed out", "requestId=" + requestId + (removed ? "" : " (late response discarded)"));
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
            synchronized (pending) {
                pending.remove(requestId);
            }
            throw new TaskException(TaskErrorCode.INTERNAL_ERROR, "observation interrupted", requestId);
        } catch (ExecutionException e) {
            Throwable cause = e.getCause();
            if (cause instanceof TaskException te) throw te;
            throw new TaskException(TaskErrorCode.OBSERVATION_FAILED,
                    "observation failed", String.valueOf(cause));
        }
    }

    public JsonObject metrics() {
        JsonObject o = new JsonObject();
        synchronized (pending) {
            o.addProperty("observationsPending", pending.size());
        }
        o.addProperty("observationsCompleted", completed);
        o.addProperty("observationsFailed", failed);
        o.addProperty("observationsTimedOut", timedOut);
        o.addProperty("observationsStale", stale);
        o.addProperty("observationsIgnored", ignored);
        o.addProperty("observationsRejected", rejected);
        o.addProperty("observationsMaxPending", maxPendingSeen);
        o.addProperty("observationConnected", session.connected());
        synchronized (blockIds) {
            o.addProperty("observationBlockIdCache", blockIds.size());
        }
        return o;
    }

    private Session sessionInfo() {
        return session;
    }

    private static boolean equal(String a, String b) {
        return a == null ? b == null : a.equals(b);
    }

    private static long timeoutMs(JsonObject params) {
        if (params == null || !params.has("timeoutMs")) return DEFAULT_TIMEOUT_MS;
        long t = params.get("timeoutMs").getAsLong();
        if (t < 50 || t > MAX_TIMEOUT_MS) {
            throw new TaskException(TaskErrorCode.INVALID_ARGUMENT,
                    "observation timeoutMs out of range 50.." + MAX_TIMEOUT_MS, "timeoutMs=" + t);
        }
        return t;
    }

    private static int intReq(JsonObject params, String key) {
        if (!params.has(key) || !params.get(key).isJsonPrimitive()
                || !params.get(key).getAsJsonPrimitive().isNumber()) {
            throw new TaskException(TaskErrorCode.INVALID_ARGUMENT, key + " integer required");
        }
        return params.get(key).getAsInt();
    }
}
