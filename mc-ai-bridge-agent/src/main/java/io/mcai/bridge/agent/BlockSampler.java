package io.mcai.bridge.agent;

import com.google.gson.JsonArray;
import com.google.gson.JsonObject;

import java.lang.reflect.Constructor;
import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.util.HashMap;
import java.util.IdentityHashMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Properties;

/**
 * Bounded region sampler: reads block states, collision shapes (local multi-box lists) and surface
 * properties from the real client level on the main thread, deduplicating states/shapes via a
 * stateId table. Block positions are sent as a dense array in x-fastest, then z, then y order.
 */
final class BlockSampler {
    private static final int MAX_VOLUME = 8192;
    private static final int MAX_STATES = 4096;

    private final Properties mapping;
    private final IdentityHashMap<Object, Integer> stateIds = new IdentityHashMap<>();
    private int nextStateId = 1;
    private Object emptyContextObject;
    private IncrementalTracker tracker;

    private boolean resolved;
    private Method getChunkSource;
    private Method getChunk;
    private Method getBlockState;
    private Method getBlock;
    private Object blockRegistry;
    private Method registryGetKey;
    private Method getCollisionShape;
    private Method isAir;
    private Method toAabbs;
    private Method emptyContext;
    private Method blockGetFriction;
    private Method blockGetSpeedFactor;
    private Method blockGetJumpFactor;
    private Method vecGetX;
    private Method vecGetY;
    private Method vecGetZ;
    private Constructor<?> blockPosCtor;
    private Class<?> chunkStatusClass;
    private Object chunkStatusFull;
    private Field aabbMinX;
    private Field aabbMinY;
    private Field aabbMinZ;
    private Field aabbMaxX;
    private Field aabbMaxY;
    private Field aabbMaxZ;

    BlockSampler(Properties mapping) {
        this.mapping = mapping;
    }

    void setTracker(IncrementalTracker incrementalTracker) {
        this.tracker = incrementalTracker;
    }

    /** Maps a BlockState to its stateId, emitting a shape_entry on first sight. */
    int stateIdFor(Object level, Object pos, Object state, BridgeServer server) throws Exception {
        Integer id = stateIds.get(state);
        if (id == null) {
            if (nextStateId > MAX_STATES) {
                return -1;
            }
            id = nextStateId++;
            stateIds.put(state, id);
            emitShape(server, level, pos, state, id, emptyContextObject);
        }
        return id;
    }

    void handle(Object level, JsonObject command, BridgeServer server, ClassLoader loader,
                JsonObject worldInfo) throws Exception {
        String requestId = command.has("requestId") ? command.get("requestId").getAsString() : "";
        int minX = command.get("minX").getAsInt();
        int minY = command.get("minY").getAsInt();
        int minZ = command.get("minZ").getAsInt();
        int maxX = command.get("maxX").getAsInt();
        int maxY = command.get("maxY").getAsInt();
        int maxZ = command.get("maxZ").getAsInt();
        long volume = (long) (maxX - minX + 1) * (maxY - minY + 1) * (maxZ - minZ + 1);
        if (volume <= 0 || volume > MAX_VOLUME) {
            JsonObject error = new JsonObject();
            error.addProperty("type", "blocks_error");
            error.addProperty("requestId", requestId);
            error.addProperty("message", "region volume out of bounds: " + volume);
            server.send(error);
            return;
        }
        resolve(loader);
        Object chunkSource = getChunkSource.invoke(level);
        Map<Long, Boolean> chunkLoaded = new HashMap<>();
        JsonArray states = new JsonArray();
        LinkedHashMap<Integer, Object[]> reemit = new LinkedHashMap<>();
        int solidBlocks = 0;
        int unloadedBlocks = 0;
        for (int y = minY; y <= maxY; y++) {
            for (int z = minZ; z <= maxZ; z++) {
                for (int x = minX; x <= maxX; x++) {
                    int cx = x >> 4;
                    int cz = z >> 4;
                    long chunkKey = ((long) cx << 32) ^ (cz & 0xffffffffL);
                    Boolean loaded = chunkLoaded.get(chunkKey);
                    if (loaded == null) {
                        loaded = getChunk.invoke(chunkSource, cx, cz, chunkStatusFull, false) != null;
                        chunkLoaded.put(chunkKey, loaded);
                        if (!loaded) {
                            JsonObject chunkState = new JsonObject();
                            chunkState.addProperty("type", "chunk_state");
                            chunkState.addProperty("chunkX", cx);
                            chunkState.addProperty("chunkZ", cz);
                            chunkState.addProperty("loaded", false);
                            server.send(chunkState);
                        }
                    }
                    if (!loaded) {
                        states.add(-1);
                        unloadedBlocks++;
                        continue;
                    }
                    Object pos = blockPosCtor.newInstance(x, y, z);
                    Object state = getBlockState.invoke(level, pos);
                    int id = stateIdFor(level, pos, state, server);
                    if (id > 0 && !reemit.containsKey(id)) {
                        reemit.put(id, new Object[]{state, pos});
                    }
                    states.add(id);
                    solidBlocks++;
                }
            }
        }
        // Re-emit shape entries for every state referenced by this snapshot so a control side that
        // connected (or started listening) after the first sight still has the full shape table.
        for (var entry : reemit.entrySet()) {
            emitShape(server, level, entry.getValue()[1], entry.getValue()[0], entry.getKey(), emptyContextObject);
        }
        JsonObject snapshot = new JsonObject();
        snapshot.addProperty("type", "blocks_snapshot");
        snapshot.addProperty("requestId", requestId);
        snapshot.addProperty("minX", minX);
        snapshot.addProperty("minY", minY);
        snapshot.addProperty("minZ", minZ);
        snapshot.addProperty("sizeX", maxX - minX + 1);
        snapshot.addProperty("sizeY", maxY - minY + 1);
        snapshot.addProperty("sizeZ", maxZ - minZ + 1);
        snapshot.addProperty("order", "x-fastest,z,y");
        if (worldInfo != null) {
            // Only identity/dimension are copied: worldInfo also carries the world height range
            // (minY/maxY) which must NOT overwrite the snapshot's region minY/maxY fields.
            for (String key : new String[]{"worldToken", "dimension"}) {
                if (worldInfo.has(key)) {
                    snapshot.add(key, worldInfo.get(key));
                }
            }
        }
        snapshot.addProperty("unloadedBlocks", unloadedBlocks);
        snapshot.addProperty("loadedBlocks", solidBlocks);
        snapshot.add("states", states);
        if (tracker != null) {
            tracker.appendSnapshotVersions(snapshot, minX, maxX, minZ, maxZ);
        }
        if (command.has("operationRequest")) {
            JsonObject result = new JsonObject();
            result.addProperty("type", "operation_result");
            result.addProperty("requestId", requestId);
            result.addProperty("operation", command.get("operationRequest").getAsString());
            result.addProperty("state", "VERIFIED");
            result.addProperty("verified", true);
            result.addProperty("detail", "blocks snapshot");
            result.add("observation", snapshot);
            result.addProperty("tick", worldInfo != null && worldInfo.has("tick")
                    ? worldInfo.get("tick").getAsLong() : 0L);
            server.send(result);
            return;
        }
        server.send(snapshot);
    }

    private void emitShape(BridgeServer server, Object level, Object pos, Object state, int id, Object context)
            throws Exception {
        boolean air = (Boolean) isAir.invoke(state);
        JsonArray boxes = new JsonArray();
        if (!air) {
            Object shape = getCollisionShape.invoke(state, level, pos, context);
            @SuppressWarnings("unchecked")
            List<Object> aabbs = (List<Object>) toAabbs.invoke(shape);
            for (Object aabb : aabbs) {
                JsonArray box = new JsonArray();
                box.add(((Number) aabbMinX.get(aabb)).doubleValue());
                box.add(((Number) aabbMinY.get(aabb)).doubleValue());
                box.add(((Number) aabbMinZ.get(aabb)).doubleValue());
                box.add(((Number) aabbMaxX.get(aabb)).doubleValue());
                box.add(((Number) aabbMaxY.get(aabb)).doubleValue());
                box.add(((Number) aabbMaxZ.get(aabb)).doubleValue());
                boxes.add(box);
            }
        }
        JsonObject surface = new JsonObject();
        if (air) {
            // Air has no surface material; the vanilla neutral values are known (same as the old adapter).
            surface.addProperty("known", true);
            surface.addProperty("slipperiness", 0.6);
            surface.addProperty("velocityMultiplier", 1.0);
            surface.addProperty("jumpVelocityMultiplier", 1.0);
            surface.addProperty("stepHeight", 0.0);
        } else {
            try {
                Object block = getBlock.invoke(state);
                double slipperiness = ((Number) blockGetFriction.invoke(block)).doubleValue();
                double velocity = ((Number) blockGetSpeedFactor.invoke(block)).doubleValue();
                double jump = ((Number) blockGetJumpFactor.invoke(block)).doubleValue();
                if (Double.isFinite(slipperiness) && Double.isFinite(velocity) && Double.isFinite(jump)) {
                    surface.addProperty("known", true);
                    surface.addProperty("slipperiness", slipperiness);
                    surface.addProperty("velocityMultiplier", velocity);
                    surface.addProperty("jumpVelocityMultiplier", jump);
                    surface.addProperty("stepHeight", 0.0);
                } else {
                    surface.addProperty("known", false);
                }
            } catch (RuntimeException e) {
                surface.addProperty("known", false);
            }
        }
        JsonObject entry = new JsonObject();
        entry.addProperty("type", "shape_entry");
        entry.addProperty("stateId", id);
        entry.addProperty("air", air);
        try {
            Object block = getBlock.invoke(state);
            Object key = registryGetKey.invoke(blockRegistry, block);
            entry.addProperty("blockId", String.valueOf(key));
        } catch (Throwable ignored) {
            // blockId is optional; the adapter then cannot verify BLOCK_CHANGED by id
        }
        entry.add("boxes", boxes);
        entry.add("surface", surface);
        server.send(entry);
    }

    void resolve(ClassLoader loader) throws Exception {
        if (resolved) {
            return;
        }
        Class<?> levelClass = Class.forName(required("level.class"), false, loader);
        getChunkSource = levelClass.getMethod(required("level.getChunkSource"));
        Class<?> blockPosClass = Class.forName(required("blockpos.class"), false, loader);
        blockPosCtor = blockPosClass.getConstructor(int.class, int.class, int.class);
        Class<?> vec3iClass = Class.forName(required("vec3i.class"), false, loader);
        vecGetX = vec3iClass.getMethod(required("vec3i.getX"));
        vecGetY = vec3iClass.getMethod(required("vec3i.getY"));
        vecGetZ = vec3iClass.getMethod(required("vec3i.getZ"));
        getBlockState = levelClass.getMethod(required("level.getBlockState"), blockPosClass);
        Class<?> blockStateClass = Class.forName(required("blockstate.class"), false, loader);
        Class<?> blockGetterClass = Class.forName(required("blockgetter.class"), false, loader);
        Class<?> collisionContextClass = Class.forName(required("collisioncontext.class"), false, loader);
        getBlock = blockStateClass.getMethod(required("blockstate.getBlock"));
        Class<?> builtinClass = Class.forName(required("builtinregistries.class"), false, loader);
        blockRegistry = builtinClass.getField(required("builtinregistries.BLOCK")).get(null);
        Class<?> registryClass = Class.forName(required("registry.class"), false, loader);
        registryGetKey = registryClass.getMethod(required("registry.getKey"), Object.class);
        isAir = blockStateClass.getMethod(required("blockstate.isAir"));
        getCollisionShape = blockStateClass.getMethod(required("blockstate.getCollisionShape"),
                blockGetterClass, blockPosClass, collisionContextClass);
        emptyContext = collisionContextClass.getMethod(required("collisioncontext.empty"));
        emptyContextObject = emptyContext.invoke(null);
        Class<?> voxelShapeClass = Class.forName(required("voxelshape.class"), false, loader);
        toAabbs = voxelShapeClass.getMethod(required("voxelshape.toAabbs"));
        Class<?> aabbClass = Class.forName(required("aabb.class"), false, loader);
        aabbMinX = aabbClass.getField(required("aabb.minX"));
        aabbMinY = aabbClass.getField(required("aabb.minY"));
        aabbMinZ = aabbClass.getField(required("aabb.minZ"));
        aabbMaxX = aabbClass.getField(required("aabb.maxX"));
        aabbMaxY = aabbClass.getField(required("aabb.maxY"));
        aabbMaxZ = aabbClass.getField(required("aabb.maxZ"));
        Class<?> blockClass = Class.forName(required("block.class"), false, loader);
        blockGetFriction = blockClass.getMethod(required("block.getFriction"));
        blockGetSpeedFactor = blockClass.getMethod(required("block.getSpeedFactor"));
        blockGetJumpFactor = blockClass.getMethod(required("block.getJumpFactor"));
        Class<?> chunkCacheClass = Class.forName(required("clientchunkcache.class"), false, loader);
        chunkStatusClass = Class.forName(required("chunkstatus.class"), false, loader);
        chunkStatusFull = chunkStatusClass.getField(required("chunkstatus.FULL")).get(null);
        getChunk = chunkCacheClass.getMethod(required("clientchunkcache.getChunk"),
                int.class, int.class, chunkStatusClass, boolean.class);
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
