package io.mcai.geopath;

import io.geopath3d.environment.SurfaceProperties;
import io.geopath3d.geometry.AABB;
import io.geopath3d.geometry.BoxShape;
import io.geopath3d.geometry.Shape3D;
import io.geopath3d.math.Vector3;
import io.geopath3d.runtime.PlayerState;
import io.geopath3d.runtime.WorldStateSource;
import org.junit.jupiter.api.Test;

import java.util.List;

import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

/** Regression tests for pinning a replanned terminal waypoint to the resolved goal. */
class GeoPathGoalPinTest {
    private static final class FakeWorld implements WorldStateSource {
        long env = 5;
        boolean ground = true;
        boolean wallAtGoal = false;
        boolean wallMidSegment = false;

        @Override public ChunkState chunkState(int blockX, int blockZ) { return ChunkState.LOADED; }

        @Override public Shape3D collisionShapeAt(int blockX, int blockY, int blockZ) {
            if (blockY == 63 && ground) {
                return new BoxShape(AABB.of(blockX, 63, blockZ, blockX + 1, 64, blockZ + 1));
            }
            if (wallAtGoal && blockX == 2 && blockY == 64 && blockZ == 0) {
                return new BoxShape(AABB.of(2, 64, 0, 3, 65, 1));
            }
            if (wallMidSegment && blockX == 1 && blockY == 64 && blockZ == 0) {
                return new BoxShape(AABB.of(1, 64, 0, 2, 65, 1));
            }
            return null;
        }

        @Override public SurfaceProperties surfacePropertiesAt(int x, int y, int z) {
            return SurfaceProperties.defaultSurface();
        }
        @Override public long environmentVersion() { return env; }
        @Override public long chunkVersion(int x, int z) { return 1L; }
        @Override public boolean reliableChunkVersions() { return true; }
        @Override public long chunkLifecycleVersion(int x, int z) { return 0L; }
        @Override public Object worldIdentity() { return "w"; }
        @Override public String worldDimension() { return "overworld"; }
        @Override public int minY() { return 60; }
        @Override public int maxY() { return 80; }
        @Override public boolean supportsChangeTracking() { return true; }
        @Override public ChangeRange changesBetween(long since) {
            return new ChangeRange(since, env, List.of(), true, "");
        }
    }

    private static PlayerState player(double x, double y, double z) {
        return PlayerState.ofMinecraftFeet(x, y, z, 0.6, 1.8, true, false, false, false, false, false);
    }

    @Test
    void pinsOnlySupportedCollisionFreeGoalAndSegment() {
        FakeWorld world = new FakeWorld();
        Vector3 previous = new Vector3(0.5, 64.0, 0.5);
        Vector3 goal = new Vector3(2.5, 64.0, 0.5);
        assertTrue(GeoPathNavigationSession.goalPinSafe(world, player(0.5, 64.0, 0.5), previous, goal),
                "flat supported clear goal must be safe to pin");

        world.wallAtGoal = true;
        assertFalse(GeoPathNavigationSession.goalPinSafe(world, player(0.5, 64.0, 0.5), previous, goal),
                "goal inside a wall must not be pinned");
        world.wallAtGoal = false;

        world.wallMidSegment = true;
        assertFalse(GeoPathNavigationSession.goalPinSafe(world, player(0.5, 64.0, 0.5), previous, goal),
                "colliding segment must not be pinned");
        world.wallMidSegment = false;

        world.ground = false;
        assertFalse(GeoPathNavigationSession.goalPinSafe(world, player(0.5, 64.0, 0.5), previous, goal),
                "unsupported/floating goal must not be pinned");
    }
}
