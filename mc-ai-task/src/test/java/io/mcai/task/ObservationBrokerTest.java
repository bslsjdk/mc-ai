package io.mcai.task;

import com.google.gson.JsonArray;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import org.junit.jupiter.api.AfterEach;
import org.junit.jupiter.api.Test;

import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.ExecutionException;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicInteger;

import static org.junit.jupiter.api.Assertions.*;

class ObservationBrokerTest {
    private final List<JsonObject> sent = new ArrayList<>();
    private final ObservationBroker broker = new ObservationBroker(sent::add);
    private final ExecutorService pool = Executors.newCachedThreadPool();

    @AfterEach
    void tearDown() { pool.shutdownNow(); }

    private static JsonObject js(String s) { return JsonParser.parseString(s).getAsJsonObject(); }
    private void ready(String session) {
        broker.updateSession("c1", session, "w1", "minecraft:overworld", true, 1000);
        JsonObject p = new JsonObject();
        p.addProperty("type", "player_state"); p.addProperty("x", 10.5); p.addProperty("y", -60.0); p.addProperty("z", 20.5); p.addProperty("tick", 5);
        p.addProperty("health", 17.5f); p.addProperty("foodLevel", 14); p.addProperty("timeOfDay", 6000L);
        p.addProperty("rainLevel", 0.0f); p.addProperty("thunderLevel", 0.0f); p.addProperty("difficulty", "normal");
        broker.onMessage(p, 1000);
    }
    private JsonObject last(String type) {
        for (int i = sent.size() - 1; i >= 0; i--) if (type.equals(sent.get(i).get("type").getAsString())) return sent.get(i);
        return null;
    }
    private JsonObject inv(String requestId) {
        JsonObject o = new JsonObject();
        o.addProperty("type", "inventory_snapshot"); o.addProperty("requestId", requestId);
        o.addProperty("selectedSlot", 0); o.add("slots", new JsonArray());
        return o;
    }

    @Test
    void stateGetFreshnessAndNotReady() {
        assertThrows(TaskException.class, () -> broker.stateGet(0));
        ready("s1");
        JsonObject st = broker.stateGet(1200);
        assertEquals("c1", st.get("clientId").getAsString());
        assertEquals("s1", st.get("sessionId").getAsString());
        assertEquals("w1", st.get("worldToken").getAsString());
        assertTrue(st.get("connected").getAsBoolean());
        assertTrue(st.get("fresh").getAsBoolean());
        assertEquals(200, st.get("ageMs").getAsLong());
        assertEquals(17.5f, st.getAsJsonObject("player").get("health").getAsFloat(), 0.001f);
        assertEquals(6000L, st.getAsJsonObject("player").get("timeOfDay").getAsLong());
        assertEquals("normal", st.getAsJsonObject("player").get("difficulty").getAsString());
        JsonObject stale = broker.stateGet(5000);
        assertFalse(stale.get("fresh").getAsBoolean());
    }

    @Test
    void inventorySuccessAndLateUnknownIgnored() throws Exception {
        ready("s1");
        Future<JsonObject> f = pool.submit(() -> broker.inventoryGet(new JsonObject()));
        while (last("request_inventory") == null) Thread.sleep(10);
        String rid = last("request_inventory").get("requestId").getAsString();
        assertTrue(rid.startsWith("obs-api-"));
        broker.onMessage(inv("obs-api-9999"), 1001); // unknown ignored
        broker.onMessage(inv(rid), 1002);
        JsonObject got = f.get(2, TimeUnit.SECONDS);
        assertTrue(got.get("fresh").getAsBoolean());
        assertEquals("s1", got.get("sessionId").getAsString());
        assertEquals(1, broker.metrics().get("observationsCompleted").getAsInt());
        assertTrue(broker.metrics().get("observationsIgnored").getAsInt() >= 1);
    }

    @Test
    void timeoutStaleDisconnectAndParameterValidation() throws Exception {
        ready("s1");
        JsonObject shortTimeout = new JsonObject(); shortTimeout.addProperty("timeoutMs", 50);
        TaskException timeout = assertThrows(TaskException.class, () -> broker.inventoryGet(shortTimeout));
        assertEquals(TaskErrorCode.OBSERVATION_TIMEOUT, timeout.code());
        // stale across session change
        int beforeStale = sent.size();
        Future<JsonObject> staleF = pool.submit(() -> broker.inventoryGet(new JsonObject()));
        long staleWait = System.currentTimeMillis() + 2000;
        while (sent.size() <= beforeStale && System.currentTimeMillis() < staleWait) Thread.sleep(10);
        int before = sent.size();
        broker.updateSession("c1", "s2", "w1", "minecraft:overworld", true, 2000);
        ExecutionException ee = assertThrows(ExecutionException.class, () -> staleF.get(2, TimeUnit.SECONDS));
        assertTrue(ee.getCause() instanceof TaskException te && te.code() == TaskErrorCode.STALE_OBSERVATION);
        assertTrue(broker.metrics().get("observationsStale").getAsInt() >= 1);
        // disconnect pending
        Future<JsonObject> discF = pool.submit(() -> broker.entitiesGet(new JsonObject()));
        while (sent.size() == before) Thread.sleep(10);
        broker.onDisconnected(2100);
        ExecutionException de = assertThrows(ExecutionException.class, () -> discF.get(2, TimeUnit.SECONDS));
        assertTrue(de.getCause() instanceof TaskException te && te.code() == TaskErrorCode.CLIENT_DISCONNECTED);
        // parameters
        assertThrows(TaskException.class, () -> broker.inventoryGet(js("{\"timeoutMs\":49}")));
        assertThrows(TaskException.class, () -> broker.entitiesGet(js("{\"radius\":0}")));
        assertThrows(TaskException.class, () -> broker.entitiesGet(js("{\"radius\":33}")));
        // blocks volume/window
        ready("s3");
        TaskException vol = assertThrows(TaskException.class, () -> broker.blocksGet(js(
                "{\"minX\":-20,\"minY\":-63,\"minZ\":0,\"maxX\":20,\"maxY\":-57,\"maxZ\":20}")));
        assertEquals(TaskErrorCode.INVALID_ARGUMENT, vol.code());
        TaskException win = assertThrows(TaskException.class, () -> broker.blocksGet(js(
                "{\"minX\":30,\"minY\":-61,\"minZ\":20,\"maxX\":31,\"maxY\":-60,\"maxZ\":21}")));
        assertEquals(TaskErrorCode.INVALID_ARGUMENT, win.code());
        Future<JsonObject> bf = pool.submit(() -> broker.blocksGet(js(
                "{\"minX\":8,\"minY\":-61,\"minZ\":16,\"maxX\":10,\"maxY\":-59,\"maxZ\":18}")));
        while (last("request_blocks") == null) Thread.sleep(10);
        JsonObject shape = new JsonObject();
        shape.addProperty("type", "shape_entry"); shape.addProperty("stateId", 6); shape.addProperty("blockId", "minecraft:stone");
        broker.onMessage(shape, 2900);
        JsonObject req = last("request_blocks");
        assertTrue(req.get("requestId").getAsString().startsWith("obs-api-"));
        JsonObject snap = js("{\"type\":\"blocks_snapshot\",\"requestId\":\"" + req.get("requestId").getAsString()
                + "\",\"minX\":8,\"minY\":-61,\"minZ\":16,\"sizeX\":3,\"sizeY\":3,\"sizeZ\":3,\"states\":[],\"chunkVersions\":[]}");
        broker.onMessage(snap, 3000);
        JsonObject got = bf.get(2, TimeUnit.SECONDS);
        assertEquals(3, got.get("sizeX").getAsInt());
        assertTrue(got.has("blockIds"));
        assertTrue(got.has("blocks"));
        assertEquals(27, got.getAsJsonArray("blocks").size());
        assertEquals("minecraft:air", got.getAsJsonArray("blocks").get(0).getAsJsonObject().get("blockId").getAsString());
    }

    @Test
    void pendingLimitRejectsAndMetricsFields() throws Exception {
        ready("s1");
        broker.updateSession("c1", "s1", "w1", "minecraft:overworld", true, 1000);
        CountDownLatch release = new CountDownLatch(1);
        ObservationBroker limited = new ObservationBroker(m -> { try { release.await(5, TimeUnit.SECONDS); } catch (InterruptedException ignored) { } });
        limited.updateSession("c1", "s1", "w1", "minecraft:overworld", true, 1000);
        JsonObject p = new JsonObject(); p.addProperty("type", "player_state"); p.addProperty("x", 0); p.addProperty("y", 0); p.addProperty("z", 0);
        limited.onMessage(p, 1000);
        JsonObject t = new JsonObject(); t.addProperty("timeoutMs", 2000);
        List<Future<?>> fs = new ArrayList<>();
        for (int i = 0; i < 32; i++) fs.add(pool.submit(() -> limited.inventoryGet(t)));
        long deadline = System.currentTimeMillis() + 3000;
        while (limited.metrics().get("observationsPending").getAsInt() < 32 && System.currentTimeMillis() < deadline) Thread.sleep(10);
        TaskException lim = assertThrows(TaskException.class, () -> limited.inventoryGet(t));
        assertEquals(TaskErrorCode.OBSERVATION_LIMIT, lim.code());
        assertEquals(32, limited.metrics().get("observationsMaxPending").getAsInt());
        assertTrue(limited.metrics().get("observationsRejected").getAsInt() >= 1);
        release.countDown();
        for (Future<?> f : fs) try { f.get(3, TimeUnit.SECONDS); } catch (Exception ignored) { }
        for (String k : List.of("observationsPending", "observationsCompleted", "observationsFailed",
                "observationsTimedOut", "observationsStale", "observationsIgnored", "observationsRejected",
                "observationsMaxPending", "observationConnected")) assertTrue(broker.metrics().has(k), k);
    }

    @Test
    void containerGetOpenAndUnopenedSemantics() throws Exception {
        ready("s1");
        Future<JsonObject> f = pool.submit(() -> broker.containerGet(new JsonObject()));
        while (last("request_container") == null) Thread.sleep(10);
        String rid = last("request_container").get("requestId").getAsString();
        assertTrue(rid.startsWith("obs-api-"));
        JsonObject snap = js("{\"type\":\"container_snapshot\",\"requestId\":\"" + rid
                + "\",\"size\":3,\"open\":true,\"slots\":[{\"slot\":0,\"itemId\":\"minecraft:iron_ingot\",\"count\":2}]}");
        broker.onMessage(snap, 1500);
        JsonObject got = f.get(2, TimeUnit.SECONDS);
        assertTrue(got.get("open").getAsBoolean());
        assertEquals(3, got.get("size").getAsInt());
        assertTrue(got.get("fresh").getAsBoolean());
        Future<JsonObject> closed = pool.submit(() -> broker.containerGet(new JsonObject()));
        long deadline = System.currentTimeMillis() + 2000;
        while (System.currentTimeMillis() < deadline) {
            JsonObject req = last("request_container");
            if (req != null && !req.get("requestId").getAsString().equals(rid)) break;
            Thread.sleep(10);
        }
        String rid2 = last("request_container").get("requestId").getAsString();
        broker.onMessage(js("{\"type\":\"container_snapshot\",\"requestId\":\"" + rid2
                + "\",\"size\":0,\"open\":false,\"slots\":[]}"), 1600);
        JsonObject none = closed.get(2, TimeUnit.SECONDS);
        assertFalse(none.get("open").getAsBoolean());
        assertEquals(0, none.get("size").getAsInt());
    }

    @Test
    void capabilitiesGetIncludesGeoPath3dMatrixAndMcaiSurface() {
        JsonObject c = broker.capabilitiesGet();
        assertEquals("0.6.0", c.get("geopath3dVersion").getAsString());
        JsonObject geo = c.getAsJsonObject("geopath3d");
        assertTrue(geo.getAsJsonArray("entries").size() > 0);
        assertTrue(geo.getAsJsonArray("supported").size() > 0);
        java.util.Set<String> unsupported = new java.util.HashSet<>();
        for (var e : geo.getAsJsonArray("unsupported")) unsupported.add(e.getAsString());
        assertTrue(unsupported.contains("movement.swim"));
        assertTrue(unsupported.contains("movement.climb"));
        JsonObject modes = geo.getAsJsonObject("requestModeSupported");
        assertTrue(modes.get("WALK").getAsBoolean());
        assertTrue(modes.get("SPRINT").getAsBoolean());
        assertTrue(modes.get("SNEAK").getAsBoolean());
        assertFalse(modes.get("SWIM").getAsBoolean());
        var acts = c.getAsJsonObject("mcai").getAsJsonArray("actions");
        assertEquals(13, acts.size());
        java.util.Set<String> as = new java.util.HashSet<>();
        for (var e : acts) as.add(e.getAsString());
        assertTrue(as.contains("drop_item") && as.contains("open_inventory") && as.contains("click_slot")
                && as.contains("move_item") && as.contains("equip_item") && as.contains("close_screen")
                && as.contains("attack_entity") && as.contains("use_block"));
    }
}
