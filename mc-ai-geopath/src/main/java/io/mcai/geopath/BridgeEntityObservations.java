package io.mcai.geopath;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import io.geopath3d.geometry.AABB;
import io.geopath3d.geometry.BoxShape;
import io.geopath3d.math.Vector3;
import io.geopath3d.runtime.DynamicRevision;
import io.geopath3d.runtime.EntityMotionTracker;
import io.geopath3d.runtime.EntityObservation;

import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.Map;
import java.util.Set;

/**
 * Maps bridge {@code entities_snapshot} messages to GeoPath3D {@link EntityObservation}s.
 * Motion classification uses {@link EntityMotionTracker}; entities absent from the latest
 * snapshot are forgotten. Every change of the observed set bumps {@link DynamicRevision}.
 */
public final class BridgeEntityObservations {
    public static final int DEFAULT_HORIZON = 600;
    /** Tracker configuration used by the GeoPath3D recovery observation tests. */
    public static final EntityMotionTracker.Config CONFIG =
            new EntityMotionTracker.Config(3, 0.08, 0.02, 0.02, 0.12, 4.0, 3.0);

    private final EntityMotionTracker tracker = new EntityMotionTracker(CONFIG);
    private final Object worldToken;
    private final String dimension;
    private final int horizon;
    private Map<Long, EntityObservation> latest = Map.of();
    private long revision = DynamicRevision.current();

    public BridgeEntityObservations(Object worldToken, String dimension) {
        this(worldToken, dimension, DEFAULT_HORIZON);
    }

    public BridgeEntityObservations(Object worldToken, String dimension, int horizon) {
        if (worldToken == null || dimension == null) throw new IllegalArgumentException("worldToken and dimension required");
        if (horizon < 0) throw new IllegalArgumentException("horizon must be >= 0");
        this.worldToken = worldToken;
        this.dimension = dimension;
        this.horizon = horizon;
    }

    /** Applies one message; returns true when it was an entities_snapshot. */
    public boolean apply(JsonObject message) {
        if (!"entities_snapshot".equals(message.get("type").getAsString())) {
            return false;
        }
        long tick = message.get("tick").getAsLong();
        JsonArray array = message.getAsJsonArray("entities");
        Map<Long, EntityObservation> next = new LinkedHashMap<>();
        Set<Long> present = new HashSet<>();
        for (JsonElement element : array) {
            JsonObject entity = element.getAsJsonObject();
            if (entity.has("finite") && !entity.get("finite").getAsBoolean()) continue;
            if (entity.has("alive") && !entity.get("alive").getAsBoolean()) continue;
            double width = entity.get("width").getAsDouble();
            double height = entity.get("height").getAsDouble();
            if (!(width > 0) || !(height > 0) || !Double.isFinite(width) || !Double.isFinite(height)) continue;
            long id = entity.get("entityId").getAsLong();
            Vector3 position = new Vector3(entity.get("x").getAsDouble(), entity.get("y").getAsDouble(),
                    entity.get("z").getAsDouble());
            Vector3 velocity = new Vector3(entity.get("vx").getAsDouble(), entity.get("vy").getAsDouble(),
                    entity.get("vz").getAsDouble());
            BoxShape shape = new BoxShape(AABB.of(-width / 2, 0, -width / 2, width / 2, height, width / 2));
            EntityMotionTracker.Classification classification = tracker.record(id, tick, position, velocity);
            EntityObservation observation;
            if (classification == null || classification.model() == EntityMotionTracker.Model.UNKNOWN) {
                // UNKNOWN stays UNKNOWN (never static), but keeps the planning-window validity:
                // unknownMotion()'s fixed +20 would drop the entity from the obstacle list
                // between 40-tick snapshots, silently removing a risk.
                observation = new EntityObservation(id, entity.get("type").getAsString(), shape, position,
                        velocity, tick, worldToken, dimension, tick + horizon, Double.NaN);
            } else {
                observation = EntityObservation.fromClassification(id, entity.get("type").getAsString(),
                        shape, position, velocity, tick, worldToken, dimension, tick + horizon, classification);
            }
            next.put(id, observation);
            present.add(id);
        }
        tracker.retainOnly(present);
        if (changed(next)) {
            latest = Map.copyOf(next);
            revision = DynamicRevision.bump();
        }
        return true;
    }

    public Map<Long, EntityObservation> latest() { return latest; }

    public long revision() { return revision; }

    public void clear() {
        tracker.clear();
        if (!latest.isEmpty()) {
            latest = Map.of();
            revision = DynamicRevision.bump();
        }
    }

    private boolean changed(Map<Long, EntityObservation> next) {
        if (next.size() != latest.size()) return true;
        for (Map.Entry<Long, EntityObservation> entry : next.entrySet()) {
            EntityObservation old = latest.get(entry.getKey());
            if (old == null) return true;
            EntityObservation now = entry.getValue();
            if (old.position().x() != now.position().x() || old.position().y() != now.position().y()
                    || old.position().z() != now.position().z()
                    || old.velocity().x() != now.velocity().x() || old.velocity().y() != now.velocity().y()
                    || old.velocity().z() != now.velocity().z()
                    || !old.entityType().equals(now.entityType())) {
                return true;
            }
        }
        return false;
    }
}
