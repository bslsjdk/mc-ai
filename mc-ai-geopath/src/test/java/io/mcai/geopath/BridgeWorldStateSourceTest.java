package io.mcai.geopath;

import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import io.geopath3d.environment.SurfaceProperties;
import io.geopath3d.geometry.Shape3D;
import io.geopath3d.runtime.WorldStateSource;
import org.junit.jupiter.api.Test;

import java.util.List;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertTrue;

class BridgeWorldStateSourceTest {
    private static JsonObject json(String text) {
        return JsonParser.parseString(text).getAsJsonObject();
    }

    private static BridgeWorldStateSource loadedSource() {
        BridgeWorldStateSource source = new BridgeWorldStateSource();
        source.apply(json("""
                {"type":"world_state","worldToken":"w-1","dimension":"minecraft:overworld","minY":-64,"maxY":319,
                 "environmentVersion":10,"epoch":1,"reliableChunkVersions":true}
                """));
        source.apply(json("""
                {"type":"shape_entry","stateId":1,"air":false,"blockId":"minecraft:stone",
                 "boxes":[[0,0,0,1,1,1],[0.0,1.0,0.0,0.25,1.5,0.25]],
                 "surface":{"known":true,"slipperiness":0.6,"velocityMultiplier":1.0,"jumpVelocityMultiplier":1.0,"stepHeight":0.0}}
                """));
        source.apply(json("""
                {"type":"shape_entry","stateId":2,"air":true,"blockId":"minecraft:air","boxes":[],
                 "surface":{"known":true,"slipperiness":0.6,"velocityMultiplier":1.0,"jumpVelocityMultiplier":1.0,"stepHeight":0.0}}
                """));
        // 2x2x2 region at (0,63,0): (0,63,0) and (1,63,0) are stone (1), the rest air (2)
        source.apply(json("""
                {"type":"blocks_snapshot","requestId":"r","minX":0,"minY":63,"minZ":0,"sizeX":2,"sizeY":2,"sizeZ":2,
                 "order":"x-fastest,z,y","environmentVersion":10,"epoch":1,"reliable":true,"droppedOutbound":0,
                 "chunkVersions":[{"chunkX":0,"chunkZ":0,"chunkVersion":5,"chunkLifecycleVersion":2}],
                 "states":[1,1,2,2,2,2,2,2]}
                """));
        return source;
    }

    @Test
    void blockIdsFollowShapeEntries() {
        BridgeWorldStateSource source = loadedSource();
        assertEquals("minecraft:stone", source.blockId(1));
        assertEquals("minecraft:air", source.blockId(2));
        assertEquals("minecraft:stone", source.blockIdAt(1, 63, 0));
        assertEquals("minecraft:air", source.blockIdAt(0, 64, 0));
        assertNull(source.blockIdAt(5, 5, 5));
        assertNull(source.blockId(99));
    }

    @Test
    void snapshotProvidesLoadedChunkShapesAndSurface() {
        BridgeWorldStateSource source = loadedSource();
        assertEquals(WorldStateSource.ChunkState.LOADED, source.chunkState(0, 0));
        assertEquals(WorldStateSource.ChunkState.UNLOADED, source.chunkState(100, 100));
        Shape3D shape = source.collisionShapeAt(1, 63, 0);
        assertNotNull(shape);
        assertNotNull(shape.localBounds());
        assertEquals(1.0, shape.localBounds().sizeX(), 1e-9);
        assertNull(source.collisionShapeAt(0, 64, 0), "air has no collision");
        SurfaceProperties surface = source.surfacePropertiesAt(0, 63, 0);
        assertTrue(surface.known());
        assertEquals(0.6, surface.slipperiness(), 1e-9);
        assertEquals("w-1", source.worldIdentity());
        assertEquals("minecraft:overworld", source.worldDimension());
        assertEquals(-64, source.minY());
        assertEquals(319, source.maxY());
        assertEquals(5, source.chunkVersion(0, 0));
        assertEquals(2, source.chunkLifecycleVersion(0, 0));
        assertTrue(source.reliableChunkVersions());
    }

    @Test
    void blockDeltaBumpsChunkAndNeighbourVersionsWithCompleteHistory() {
        BridgeWorldStateSource source = loadedSource();
        source.apply(json("""
                {"type":"block_delta","seq":1,"tick":50,"worldToken":"w-1","environmentVersion":11,"epoch":1,
                 "chunkVersion":6,"chunkLifecycleVersion":2,"chunkX":0,"chunkZ":0,"stateId":2,"kind":"block_update",
                 "reliable":true,"droppedOutbound":0,"pos":[0,63,0]}
                """));
        assertEquals(11, source.environmentVersion());
        assertEquals(6, source.chunkVersion(0, 0));
        assertEquals(1, source.chunkVersion(16, 0), "neighbour chunk version bumped");
        assertEquals(1, source.chunkVersion(-16, 16), "diagonal neighbour chunk version bumped");
        assertNull(source.collisionShapeAt(0, 63, 0), "block replaced by air");
        WorldStateSource.ChangeRange range = source.changesBetween(10);
        assertTrue(range.complete());
        assertEquals(11, range.toVersion());
        assertEquals(1, range.changes().size());
        WorldStateSource.BlockChange change = range.changes().get(0);
        assertEquals(11, change.version());
        assertEquals(-1, change.minX());
        assertEquals(1, change.maxX());
        assertEquals(62, change.minY());
        assertEquals(64, change.maxY());
        assertTrue(source.changesSince(11).isEmpty());
        assertNull(source.changesSince(9), "versions before the snapshot baseline are unavailable");
    }

    @Test
    void chunkEventMarksUpdatingUntilSnapshotAndRecordsWholeColumn() {
        BridgeWorldStateSource source = loadedSource();
        source.apply(json("""
                {"type":"chunk_event","seq":1,"tick":51,"worldToken":"w-1","kind":"load","chunkX":0,"chunkZ":0,
                 "chunkLifecycleVersion":3,"chunkVersion":5,"environmentVersion":12,"epoch":1,"reliable":true,"droppedOutbound":0}
                """));
        assertEquals(WorldStateSource.ChunkState.UPDATING, source.chunkState(0, 0));
        assertEquals(3, source.chunkLifecycleVersion(0, 0));
        WorldStateSource.ChangeRange range = source.changesBetween(10);
        assertTrue(range.complete());
        WorldStateSource.BlockChange change = range.changes().get(0);
        assertEquals(0, change.minX());
        assertEquals(15, change.maxX());
        assertEquals(-64, change.minY());
        assertEquals(319, change.maxY());
        assertEquals("chunk_load", change.kind());
        source.apply(json("""
                {"type":"blocks_snapshot","requestId":"r2","minX":0,"minY":63,"minZ":0,"sizeX":1,"sizeY":1,"sizeZ":1,
                 "order":"x-fastest,z,y","environmentVersion":12,"epoch":1,"reliable":true,"droppedOutbound":0,
                 "chunkVersions":[{"chunkX":0,"chunkZ":0,"chunkVersion":5,"chunkLifecycleVersion":3}],
                 "states":[1]}
                """));
        assertEquals(WorldStateSource.ChunkState.LOADED, source.chunkState(0, 0));
        source.apply(json("""
                {"type":"chunk_event","seq":2,"tick":52,"worldToken":"w-1","kind":"unload","chunkX":0,"chunkZ":0,
                 "chunkLifecycleVersion":4,"chunkVersion":5,"environmentVersion":13,"epoch":1,"reliable":true,"droppedOutbound":0}
                """));
        assertEquals(WorldStateSource.ChunkState.UNLOADED, source.chunkState(0, 0));
        assertNull(source.collisionShapeAt(0, 63, 0));
    }

    @Test
    void seqGapMakesHistoryIncompleteUntilResync() {
        BridgeWorldStateSource source = loadedSource();
        source.apply(json("""
                {"type":"block_delta","seq":5,"tick":50,"worldToken":"w-1","environmentVersion":11,"epoch":1,
                 "chunkVersion":6,"chunkLifecycleVersion":2,"chunkX":0,"chunkZ":0,"stateId":2,"kind":"block_update",
                 "reliable":true,"droppedOutbound":0,"pos":[0,63,0]}
                """));
        source.apply(json("""
                {"type":"block_delta","seq":7,"tick":51,"worldToken":"w-1","environmentVersion":12,"epoch":1,
                 "chunkVersion":7,"chunkLifecycleVersion":2,"chunkX":0,"chunkZ":0,"stateId":1,"kind":"block_update",
                 "reliable":true,"droppedOutbound":0,"pos":[0,63,0]}
                """));
        assertFalse(source.reliableChunkVersions());
        assertNull(source.changesSince(10), "gap makes history unavailable");
        assertFalse(source.changesBetween(10).complete());
        source.apply(json("""
                {"type":"resync_begin","requestId":"r","epoch":2,"worldToken":"w-1","environmentVersion":13,"tick":52,"reliable":false}
                """));
        assertFalse(source.reliableChunkVersions());
        assertNull(source.changesSince(10));
        source.apply(json("""
                {"type":"resync_end","requestId":"r","epoch":2,"worldToken":"w-1","environmentVersion":13,"tick":52,
                 "reliable":true,"droppedOutbound":0}
                """));
        assertTrue(source.reliableChunkVersions());
        assertNull(source.changesSince(10), "old baseline stays incomplete after resync");
        WorldStateSource.ChangeRange after = source.changesBetween(13);
        assertTrue(after.complete());
        assertTrue(after.changes().isEmpty());
    }

    @Test
    void unknownSurfaceIsReportedAsUnknown() {
        BridgeWorldStateSource source = new BridgeWorldStateSource();
        source.apply(json("""
                {"type":"world_state","worldToken":"w-2","dimension":"minecraft:overworld","minY":-64,"maxY":319,
                 "environmentVersion":1,"epoch":1,"reliableChunkVersions":true}
                """));
        source.apply(json("""
                {"type":"shape_entry","stateId":1,"air":false,"boxes":[[0,0,0,1,1,1]],"surface":{"known":false}}
                """));
        source.apply(json("""
                {"type":"blocks_snapshot","requestId":"r","minX":0,"minY":0,"minZ":0,"sizeX":1,"sizeY":1,"sizeZ":1,
                 "order":"x-fastest,z,y","environmentVersion":1,"epoch":1,"reliable":true,"droppedOutbound":0,
                 "chunkVersions":[{"chunkX":0,"chunkZ":0,"chunkVersion":1,"chunkLifecycleVersion":1}],"states":[1]}
                """));
        assertEquals(SurfaceProperties.UNKNOWN, source.surfacePropertiesAt(0, 0, 0));
    }
}
