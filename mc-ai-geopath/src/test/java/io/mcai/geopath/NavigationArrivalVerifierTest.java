package io.mcai.geopath;

import io.geopath3d.environment.SurfaceProperties;
import io.geopath3d.geometry.AABB;
import io.geopath3d.geometry.BoxShape;
import io.geopath3d.geometry.Shape3D;
import io.geopath3d.runtime.NavigationExecutionController;
import io.geopath3d.runtime.WorldStateSource;
import io.mcai.bridge.protocol.PlayerState;
import org.junit.jupiter.api.Test;

import java.util.List;

import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

class NavigationArrivalVerifierTest {
    private static final class FlatWorld implements WorldStateSource {
        @Override public ChunkState chunkState(int blockX, int blockZ) { return ChunkState.LOADED; }

        @Override public Shape3D collisionShapeAt(int blockX, int blockY, int blockZ) {
            if (blockY == 63 && blockX >= -8 && blockX <= 8 && blockZ >= -8 && blockZ <= 8) {
                return new BoxShape(AABB.of(blockX, 63, blockZ, blockX + 1, 64, blockZ + 1));
            }
            return null;
        }

        @Override public SurfaceProperties surfacePropertiesAt(int blockX, int blockY, int blockZ) {
            return SurfaceProperties.defaultSurface();
        }

        @Override public long environmentVersion() { return 5; }
        @Override public long chunkVersion(int blockX, int blockZ) { return 1L; }
        @Override public boolean reliableChunkVersions() { return true; }
        @Override public long chunkLifecycleVersion(int blockX, int blockZ) { return 0L; }
        @Override public Object worldIdentity() { return "world-1"; }
        @Override public String worldDimension() { return "overworld"; }
        @Override public int minY() { return 60; }
        @Override public int maxY() { return 80; }
        @Override public boolean supportsChangeTracking() { return true; }
        @Override public ChangeRange changesBetween(long sinceVersion) {
            return new ChangeRange(sinceVersion, 5, List.of(), true, "");
        }
    }

    private static PlayerState player(double x, double y, double z, boolean onGround) {
        return new PlayerState(1L, x, y, z, 0, 0, 0, 0f, 0f, onGround, true,
                0.6, 1.8, false, false, false, false, false, false, false, 1.62,
                Double.NaN, Double.NaN, Double.NaN, Double.NaN, Double.NaN, Double.NaN, Double.NaN);
    }

    @Test
    void runningControllerWithinProbeToleranceIsNotAccepted() {
        // Reproduces the old probe risk: 0.55 blocks from the goal while controller is RUNNING.
        NavigationArrivalVerifier.Verdict verdict = NavigationArrivalVerifier.verify(
                GeoPathNavigationSession.Phase.RUNNING, NavigationExecutionController.State.RUNNING,
                player(1.95, 64.0, 0.5, true), 2.5, 64.0, 0.5, true, new FlatWorld());
        assertFalse(verdict.accepted(), "probe must not declare arrival while controller is RUNNING");
        assertTrue(verdict.reason().contains("session phase") || verdict.reason().contains("controller state"));
    }

    @Test
    void failedOrStaleNearGoalIsNotAccepted() {
        NavigationArrivalVerifier.Verdict failed = NavigationArrivalVerifier.verify(
                GeoPathNavigationSession.Phase.FAILED, NavigationExecutionController.State.FAILED,
                player(2.4, 64.0, 0.5, true), 2.5, 64.0, 0.5, true, new FlatWorld());
        assertFalse(failed.accepted());
        NavigationArrivalVerifier.Verdict stale = NavigationArrivalVerifier.verify(
                GeoPathNavigationSession.Phase.STALE, NavigationExecutionController.State.STALE,
                player(2.4, 64.0, 0.5, true), 2.5, 64.0, 0.5, true, new FlatWorld());
        assertFalse(stale.accepted());
    }

    @Test
    void acceptedOnlyWithTerminalArrivedAndAllConditions() {
        FlatWorld world = new FlatWorld();
        NavigationArrivalVerifier.Verdict ok = NavigationArrivalVerifier.verify(
                GeoPathNavigationSession.Phase.ARRIVED, NavigationExecutionController.State.ARRIVED,
                player(2.4, 64.0, 0.5, true), 2.5, 64.0, 0.5, true, world);
        assertTrue(ok.accepted(), ok.reason());

        assertFalse(NavigationArrivalVerifier.verify(
                GeoPathNavigationSession.Phase.ARRIVED, NavigationExecutionController.State.ARRIVED,
                player(2.4, 64.0, 0.5, true), 2.5, 64.0, 0.5, false, world).accepted(), "input still held");
        assertFalse(NavigationArrivalVerifier.verify(
                GeoPathNavigationSession.Phase.ARRIVED, NavigationExecutionController.State.ARRIVED,
                player(3.2, 64.0, 0.5, true), 2.5, 64.0, 0.5, true, world).accepted(), "horizontal too far");
        assertFalse(NavigationArrivalVerifier.verify(
                GeoPathNavigationSession.Phase.ARRIVED, NavigationExecutionController.State.ARRIVED,
                player(2.4, 64.6, 0.5, true), 2.5, 64.0, 0.5, true, world).accepted(), "vertical too far");
        assertFalse(NavigationArrivalVerifier.verify(
                GeoPathNavigationSession.Phase.ARRIVED, NavigationExecutionController.State.ARRIVED,
                player(2.4, 64.0, 0.5, false), 2.5, 64.0, 0.5, true, world).accepted(), "not grounded");
        assertFalse(NavigationArrivalVerifier.verify(
                GeoPathNavigationSession.Phase.ARRIVED, NavigationExecutionController.State.ARRIVED,
                player(2.4, 66.0, 0.5, true), 2.5, 66.0, 0.5, true, world).accepted(), "no ground support");
    }
}
