package io.mcai.geopath;

import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import io.geopath3d.geometry.AABB;
import io.geopath3d.runtime.DynamicRevision;
import io.geopath3d.runtime.EntityObservation;
import org.junit.jupiter.api.Test;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertTrue;

class BridgeEntityObservationsTest {
    private static JsonObject json(String text) {
        return JsonParser.parseString(text).getAsJsonObject();
    }

    private static String snapshot(long tick, String entities) {
        return "{\"type\":\"entities_snapshot\",\"requestId\":\"r1\",\"tick\":" + tick
                + ",\"radius\":16,\"entities\":[" + entities + "]}";
    }

    private static final String ZOMBIE = "{\"entityId\":42,\"type\":\"minecraft:zombie\",\"x\":1.0,\"y\":64.0,"
            + "\"z\":2.0,\"vx\":0.0,\"vy\":0.0,\"vz\":0.1,\"width\":0.6,\"height\":1.95,"
            + "\"alive\":true,\"finite\":true}";

    @Test
    void mapsEntitiesAndBumpsRevisionOnChange() {
        BridgeEntityObservations tracker = new BridgeEntityObservations("w-1", "minecraft:overworld");
        long before = DynamicRevision.current();
        assertTrue(tracker.apply(json(snapshot(100, ZOMBIE))));
        assertEquals(1, tracker.latest().size());
        EntityObservation observation = tracker.latest().get(42L);
        assertNotNull(observation);
        assertEquals("minecraft:zombie", observation.entityType());
        assertEquals(100L, observation.observedTick());
        assertEquals(700L, observation.validToTick());
        assertEquals(1.0, observation.position().x());
        assertEquals(0.1, observation.velocity().z());
        AABB box = observation.shape().localBounds();
        assertEquals(-0.3, box.minX(), 1e-9);
        assertEquals(0.0, box.minY(), 1e-9);
        assertEquals(0.3, box.maxX(), 1e-9);
        assertEquals(1.95, box.maxY(), 1e-9);
        assertTrue(tracker.revision() > before);

        long afterFirst = DynamicRevision.current();
        tracker.apply(json(snapshot(101, ZOMBIE)));
        assertEquals(afterFirst, DynamicRevision.current(), "identical snapshot must not bump");

        tracker.apply(json(snapshot(102, "")));
        assertTrue(tracker.latest().isEmpty(), "absent entities are forgotten");
        assertTrue(DynamicRevision.current() > afterFirst);
    }

    @Test
    void skipsNonFiniteOrDeadEntities() {
        BridgeEntityObservations tracker = new BridgeEntityObservations("w-1", "minecraft:overworld");
        String dead = ZOMBIE.replace("\"entityId\":42", "\"entityId\":43").replace("\"alive\":true", "\"alive\":false");
        String nan = ZOMBIE.replace("\"entityId\":42", "\"entityId\":44").replace("\"finite\":true", "\"finite\":false");
        tracker.apply(json(snapshot(100, dead + "," + nan)));
        assertTrue(tracker.latest().isEmpty());
    }
}
