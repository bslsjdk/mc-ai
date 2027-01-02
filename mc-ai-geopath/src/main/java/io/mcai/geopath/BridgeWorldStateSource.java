package io.mcai.geopath;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import io.geopath3d.environment.SurfaceProperties;
import io.geopath3d.geometry.AABB;
import io.geopath3d.geometry.BoxShape;
import io.geopath3d.geometry.CompoundShape;
import io.geopath3d.geometry.Shape3D;
import io.geopath3d.runtime.WorldStateSource;

import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;

/**
 * GeoPath3D WorldStateSource fed by mc-ai Bridge messages (shape_entry, blocks_snapshot,
 * block_delta, chunk_event, world_state, chunk_state, resync_begin/end). All updates are applied
 * on the thread that receives the messages (the control process thread); reads happen on the
 * same thread in the current integration.
 */
public final class BridgeWorldStateSource implements WorldStateSource {
    private static final int MAX_HISTORY = 4096;
    private static final int MAX_SHAPES = 4096;

    private record ShapeEntry(List<AABB> boxes, boolean known, double slipperiness, double velocityMultiplier,
                              double jumpVelocityMultiplier, double stepHeight) {
    }

    private static final class Chunk {
        ChunkState state = ChunkState.UNLOADED;
        final Map<Long, Integer> blocks = new HashMap<>();
    }

    private final Map<Integer, ShapeEntry> shapes = new HashMap<>();
    private final Map<Integer, String> blockIds = new HashMap<>();
    private final Map<Long, Chunk> chunks = new HashMap<>();
    private final Map<Long, Long> chunkVersions = new HashMap<>();
    private final Map<Long, Long> lifecycleVersions = new HashMap<>();
    private final ArrayDeque<BlockChange> history = new ArrayDeque<>();

    private String worldToken = "";
    private String dimension = "";
    private int minY = -64;
    private int maxY = 319;
    private long environmentVersion;
    private long epoch;
    private boolean reliable;
    private boolean reliableKnown;
    private boolean resyncInProgress;
    private boolean historyInvalid = true;
    private long historyFloor = Long.MAX_VALUE;
    private long lastSeq = -1;
    private long lastDropped;

    /** Applies one Bridge JSON message. Returns true when the message was a state message. */
    public boolean apply(JsonObject message) {
        String type = message.has("type") ? message.get("type").getAsString() : "";
        switch (type) {
            case "world_state" -> applyWorldState(message);
            case "resync_begin" -> applyResyncBegin(message);
            case "resync_end" -> applyResyncEnd(message);
            case "shape_entry" -> applyShapeEntry(message);
            case "chunk_state" -> applyChunkState(message);
            case "blocks_snapshot" -> applyBlocksSnapshot(message);
            case "block_delta" -> applyBlockDelta(message);
            case "chunk_event" -> applyChunkEvent(message);
            default -> {
                return false;
            }
        }
        return true;
    }

    private void applyWorldState(JsonObject message) {
        String token = message.has("worldToken") ? message.get("worldToken").getAsString() : "";
        if (!token.isEmpty() && !token.equals(worldToken)) {
            resetWorld(token);
        }
        if (message.has("dimension")) {
            dimension = message.get("dimension").getAsString();
        }
        if (message.has("minY")) {
            minY = message.get("minY").getAsInt();
        }
        if (message.has("maxY")) {
            maxY = message.get("maxY").getAsInt();
        }
        if (message.has("environmentVersion")) {
            environmentVersion = Math.max(environmentVersion, message.get("environmentVersion").getAsLong());
        }
        if (message.has("epoch")) {
            epoch = message.get("epoch").getAsLong();
        }
        if (message.has("reliableChunkVersions")) {
            reliableKnown = true;
            reliable = message.get("reliableChunkVersions").getAsBoolean() && !resyncInProgress;
        }
    }

    private void resetWorld(String token) {
        worldToken = token;
        shapes.clear();
        blockIds.clear();
        chunks.clear();
        chunkVersions.clear();
        lifecycleVersions.clear();
        history.clear();
        historyInvalid = true;
        historyFloor = Long.MAX_VALUE;
        lastSeq = -1;
        lastDropped = 0;
        environmentVersion = 0;
        epoch = 0;
    }

    private void applyResyncBegin(JsonObject message) {
        resyncInProgress = true;
        reliable = false;
        if (message.has("epoch")) {
            epoch = message.get("epoch").getAsLong();
        }
        if (message.has("environmentVersion")) {
            environmentVersion = Math.max(environmentVersion, message.get("environmentVersion").getAsLong());
        }
        chunks.clear();
        chunkVersions.clear();
        lifecycleVersions.clear();
        history.clear();
        historyInvalid = true;
        historyFloor = environmentVersion;
        lastSeq = -1;
    }

    private void applyResyncEnd(JsonObject message) {
        resyncInProgress = false;
        if (message.has("epoch")) {
            epoch = message.get("epoch").getAsLong();
        }
        if (message.has("environmentVersion")) {
            environmentVersion = Math.max(environmentVersion, message.get("environmentVersion").getAsLong());
        }
        if (message.has("reliable")) {
            reliableKnown = true;
            reliable = message.get("reliable").getAsBoolean();
        }
        history.clear();
        historyInvalid = false;
        historyFloor = environmentVersion;
        lastSeq = -1;
        if (message.has("droppedOutbound")) {
            lastDropped = message.get("droppedOutbound").getAsLong();
        }
    }

    private void applyShapeEntry(JsonObject message) {
        int stateId = message.get("stateId").getAsInt();
        if (stateId <= 0 || shapes.size() >= MAX_SHAPES && !shapes.containsKey(stateId)) {
            return;
        }
        List<AABB> boxes = new ArrayList<>();
        for (JsonElement element : message.getAsJsonArray("boxes")) {
            JsonArray box = element.getAsJsonArray();
            boxes.add(AABB.of(box.get(0).getAsDouble(), box.get(1).getAsDouble(), box.get(2).getAsDouble(),
                    box.get(3).getAsDouble(), box.get(4).getAsDouble(), box.get(5).getAsDouble()));
        }
        JsonObject surface = message.has("surface") ? message.getAsJsonObject("surface") : null;
        boolean known = surface != null && surface.has("known") && surface.get("known").getAsBoolean();
        double slipperiness = known ? surface.get("slipperiness").getAsDouble() : 0;
        double velocity = known ? surface.get("velocityMultiplier").getAsDouble() : 0;
        double jump = known ? surface.get("jumpVelocityMultiplier").getAsDouble() : 0;
        double step = known ? surface.get("stepHeight").getAsDouble() : 0;
        shapes.put(stateId, new ShapeEntry(List.copyOf(boxes), known, slipperiness, velocity, jump, step));
        if (message.has("blockId")) {
            blockIds.put(stateId, message.get("blockId").getAsString());
        }
    }

    private void applyChunkState(JsonObject message) {
        int cx = message.get("chunkX").getAsInt();
        int cz = message.get("chunkZ").getAsInt();
        boolean loaded = message.get("loaded").getAsBoolean();
        long key = chunkKey(cx, cz);
        if (!loaded) {
            chunks.remove(key);
        } else {
            chunks.computeIfAbsent(key, k -> new Chunk()).state = ChunkState.UPDATING;
        }
    }

    private void applyBlocksSnapshot(JsonObject message) {
        int minX = message.get("minX").getAsInt();
        int minYLocal = message.get("minY").getAsInt();
        int minZ = message.get("minZ").getAsInt();
        int sizeX = message.get("sizeX").getAsInt();
        int sizeY = message.get("sizeY").getAsInt();
        int sizeZ = message.get("sizeZ").getAsInt();
        JsonArray states = message.getAsJsonArray("states");
        long snapshotEnv = message.has("environmentVersion") ? message.get("environmentVersion").getAsLong() : environmentVersion;
        long snapshotEpoch = message.has("epoch") ? message.get("epoch").getAsLong() : epoch;
        if (epoch == 0) {
            epoch = snapshotEpoch;
        } else if (snapshotEpoch != epoch) {
            // A snapshot from a different resync epoch cannot be mixed with the current history.
            historyInvalid = true;
            epoch = snapshotEpoch;
        }
        if (message.has("reliable")) {
            reliableKnown = true;
            reliable = message.get("reliable").getAsBoolean() && !resyncInProgress;
        }
        if (message.has("chunkVersions")) {
            for (JsonElement element : message.getAsJsonArray("chunkVersions")) {
                JsonObject entry = element.getAsJsonObject();
                long key = chunkKey(entry.get("chunkX").getAsInt(), entry.get("chunkZ").getAsInt());
                chunkVersions.put(key, entry.get("chunkVersion").getAsLong());
                lifecycleVersions.put(key, entry.get("chunkLifecycleVersion").getAsLong());
            }
        }
        boolean missingShape = false;
        int index = 0;
        for (int y = minYLocal; y < minYLocal + sizeY; y++) {
            for (int z = minZ; z < minZ + sizeZ; z++) {
                for (int x = minX; x < minX + sizeX; x++) {
                    int stateId = states.get(index++).getAsInt();
                    long key = chunkKey(x >> 4, z >> 4);
                    Chunk chunk = chunks.computeIfAbsent(key, k -> new Chunk());
                    if (stateId >= 0) {
                        chunk.blocks.put(blockKey(x, y, z), stateId);
                        if (!shapes.containsKey(stateId)) {
                            missingShape = true;
                        }
                    }
                }
            }
        }
        for (JsonElement element : message.getAsJsonArray("chunkVersions")) {
            JsonObject entry = element.getAsJsonObject();
            Chunk chunk = chunks.get(chunkKey(entry.get("chunkX").getAsInt(), entry.get("chunkZ").getAsInt()));
            if (chunk != null) {
                chunk.state = missingShape ? ChunkState.UPDATING : ChunkState.LOADED;
            }
        }
        environmentVersion = Math.max(environmentVersion, snapshotEnv);
        if (snapshotEpoch == epoch && reliable) {
            // A reliable snapshot is a new baseline: history before it may be discarded, and
            // changes from this version on can be answered completely.
            if (historyInvalid) {
                history.clear();
            }
            historyInvalid = false;
            historyFloor = Math.min(historyFloor, environmentVersion);
        }
    }

    private void applyBlockDelta(JsonObject message) {
        if (!checkStream(message)) {
            return;
        }
        JsonArray pos = message.getAsJsonArray("pos");
        int x = pos.get(0).getAsInt();
        int y = pos.get(1).getAsInt();
        int z = pos.get(2).getAsInt();
        int stateId = message.get("stateId").getAsInt();
        int cx = x >> 4;
        int cz = z >> 4;
        long key = chunkKey(cx, cz);
        long version = message.has("environmentVersion") ? message.get("environmentVersion").getAsLong() : environmentVersion + 1;
        environmentVersion = Math.max(environmentVersion, version);
        Chunk chunk = chunks.get(key);
        if (chunk != null && chunk.state == ChunkState.LOADED) {
            chunk.blocks.put(blockKey(x, y, z), stateId);
        }
        if (message.has("chunkVersion")) {
            chunkVersions.put(key, message.get("chunkVersion").getAsLong());
        } else {
            chunkVersions.merge(key, 1L, Long::sum);
        }
        if (message.has("chunkLifecycleVersion")) {
            lifecycleVersions.put(key, message.get("chunkLifecycleVersion").getAsLong());
        }
        for (int dx = -1; dx <= 1; dx++) {
            for (int dz = -1; dz <= 1; dz++) {
                if (dx == 0 && dz == 0) {
                    continue;
                }
                chunkVersions.merge(chunkKey(cx + dx, cz + dz), 1L, Long::sum);
            }
        }
        addChange(new BlockChange(x, y, z, x - 1, Math.max(minY, y - 1), z - 1, x + 1, Math.min(maxY, y + 1), z + 1,
                version, "block_update"));
    }

    private void applyChunkEvent(JsonObject message) {
        if (!checkStream(message)) {
            return;
        }
        int cx = message.get("chunkX").getAsInt();
        int cz = message.get("chunkZ").getAsInt();
        String kind = message.get("kind").getAsString();
        long key = chunkKey(cx, cz);
        long version = message.has("environmentVersion") ? message.get("environmentVersion").getAsLong() : environmentVersion + 1;
        environmentVersion = Math.max(environmentVersion, version);
        if (message.has("chunkVersion")) {
            chunkVersions.put(key, message.get("chunkVersion").getAsLong());
        }
        if (message.has("chunkLifecycleVersion")) {
            lifecycleVersions.put(key, message.get("chunkLifecycleVersion").getAsLong());
        }
        if ("unload".equals(kind)) {
            chunks.remove(key);
        } else {
            // load / refresh: old block data must not be served with the new lifecycle version.
            Chunk chunk = chunks.computeIfAbsent(key, k -> new Chunk());
            chunk.state = ChunkState.UPDATING;
            chunk.blocks.clear();
        }
        addChange(new BlockChange(cx * 16, minY, cz * 16, cx * 16, minY, cz * 16, cx * 16 + 15, maxY, cz * 16 + 15,
                version, "chunk_" + kind));
    }

    /** Returns false and marks the stream incomplete when seq/dropped/epoch continuity is broken. */
    private boolean checkStream(JsonObject message) {
        boolean ok = true;
        if (message.has("epoch") && message.get("epoch").getAsLong() != epoch) {
            ok = false;
        }
        if (message.has("seq")) {
            long seq = message.get("seq").getAsLong();
            if (lastSeq >= 0 && seq != lastSeq + 1) {
                ok = false;
            }
            lastSeq = seq;
        }
        if (message.has("droppedOutbound")) {
            long dropped = message.get("droppedOutbound").getAsLong();
            if (dropped != lastDropped) {
                ok = false;
            }
            lastDropped = dropped;
        }
        if (message.has("reliable")) {
            reliableKnown = true;
            if (!message.get("reliable").getAsBoolean()) {
                ok = false;
            }
        }
        if (!ok) {
            reliable = false;
            historyInvalid = true;
        }
        return ok;
    }

    private void addChange(BlockChange change) {
        history.addLast(change);
        while (history.size() > MAX_HISTORY) {
            BlockChange evicted = history.pollFirst();
            if (evicted != null) {
                historyFloor = Math.max(historyFloor, evicted.version());
            }
        }
    }

    @Override
    public ChunkState chunkState(int blockX, int blockZ) {
        Chunk chunk = chunks.get(chunkKey(blockX >> 4, blockZ >> 4));
        return chunk == null ? ChunkState.UNLOADED : chunk.state;
    }

    @Override
    public Shape3D collisionShapeAt(int blockX, int blockY, int blockZ) {
        Chunk chunk = chunks.get(chunkKey(blockX >> 4, blockZ >> 4));
        if (chunk == null || chunk.state != ChunkState.LOADED) {
            return null;
        }
        Integer stateId = chunk.blocks.get(blockKey(blockX, blockY, blockZ));
        if (stateId == null) {
            // LOADED chunk but this block was never sampled: conservative full cube, never "air".
            return new BoxShape(AABB.of(0, 0, 0, 1, 1, 1));
        }
        ShapeEntry shape = shapes.get(stateId);
        if (shape == null) {
            return new BoxShape(AABB.of(0, 0, 0, 1, 1, 1));
        }
        if (shape.boxes().isEmpty()) {
            return null;
        }
        List<AABB> world = new ArrayList<>(shape.boxes().size());
        for (AABB box : shape.boxes()) {
            world.add(AABB.of(blockX + box.minX(), blockY + box.minY(), blockZ + box.minZ(),
                    blockX + box.maxX(), blockY + box.maxY(), blockZ + box.maxZ()));
        }
        if (world.size() == 1) {
            return new BoxShape(world.get(0));
        }
        return CompoundShape.ofAabbs(world);
    }

    @Override
    public SurfaceProperties surfacePropertiesAt(int blockX, int blockY, int blockZ) {
        Chunk chunk = chunks.get(chunkKey(blockX >> 4, blockZ >> 4));
        if (chunk == null || chunk.state != ChunkState.LOADED) {
            return null;
        }
        Integer stateId = chunk.blocks.get(blockKey(blockX, blockY, blockZ));
        if (stateId == null) {
            return null;
        }
        ShapeEntry shape = shapes.get(stateId);
        if (shape == null || !shape.known()) {
            return SurfaceProperties.UNKNOWN;
        }
        return new SurfaceProperties(true, shape.slipperiness(), shape.velocityMultiplier(),
                shape.jumpVelocityMultiplier(), shape.stepHeight());
    }

    @Override
    public long environmentVersion() {
        return environmentVersion;
    }

    @Override
    public long chunkVersion(int blockX, int blockZ) {
        return chunkVersions.getOrDefault(chunkKey(blockX >> 4, blockZ >> 4), 0L);
    }

    @Override
    public boolean reliableChunkVersions() {
        return reliable && !resyncInProgress;
    }

    /** True once a world_state/snapshot/delta explicitly reported reliability (legacy/fake streams may omit it). */
    public boolean reliabilityKnown() {
        return reliableKnown;
    }

    @Override
    public long chunkLifecycleVersion(int blockX, int blockZ) {
        return lifecycleVersions.getOrDefault(chunkKey(blockX >> 4, blockZ >> 4), 0L);
    }

    @Override
    public Object worldIdentity() {
        return worldToken.isEmpty() ? null : worldToken;
    }

    @Override
    public String worldDimension() {
        return dimension.isEmpty() ? null : dimension;
    }

    @Override
    public boolean supportsChangeTracking() {
        return true;
    }

    @Override
    public List<BlockChange> changesSince(long sinceEnvironmentVersion) {
        if (resyncInProgress || historyInvalid || sinceEnvironmentVersion > environmentVersion) {
            return null;
        }
        if (!history.isEmpty() && sinceEnvironmentVersion < historyFloor) {
            return null;
        }
        if (history.isEmpty() && sinceEnvironmentVersion < historyFloor) {
            return null;
        }
        List<BlockChange> result = new ArrayList<>();
        for (BlockChange change : history) {
            if (change.version() > sinceEnvironmentVersion) {
                result.add(change);
            }
        }
        return List.copyOf(result);
    }

    @Override
    public ChangeRange changesBetween(long sinceVersion) {
        List<BlockChange> list = changesSince(sinceVersion);
        long now = environmentVersion();
        if (list == null) {
            return ChangeRange.incomplete(sinceVersion, now, "history unavailable or incomplete");
        }
        return new ChangeRange(sinceVersion, now, List.copyOf(list), true, "");
    }

    @Override
    public int minY() {
        return minY;
    }

    @Override
    public int maxY() {
        return maxY;
    }

    public long epoch() {
        return epoch;
    }

    /** Diagnostics: number of known shape entries. */
    public int shapeCount() {
        return shapes.size();
    }

    /** Diagnostics: number of chunks present in the model. */
    public int chunkCount() {
        return chunks.size();
    }

    /** Diagnostics: raw stateId at a block position, or null when not sampled. */
    /** Block id (e.g. minecraft:stone) for a stateId reported by shape_entry, or null. */
    public String blockId(int stateId) {
        return blockIds.get(stateId);
    }

    /** Block id at a block position from the latest snapshot/delta state, or null when unknown. */
    public String blockIdAt(int x, int y, int z) {
        Integer stateId = stateIdAt(x, y, z);
        return stateId == null ? null : blockIds.get(stateId);
    }

    public Integer stateIdAt(int x, int y, int z) {
        Chunk chunk = chunks.get(chunkKey(x >> 4, z >> 4));
        return chunk == null ? null : chunk.blocks.get(blockKey(x, y, z));
    }

    private static long chunkKey(int cx, int cz) {
        return ((long) cx << 32) ^ (cz & 0xffffffffL);
    }

    private static long blockKey(int x, int y, int z) {
        return ((long) (x & 0x3ffffff) << 38) | ((long) (y & 0xfff) << 26) | (z & 0x3ffffff);
    }
}
