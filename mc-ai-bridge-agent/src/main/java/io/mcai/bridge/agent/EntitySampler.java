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
    private Method levelGetEntity;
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
    private Field fishingBiting;
    private Field fishingNibble;
    private Field fishingTimeUntilHooked;
    private Method fishingIsOpenWater;
    private Method fishingGetHookedIn;
    private Field fishingBitingAccessor;
    private Method entityGetEntityData;
    private Method synchedDataGet;
    private Method entityIsInWater;
    private String healthMethodName;
    private String maxHealthMethodName;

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
        boolean debug = command.has("debug") && command.get("debug").getAsBoolean();
        if (debug && levelGetEntity != null) {
            for (int probeId = 0; probeId <= 1024; probeId++) {
                try {
                    Object byId = levelGetEntity.invoke(level, probeId);
                    if (byId != null) {
                        System.out.println("MC_AI_AGENT_ENTITY_BY_ID id=" + probeId
                                + " class=" + byId.getClass().getName()
                                + " x=" + getX.invoke(byId) + " y=" + getY.invoke(byId)
                                + " z=" + getZ.invoke(byId) + " removed=" + isRemoved.invoke(byId)
                                + " alive=" + isAlive.invoke(byId));
                        System.out.flush();
                    }
                } catch (Throwable failure) {
                    // best effort diagnostic only
                }
            }
        }
        @SuppressWarnings("unchecked")
        Iterable<Object> entities = (Iterable<Object>) entitiesForRendering.invoke(level);
        if (entities != null) {
            for (Object entity : entities) {
                if (entity == null || count >= MAX_ENTITIES) {
                    continue;
                }
                if (debug) {
                    try {
                        System.out.println("MC_AI_AGENT_ENTITY_RAW class=" + entity.getClass().getName()
                                + " id=" + getId.invoke(entity) + " type=" + getType.invoke(entity)
                                + " x=" + getX.invoke(entity) + " z=" + getZ.invoke(entity)
                                + " removed=" + isRemoved.invoke(entity) + " alive=" + isAlive.invoke(entity));
                        System.out.flush();
                    } catch (Throwable failure) {
                        System.out.println("MC_AI_AGENT_ENTITY_RAW_ERROR class=" + entity.getClass().getName()
                                + " error=" + failure);
                        System.out.flush();
                    }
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
                try {
                    list.add(entityJson(entity, id));
                } catch (Throwable failure) {
                    // One malformed/unsupported entity must never break the whole snapshot.
                    System.out.println("MC_AI_AGENT_ENTITY_SKIP class=" + entity.getClass().getName()
                            + " id=" + id + " error=" + failure);
                    System.out.flush();
                    continue;
                }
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
        if (command.has("operationRequest")) {
            JsonObject result = new JsonObject();
            result.addProperty("type", "operation_result");
            result.addProperty("requestId", snapshot.get("requestId").getAsString());
            result.addProperty("operation", command.get("operationRequest").getAsString());
            result.addProperty("state", "VERIFIED");
            result.addProperty("verified", true);
            result.addProperty("detail", "entities snapshot");
            result.add("observation", snapshot);
            result.addProperty("tick", tick);
            server.send(result);
            return;
        }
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
        if (healthMethodName != null) {
            try {
                Object h = entity.getClass().getMethod(healthMethodName).invoke(entity);
                if (h instanceof Number n) object.addProperty("health", n.floatValue());
            } catch (Throwable ignored) {
                // optional additive field; absence means not observable for this entity/version
            }
        }
        if (maxHealthMethodName != null) {
            try {
                Object h = entity.getClass().getMethod(maxHealthMethodName).invoke(entity);
                if (h instanceof Number n) object.addProperty("maxHealth", n.floatValue());
            } catch (Throwable ignored) {
                // optional additive field; absence means not observable
            }
        }
        boolean finite = Double.isFinite(x) && Double.isFinite(y) && Double.isFinite(z)
                && Double.isFinite(vx) && Double.isFinite(vy) && Double.isFinite(vz);
        object.addProperty("finite", finite);
        if (String.valueOf(key).endsWith("fishing_bobber")) {
            try {
                boolean biting = false;
                boolean bitingKnown = false;
                if (fishingBitingAccessor != null && entityGetEntityData != null && synchedDataGet != null) {
                    try {
                        Object entityData = entityGetEntityData.invoke(entity);
                        Object accessor = fishingBitingAccessor.get(null);
                        biting = (Boolean) synchedDataGet.invoke(entityData, accessor);
                        bitingKnown = true;
                    } catch (Throwable ignored) {
                        bitingKnown = false;
                    }
                }
                if (!bitingKnown && fishingBiting != null) {
                    biting = fishingBiting.getBoolean(entity);
                    bitingKnown = true;
                }
                if (bitingKnown) object.addProperty("bobberBiting", biting);
                if (fishingNibble != null) object.addProperty("bobberNibble", fishingNibble.getInt(entity));
                if (fishingTimeUntilHooked != null) {
                    object.addProperty("bobberTimeUntilHooked", fishingTimeUntilHooked.getInt(entity));
                }
                if (fishingIsOpenWater != null) {
                    object.addProperty("bobberOpenWater", (Boolean) fishingIsOpenWater.invoke(entity));
                }
                if (fishingGetHookedIn != null) {
                    object.addProperty("bobberHooked", fishingGetHookedIn.invoke(entity) != null);
                }
                if (entityIsInWater != null) {
                    object.addProperty("bobberInWater", (Boolean) entityIsInWater.invoke(entity));
                }
            } catch (Throwable failure) {
                // optional additive fields; absence means unknown
            }
        }
        return object;
    }

    private void resolve(ClassLoader loader) throws Exception {
        if (resolved) {
            return;
        }
        Class<?> levelClass = Class.forName(required("level.class"), false, loader);
        entitiesForRendering = levelClass.getMethod(required("level.entitiesForRendering"));
        if (mapping.getProperty("level.getEntity") != null) {
            try {
                levelGetEntity = levelClass.getMethod(required("level.getEntity"), int.class);
            } catch (Throwable ignored) {
                levelGetEntity = null;
            }
        }
        Class<?> entityClass = Class.forName(required("entity.class"), false, loader);
        getId = entityClass.getMethod(required("entity.getId"));
        getType = entityClass.getMethod(required("entity.getType"));
        getX = entityClass.getMethod(required("entity.getX"));
        getY = entityClass.getMethod(required("entity.getY"));
        getZ = entityClass.getMethod(required("entity.getZ"));
        getDeltaMovement = entityClass.getMethod(required("entity.getDeltaMovement"));
        if (mapping.getProperty("entity.isInWater") != null) {
            entityIsInWater = entityClass.getMethod(required("entity.isInWater"));
        }
        getBbWidth = entityClass.getMethod(required("entity.getBbWidth"));
        getBbHeight = entityClass.getMethod(required("entity.getBbHeight"));
        isAlive = entityClass.getMethod(required("entity.isAlive"));
        isRemoved = entityClass.getMethod(required("entity.isRemoved"));
        if (mapping.getProperty("livingentity.getHealth") != null) {
            healthMethodName = required("livingentity.getHealth");
        }
        if (mapping.getProperty("livingentity.getMaxHealth") != null) {
            maxHealthMethodName = required("livingentity.getMaxHealth");
        }
        Class<?> registryClass = Class.forName(required("registry.class"), false, loader);
        registryGetKey = registryClass.getMethod(required("registry.getKey"), Object.class);
        Class<?> builtinClass = Class.forName(required("builtinregistries.class"), false, loader);
        entityTypeRegistry = builtinClass.getField(required("builtinregistries.ENTITY_TYPE")).get(null);
        try {
        if (mapping.getProperty("fishinghook.class") != null) {
            Class<?> fhClass = Class.forName(required("fishinghook.class"), false, loader);
            fishingBiting = optionalField(fhClass, "fishinghook.biting");
            fishingNibble = optionalField(fhClass, "fishinghook.nibble");
            fishingTimeUntilHooked = optionalField(fhClass, "fishinghook.timeUntilHooked");
            if (mapping.getProperty("fishinghook.DATA_BITING") != null) {
                fishingBitingAccessor = optionalField(fhClass, "fishinghook.DATA_BITING");
                if (mapping.getProperty("entity.getEntityData") != null) {
                    entityGetEntityData = entityClass.getMethod(required("entity.getEntityData"));
                }
                if (mapping.getProperty("synchedentitydata.get") != null) {
                    Class<?> sedClass = Class.forName(required("synchedentitydata.class"),
                            false, loader);
                    synchedDataGet = resolveSingleArgMethod(sedClass, required("synchedentitydata.get"));
                }
            }
            if (mapping.getProperty("fishinghook.isOpenWaterFishing") != null) {
                fishingIsOpenWater = fhClass.getMethod(required("fishinghook.isOpenWaterFishing"));
            }
            if (mapping.getProperty("fishinghook.getHookedIn") != null) {
                fishingGetHookedIn = fhClass.getMethod(required("fishinghook.getHookedIn"));
            }
        }
        } catch (Throwable failure) {
            // Fishing diagnostics are optional additive fields; never let them break entity sampling.
            fishingBiting = null;
            fishingNibble = null;
            fishingTimeUntilHooked = null;
            fishingBitingAccessor = null;
            fishingIsOpenWater = null;
            fishingGetHookedIn = null;
            entityGetEntityData = null;
            synchedDataGet = null;
        }
        Class<?> vecClass = Class.forName(required("vec3.class"), false, loader);
        vecX = vecClass.getField(required("vec3.x"));
        vecY = vecClass.getField(required("vec3.y"));
        vecZ = vecClass.getField(required("vec3.z"));
        resolved = true;
    }

    static Method resolveSingleArgMethod(Class<?> cls, String name) {
        for (Method candidate : cls.getMethods()) {
            if (candidate.getName().equals(name) && candidate.getParameterCount() == 1) {
                return candidate;
            }
        }
        return null;
    }

    private String required(String key) {
        String value = mapping.getProperty(key);
        if (value == null || value.isBlank()) {
            throw new IllegalStateException("missing mapping key: " + key);
        }
        return value;
    }

    private Field optionalField(Class<?> cls, String key) {
        String name = mapping.getProperty(key);
        if (name == null) return null;
        try {
            Field field = cls.getDeclaredField(name);
            field.setAccessible(true);
            return field;
        } catch (Throwable failure) {
            return null;
        }
    }
}
