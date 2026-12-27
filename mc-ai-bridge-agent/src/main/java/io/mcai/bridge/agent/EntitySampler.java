package io.mcai.bridge.agent;

import com.google.gson.JsonArray;
import com.google.gson.JsonObject;

import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.util.Properties;

/**
 * Bounded entity snapshot sampler: iterates entities visible to the client within a radius of the
 * player, reads raw positions/velocities/dimensions and the registry type name on the main thread.
 * Motion classification (known/unknown, error bounds) is left to the control-side adapter.
 */
final class EntitySampler {
    private static final int MAX_ENTITIES = 256;

    private final Properties mapping;
    private boolean resolved;
    private Method entitiesForRendering;
    private Method getId;
    private Method getType;
    private Method getX;
    private Method getY;
    private Method getZ;
    private Method getDeltaMovement;
    private Method getBbWidth;
    private Method getBbHeight;
    private Method isAlive;
    private Method isRemoved;
    private Method registryGetKey;
    private Object entityTypeRegistry;
    private Field vecX;
    private Field vecY;
    private Field vecZ;

    EntitySampler(Properties mapping) {
        this.mapping = mapping;
    }

    void handle(Object level, Object player, JsonObject command, BridgeServer server, ClassLoader loader,
                JsonObject worldInfo, long tick) throws Exception {
        int radius = command.has("radius") ? command.get("radius").getAsInt() : 32;
        radius = Math.max(1, Math.min(64, radius));
        resolve(loader);
        double px = ((Number) getX.invoke(player)).doubleValue();
        double pz = ((Number) getZ.invoke(player)).doubleValue();
        int playerId = ((Number) getId.invoke(player)).intValue();
        JsonArray list = new JsonArray();
        boolean playerSeen = false;
        int count = 0;
        @SuppressWarnings("unchecked")
        Iterable<Object> entities = (Iterable<Object>) entitiesForRendering.invoke(level);
        if (command.has("debug") && command.get("debug").getAsBoolean()) {
            StringBuilder raw = new StringBuilder();
            if (entities != null) {
                for (Object entity : entities) {
                    if (entity == null) continue;
                    raw.append(getType.invoke(entity)).append("(id=").append(getId.invoke(entity))
                            .append(",removed=").append(isRemoved.invoke(entity))
                            .append(",alive=").append(isAlive.invoke(entity)).append(") ");
                }
            }
            String extra = "";
            try {
                Object ge = level.getClass().getMethod(required("level.getEntity"), int.class).invoke(level, 2);
                extra = " getEntity2=" + ge;
            } catch (Throwable t) {
                extra = " getEntity2Err=" + t;
            }
            System.out.println("MC_AI_AGENT_ENTITIES_RAW level=" + System.identityHashCode(level)
                    + " iterableClass=" + (entities == null ? "null" : entities.getClass().getName())
                    + extra + " " + raw);
            System.out.flush();
        }
        if (entities != null) {
            for (Object entity : entities) {
                if (entity == null || count >= MAX_ENTITIES) {
                    continue;
                }
                if ((Boolean) isRemoved.invoke(entity) || !(Boolean) isAlive.invoke(entity)) {
                    continue;
                }
                double x = ((Number) getX.invoke(entity)).doubleValue();
                double z = ((Number) getZ.invoke(entity)).doubleValue();
                double dx = x - px;
                double dz = z - pz;
                if (dx * dx + dz * dz > (double) radius * radius) {
                    continue;
                }
                int id = ((Number) getId.invoke(entity)).intValue();
                list.add(entityJson(entity, id));
                count++;
                if (id == playerId) {
                    playerSeen = true;
                }
            }
        }
        if (!playerSeen) {
            // The local player is part of the world too; include it so the snapshot is never empty.
            list.add(entityJson(player, playerId));
        }
        JsonObject snapshot = new JsonObject();
        snapshot.addProperty("type", "entities_snapshot");
        snapshot.addProperty("requestId", command.has("requestId") ? command.get("requestId").getAsString() : "");
        snapshot.addProperty("tick", tick);
        snapshot.addProperty("radius", radius);
        snapshot.addProperty("maxAccelerationBound", "UNKNOWN");
        if (worldInfo != null) {
            for (String key : worldInfo.keySet()) {
                snapshot.add(key, worldInfo.get(key));
            }
        }
        snapshot.add("entities", list);
        server.send(snapshot);
    }

    private JsonObject entityJson(Object entity, int id) throws Exception {
        JsonObject object = new JsonObject();
        object.addProperty("entityId", id);
        Object type = getType.invoke(entity);
        Object key = registryGetKey.invoke(entityTypeRegistry, type);
        object.addProperty("type", String.valueOf(key));
        double x = ((Number) getX.invoke(entity)).doubleValue();
        double y = ((Number) getY.invoke(entity)).doubleValue();
        double z = ((Number) getZ.invoke(entity)).doubleValue();
        Object motion = getDeltaMovement.invoke(entity);
        double vx = ((Number) vecX.get(motion)).doubleValue();
        double vy = ((Number) vecY.get(motion)).doubleValue();
        double vz = ((Number) vecZ.get(motion)).doubleValue();
        object.addProperty("x", x);
        object.addProperty("y", y);
        object.addProperty("z", z);
        object.addProperty("vx", vx);
        object.addProperty("vy", vy);
        object.addProperty("vz", vz);
        object.addProperty("width", ((Number) getBbWidth.invoke(entity)).doubleValue());
        object.addProperty("height", ((Number) getBbHeight.invoke(entity)).doubleValue());
        object.addProperty("alive", (Boolean) isAlive.invoke(entity));
        boolean finite = Double.isFinite(x) && Double.isFinite(y) && Double.isFinite(z)
                && Double.isFinite(vx) && Double.isFinite(vy) && Double.isFinite(vz);
        object.addProperty("finite", finite);
        return object;
    }

    private void resolve(ClassLoader loader) throws Exception {
        if (resolved) {
            return;
        }
        Class<?> levelClass = Class.forName(required("level.class"), false, loader);
        entitiesForRendering = levelClass.getMethod(required("level.entitiesForRendering"));
        Class<?> entityClass = Class.forName(required("entity.class"), false, loader);
        getId = entityClass.getMethod(required("entity.getId"));
        getType = entityClass.getMethod(required("entity.getType"));
        getX = entityClass.getMethod(required("entity.getX"));
        getY = entityClass.getMethod(required("entity.getY"));
        getZ = entityClass.getMethod(required("entity.getZ"));
        getDeltaMovement = entityClass.getMethod(required("entity.getDeltaMovement"));
        getBbWidth = entityClass.getMethod(required("entity.getBbWidth"));
        getBbHeight = entityClass.getMethod(required("entity.getBbHeight"));
        isAlive = entityClass.getMethod(required("entity.isAlive"));
        isRemoved = entityClass.getMethod(required("entity.isRemoved"));
        Class<?> registryClass = Class.forName(required("registry.class"), false, loader);
        registryGetKey = registryClass.getMethod(required("registry.getKey"), Object.class);
        Class<?> builtinClass = Class.forName(required("builtinregistries.class"), false, loader);
        entityTypeRegistry = builtinClass.getField(required("builtinregistries.ENTITY_TYPE")).get(null);
        Class<?> vecClass = Class.forName(required("vec3.class"), false, loader);
        vecX = vecClass.getField(required("vec3.x"));
        vecY = vecClass.getField(required("vec3.y"));
        vecZ = vecClass.getField(required("vec3.z"));
        resolved = true;
    }

    private String required(String key) {
        String value = mapping.getProperty(key);
        if (value == null || value.isBlank()) {
            throw new IllegalStateException("missing mapping key: " + key);
        }
        return value;
    }
}
