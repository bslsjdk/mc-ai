package io.mcai.bridge.agent;

import com.google.gson.JsonArray;
import com.google.gson.JsonObject;

import java.lang.reflect.Method;
import java.lang.reflect.Constructor;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Map;
import java.util.Properties;

/**
 * Tracks block updates and chunk lifecycle events observed by the packet hooks, assigns versions
 * (environment/chunk/lifecycle) and emits block_delta / chunk_event / resync messages. All methods
 * run on the client main thread; nothing here blocks on the network.
 */
final class IncrementalTracker {
    private static final int MAX_PENDING_BLOCKS = 4096;
    private static final int MAX_PENDING_CHUNKS = 1024;
    private static final int MAX_FLUSH_BLOCK_DELTAS = 128;
    private static final int MAX_FLUSH_CHUNK_EVENTS = 64;

    private final Properties mapping;
    private final BlockSampler sampler;
    private final LinkedHashSet<BlockKey> pendingBlocks = new LinkedHashSet<>();
    private final List<int[]> pendingLoads = new ArrayList<>();
    private final List<int[]> pendingUnloads = new ArrayList<>();
    private final Map<Long, Long> chunkVersions = new HashMap<>();
    private final Map<Long, Long> chunkLifecycleVersions = new HashMap<>();
    private long environmentVersion = 1;
    private long epoch = 1;
    private long seq = 0;
    private boolean reliable = true;
    private boolean hooksHealthy = true;
    private long lastDropped;
    private Object lastLevel;

    private boolean resolved;
    private boolean positionsResolved;
    private Method getBlockState;
    private Method vecGetX;
    private Method vecGetY;
    private Method vecGetZ;
    private Constructor<?> blockPosCtor;

    private record BlockKey(int x, int y, int z) {
    }

    IncrementalTracker(Properties mapping, BlockSampler sampler) {
        this.mapping = mapping;
        this.sampler = sampler;
    }

    long environmentVersion() {
        return environmentVersion;
    }

    long epoch() {
        return epoch;
    }

    boolean reliable() {
        return reliable && hooksHealthy;
    }

    /** Marks the version/history stream unreliable after a hook or queue failure. */
    synchronized void markUnreliable() {
        reliable = false;
    }

    /** Packet hooks could not be installed or threw: no future event coverage is guaranteed. */
    synchronized void markHooksUnavailable() {
        hooksHealthy = false;
        reliable = false;
    }

    synchronized void onWorldChange(Object level) {
        if (level == lastLevel) {
            return;
        }
        lastLevel = level;
        environmentVersion++;
        epoch++;
        seq++;
        chunkVersions.clear();
        chunkLifecycleVersions.clear();
        pendingBlocks.clear();
        pendingLoads.clear();
        pendingUnloads.clear();
        reliable = hooksHealthy;
        lastDropped = 0;
    }

    synchronized void recordBlockPos(Object blockPos) {
        if (blockPos == null) {
            return;
        }
        if (!positionsResolved) {
            throw new IllegalStateException("block position accessors not resolved");
        }
        int x;
        int y;
        int z;
        try {
            x = ((Number) vecGetX.invoke(blockPos)).intValue();
            y = ((Number) vecGetY.invoke(blockPos)).intValue();
            z = ((Number) vecGetZ.invoke(blockPos)).intValue();
        } catch (ReflectiveOperationException e) {
            throw new IllegalStateException("failed to read block position", e);
        }
        if (pendingBlocks.size() >= MAX_PENDING_BLOCKS) {
            reliable = false;
            return;
        }
        // Snapshot the coordinates: packet hooks (ClientboundSectionBlocksUpdatePacket.runUpdates)
        // reuse one MutableBlockPos for every update, so storing the object aliases every entry to
        // the last coordinate and loses block_delta updates.
        pendingBlocks.add(new BlockKey(x, y, z));
    }

    /** Diagnostics/tests: snapshot of pending block coordinates recorded since the last flush. */
    synchronized List<int[]> pendingBlockPositions() {
        List<int[]> result = new ArrayList<>(pendingBlocks.size());
        for (BlockKey key : pendingBlocks) {
            result.add(new int[]{key.x(), key.y(), key.z()});
        }
        return result;
    }

    synchronized void recordChunkLoad(int chunkX, int chunkZ) {
        if (pendingLoads.size() < MAX_PENDING_CHUNKS) {
            pendingLoads.add(new int[]{chunkX, chunkZ});
        } else {
            reliable = false;
        }
    }

    synchronized void recordChunkUnload(int chunkX, int chunkZ) {
        if (pendingUnloads.size() < MAX_PENDING_CHUNKS) {
            pendingUnloads.add(new int[]{chunkX, chunkZ});
        } else {
            reliable = false;
        }
    }

    synchronized void flush(Object level, BridgeServer server, String worldToken, String dimension, long tick,
                            long droppedOutbound, ClassLoader loader) throws Exception {
        if (droppedOutbound != lastDropped) {
            lastDropped = droppedOutbound;
            reliable = false;
        }
        if (pendingBlocks.isEmpty() && pendingLoads.isEmpty() && pendingUnloads.isEmpty()) {
            return;
        }
        resolve(loader);
        int chunkEvents = 0;
        java.util.Iterator<int[]> loadIt = pendingLoads.iterator();
        while (loadIt.hasNext() && chunkEvents < MAX_FLUSH_CHUNK_EVENTS) {
            int[] chunk = loadIt.next();
            loadIt.remove();
            long key = chunkKey(chunk[0], chunk[1]);
            long lifecycle = chunkLifecycleVersions.merge(key, 1L, Long::sum);
            environmentVersion++;
            seq++;
            server.send(chunkEvent(server, "load", chunk[0], chunk[1], lifecycle, tick, worldToken,
                    droppedOutbound));
            chunkEvents++;
        }
        java.util.Iterator<int[]> unloadIt = pendingUnloads.iterator();
        while (unloadIt.hasNext() && chunkEvents < MAX_FLUSH_CHUNK_EVENTS) {
            int[] chunk = unloadIt.next();
            unloadIt.remove();
            long key = chunkKey(chunk[0], chunk[1]);
            long lifecycle = chunkLifecycleVersions.merge(key, 1L, Long::sum);
            environmentVersion++;
            seq++;
            server.send(chunkEvent(server, "unload", chunk[0], chunk[1], lifecycle, tick, worldToken,
                    droppedOutbound));
            chunkEvents++;
        }
        int blockDeltas = 0;
        java.util.Iterator<BlockKey> blockIt = pendingBlocks.iterator();
        while (blockIt.hasNext() && blockDeltas < MAX_FLUSH_BLOCK_DELTAS) {
            BlockKey key = blockIt.next();
            blockIt.remove();
            blockDeltas++;
            int x = key.x();
            int y = key.y();
            int z = key.z();
            Object pos = blockPosCtor.newInstance(x, y, z);
            int cx = x >> 4;
            int cz = z >> 4;
            Object state = getBlockState.invoke(level, pos);
            int stateId = sampler.stateIdFor(level, pos, state, server);
            environmentVersion++;
            long chunkVersion = bumpChunkAndNeighbours(cx, cz);
            seq++;
            JsonObject delta = new JsonObject();
            delta.addProperty("type", "block_delta");
            delta.addProperty("seq", seq);
            delta.addProperty("tick", tick);
            delta.addProperty("worldToken", worldToken);
            delta.addProperty("environmentVersion", environmentVersion);
            delta.addProperty("epoch", epoch);
            delta.addProperty("chunkVersion", chunkVersion);
            delta.addProperty("chunkLifecycleVersion", chunkLifecycleVersions.getOrDefault(chunkKey(cx, cz), 0L));
            delta.addProperty("chunkX", cx);
            delta.addProperty("chunkZ", cz);
            delta.addProperty("stateId", stateId);
            delta.addProperty("kind", "block_update");
            delta.addProperty("reliable", reliable);
            delta.addProperty("droppedOutbound", droppedOutbound);
            JsonArray position = new JsonArray();
            position.add(x);
            position.add(y);
            position.add(z);
            delta.add("pos", position);
            server.send(delta);
        }
        if (!pendingBlocks.isEmpty() && tick % 20 == 0) {
            System.out.println("MC_AI_AGENT_BLOCK_FLUSH_BACKLOG pendingBlocks=" + pendingBlocks.size()
                    + " perTickLimit=" + MAX_FLUSH_BLOCK_DELTAS + " droppedOutbound=" + droppedOutbound);
        }
    }

    synchronized void resync(BridgeServer server, String requestId, String worldToken, long tick,
                             long droppedOutbound) {
        epoch++;
        environmentVersion++;
        seq++;
        pendingBlocks.clear();
        pendingLoads.clear();
        pendingUnloads.clear();
        chunkVersions.clear();
        chunkLifecycleVersions.clear();
        reliable = false;
        JsonObject begin = new JsonObject();
        begin.addProperty("type", "resync_begin");
        begin.addProperty("requestId", requestId);
        begin.addProperty("epoch", epoch);
        begin.addProperty("worldToken", worldToken);
        begin.addProperty("environmentVersion", environmentVersion);
        begin.addProperty("tick", tick);
        begin.addProperty("reliable", false);
        server.send(begin);
        reliable = hooksHealthy;
        lastDropped = droppedOutbound;
        JsonObject end = new JsonObject();
        end.addProperty("type", "resync_end");
        end.addProperty("requestId", requestId);
        end.addProperty("epoch", epoch);
        end.addProperty("worldToken", worldToken);
        end.addProperty("environmentVersion", environmentVersion);
        end.addProperty("tick", tick);
        end.addProperty("reliable", reliable);
        end.addProperty("droppedOutbound", droppedOutbound);
        server.send(end);
    }

    synchronized void appendSnapshotVersions(JsonObject snapshot, int minX, int maxX, int minZ, int maxZ) {
        snapshot.addProperty("environmentVersion", environmentVersion);
        snapshot.addProperty("epoch", epoch);
        snapshot.addProperty("reliable", reliable);
        snapshot.addProperty("droppedOutbound", lastDropped);
        JsonArray chunks = new JsonArray();
        for (int cx = minX >> 4; cx <= maxX >> 4; cx++) {
            for (int cz = minZ >> 4; cz <= maxZ >> 4; cz++) {
                long key = chunkKey(cx, cz);
                JsonObject chunk = new JsonObject();
                chunk.addProperty("chunkX", cx);
                chunk.addProperty("chunkZ", cz);
                chunk.addProperty("chunkVersion", chunkVersions.getOrDefault(key, 0L));
                chunk.addProperty("chunkLifecycleVersion", chunkLifecycleVersions.getOrDefault(key, 0L));
                chunks.add(chunk);
            }
        }
        snapshot.add("chunkVersions", chunks);
    }

    private JsonObject chunkEvent(BridgeServer server, String kind, int chunkX, int chunkZ, long lifecycle,
                                  long tick, String worldToken, long droppedOutbound) {
        JsonObject event = new JsonObject();
        event.addProperty("type", "chunk_event");
        event.addProperty("seq", seq);
        event.addProperty("tick", tick);
        event.addProperty("worldToken", worldToken);
        event.addProperty("kind", kind);
        event.addProperty("chunkX", chunkX);
        event.addProperty("chunkZ", chunkZ);
        event.addProperty("chunkLifecycleVersion", lifecycle);
        event.addProperty("chunkVersion", chunkVersions.getOrDefault(chunkKey(chunkX, chunkZ), 0L));
        event.addProperty("environmentVersion", environmentVersion);
        event.addProperty("epoch", epoch);
        event.addProperty("reliable", reliable);
        event.addProperty("droppedOutbound", droppedOutbound);
        return event;
    }

    private long bumpChunkAndNeighbours(int cx, int cz) {
        long center = 0;
        for (int dx = -1; dx <= 1; dx++) {
            for (int dz = -1; dz <= 1; dz++) {
                long key = chunkKey(cx + dx, cz + dz);
                long version = chunkVersions.merge(key, 1L, Long::sum);
                if (dx == 0 && dz == 0) {
                    center = version;
                }
            }
        }
        return center;
    }

    private static long chunkKey(int chunkX, int chunkZ) {
        return ((long) chunkX << 32) ^ (chunkZ & 0xffffffffL);
    }

    private void resolve(ClassLoader loader) throws Exception {
        if (resolved) {
            return;
        }
        resolveCoordinates(loader);
        sampler.resolve(loader);
        resolved = true;
    }

    /**
     * Resolves only the block-position accessors; called as soon as the client classes are
     * available so packet hooks can snapshot mutable positions before the first flush.
     */
    synchronized void resolveCoordinates(ClassLoader loader) throws Exception {
        if (positionsResolved) {
            return;
        }
        Class<?> levelClass = Class.forName(required("level.class"), false, loader);
        Class<?> blockPosClass = Class.forName(required("blockpos.class"), false, loader);
        getBlockState = levelClass.getMethod(required("level.getBlockState"), blockPosClass);
        Class<?> vec3iClass = Class.forName(required("vec3i.class"), false, loader);
        vecGetX = vec3iClass.getMethod(required("vec3i.getX"));
        vecGetY = vec3iClass.getMethod(required("vec3i.getY"));
        vecGetZ = vec3iClass.getMethod(required("vec3i.getZ"));
        blockPosCtor = blockPosClass.getConstructor(int.class, int.class, int.class);
        positionsResolved = true;
    }

    private String required(String key) {
        String value = mapping.getProperty(key);
        if (value == null || value.isBlank()) {
            throw new IllegalStateException("missing mapping key: " + key);
        }
        return value;
    }
}
