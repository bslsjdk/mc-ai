package io.mcai.geopath;

import io.geopath3d.api.goal.GoalSpec;
import io.geopath3d.environment.SurfaceProperties;
import io.geopath3d.geometry.AABB;
import io.geopath3d.geometry.BoxShape;
import io.geopath3d.geometry.Shape3D;
import io.geopath3d.math.Vector3;
import io.geopath3d.runtime.NavigationExecutionController;
import io.geopath3d.runtime.WorldStateSource;
import io.mcai.bridge.protocol.PlayerState;

import java.util.List;
import org.junit.jupiter.api.Test;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertTrue;

class GeoPathNavigationSessionTest {
    private static class FlatWorld implements WorldStateSource {
        long env = 5;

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

        @Override public long environmentVersion() { return env; }
        @Override public long chunkVersion(int blockX, int blockZ) { return 1L; }
        @Override public boolean reliableChunkVersions() { return true; }
        @Override public long chunkLifecycleVersion(int blockX, int blockZ) { return 0L; }
        @Override public Object worldIdentity() { return "world-1"; }
        @Override public String worldDimension() { return "overworld"; }
        @Override public int minY() { return 60; }
        @Override public int maxY() { return 80; }
        @Override public boolean supportsChangeTracking() { return true; }
        @Override public ChangeRange changesBetween(long sinceVersion) {
            return new ChangeRange(sinceVersion, env, List.of(), true, "");
        }
    }

    private static final class ChurnWorld extends FlatWorld {
        int calls;
        boolean bumped;

        @Override public Shape3D collisionShapeAt(int blockX, int blockY, int blockZ) {
            if (!bumped && ++calls > 40) {
                bumped = true;
                env++;
            }
            return super.collisionShapeAt(blockX, blockY, blockZ);
        }
    }

    private static PlayerState player(double x, double y, double z) {
        return new PlayerState(1L, x, y, z, 0, 0, 0, 0f, 0f, true, true,
                0.6, 1.8, false, false, false, false, false, false, false, 1.62,
                Double.NaN, Double.NaN, Double.NaN, Double.NaN, Double.NaN, Double.NaN, Double.NaN);
    }

    private static PlayerState playerWithMotion(double x, double y, double z) {
        return new PlayerState(1L, x, y, z, 0, 0, 0, 0f, 0f, true, true,
                0.6, 1.8, false, false, false, false, false, false, false, 1.62,
                0.08, 0.6, 0.42, 0.1, 0.6, 0.02, 0.025999999);
    }

    @Test
    void restartsCollectionWhenWorldVersionMoves() throws Exception {
        ChurnWorld source = new ChurnWorld();
        GoalSpec goal = new GoalSpec.WorldPosition(new Vector3(2.5, 64.0, 0.5));
        GeoPathNavigationSession session = new GeoPathNavigationSession(source, goal,
                -4, 62, -4, 4, 66, 4, 32);
        GeoPathNavigationSession.Step step = null;
        for (int i = 0; i < 2000; i++) {
            step = session.tick(player(0.5, 64.0, 0.5), 100L + i, false);
            Thread.sleep(1);
            if (step.phase() == GeoPathNavigationSession.Phase.RUNNING) {
                break;
            }
            assertTrue(step.phase() == GeoPathNavigationSession.Phase.COLLECTING
                            || step.phase() == GeoPathNavigationSession.Phase.PLANNING,
                    "unexpected phase=" + step.phase() + " detail=" + step.detail());
        }
        assertEquals(GeoPathNavigationSession.Phase.RUNNING, step.phase(), "detail=" + session.detail());
        assertTrue(source.bumped, "test world must have moved its version");
    }

    @Test
    void collectsPlansAndRunsTheController() throws Exception {
        FlatWorld source = new FlatWorld();
        GoalSpec goal = new GoalSpec.WorldPosition(new Vector3(2.5, 64.0, 0.5));
        GeoPathNavigationSession session = new GeoPathNavigationSession(source, goal,
                -4, 62, -4, 4, 66, 4, 64);
        GeoPathNavigationSession.Step step = null;
        int ticks = 0;
        while (ticks < 2000) {
            step = session.tick(player(0.5, 64.0, 0.5), 100L + ticks, false);
            Thread.sleep(1);
            ticks++;
            if (step.phase() == GeoPathNavigationSession.Phase.RUNNING && step.output() != null) {
                break;
            }
        }
        assertNotNull(step);
        assertEquals(GeoPathNavigationSession.Phase.RUNNING, step.phase(), "detail=" + session.detail());
        assertNotNull(step.output());
        assertEquals(NavigationExecutionController.State.RUNNING, step.output().state());
        assertTrue(step.output().forward() > 0.0, "forward=" + step.output().forward());
        assertTrue(Float.isFinite(step.output().yawDegrees()));
        assertFalse(step.releaseInput());
        assertTrue(ticks > 1, "collection must be sliced, ticks=" + ticks);

        session.retry(new GoalSpec.WorldPosition(new Vector3(1.5, 64.0, 2.5)));
        GeoPathNavigationSession.Step retried = null;
        for (int i = 0; i < 2000; i++) {
            retried = session.tick(player(0.5, 64.0, 0.5), 5000L + i, false);
            Thread.sleep(1);
            if (retried.phase() == GeoPathNavigationSession.Phase.RUNNING && retried.output() != null) {
                break;
            }
        }
        assertEquals(GeoPathNavigationSession.Phase.RUNNING, retried.phase(), "detail=" + session.detail());
        assertNotNull(retried.output());
        assertTrue(retried.output().forward() > 0.0, "forward=" + retried.output().forward());

        session.reset(new GoalSpec.WorldPosition(new Vector3(2.5, 64.0, 0.5)));
        GeoPathNavigationSession.Step reset = null;
        for (int i = 0; i < 2000; i++) {
            reset = session.tick(player(0.5, 64.0, 0.5), 6000L + i, false);
            Thread.sleep(1);
            if (reset.phase() == GeoPathNavigationSession.Phase.RUNNING && reset.output() != null) {
                break;
            }
        }
        assertEquals(GeoPathNavigationSession.Phase.RUNNING, reset.phase(), "detail=" + session.detail());

        // Manual takeover must end in FAILED, never ARRIVED, and release input.
        GeoPathNavigationSession.Step takeover = session.tick(player(2.4, 64.0, 0.5), 9000L, true);
        assertEquals(GeoPathNavigationSession.Phase.FAILED, takeover.phase());
        assertTrue(takeover.detail().contains("manual takeover"), takeover.detail());
        assertTrue(takeover.releaseInput());
        assertTrue(session.controllerState() == NavigationExecutionController.State.FAILED
                || session.controllerState() == NavigationExecutionController.State.STOPPED,
                "controller must be terminal-not-arrived, was " + session.controllerState());
    }

    @Test
    void modePlanningCarriesSprintAndSneakOutputFlags() throws Exception {
        for (io.geopath3d.api.MovementMode mode : new io.geopath3d.api.MovementMode[]{
                io.geopath3d.api.MovementMode.SPRINT, io.geopath3d.api.MovementMode.SNEAK}) {
            FlatWorld source = new FlatWorld();
            GoalSpec goal = new GoalSpec.WorldPosition(new Vector3(3.5, 64.0, 0.5));
            GeoPathNavigationSession session = new GeoPathNavigationSession(source, goal,
                    -4, 62, -4, 4, 66, 4, 64, mode);
            GeoPathNavigationSession.Step step = null;
            boolean sawFlag = false;
            int ticks = 0;
            while (ticks++ < 3000) {
                step = session.tick(playerWithMotion(0.5, 64.0, 0.5), 100L + ticks, false);
                Thread.sleep(1);
                if (step.phase() == GeoPathNavigationSession.Phase.RUNNING && step.output() != null) {
                    if (mode == io.geopath3d.api.MovementMode.SPRINT && step.output().sprint()) sawFlag = true;
                    if (mode == io.geopath3d.api.MovementMode.SNEAK && step.output().sneak()) sawFlag = true;
                    if (sawFlag) break;
                }
                if (step.phase() == GeoPathNavigationSession.Phase.FAILED) {
                    throw new AssertionError("mode " + mode + " planning/execution failed: " + step.detail());
                }
            }
            assertNotNull(step);
            assertTrue(sawFlag, "mode " + mode + " output did not carry flag; phase=" + step.phase()
                    + " detail=" + step.detail());
            session.release();
        }
    }

    @Test
    void motionParametersCarrySprintAndSneakDefaultsFromEngine() {
        PlayerState state = new PlayerState(2L, 0.5, 64.0, 0.5, 0.0, 0.0, 0.0, 0f, 0f, true, true,
                0.6, 1.8, false, false, false, false, false, false, false, 1.62,
                0.08, 0.6, 0.42, 0.1, 0.6, 0.02, 0.025999999);
        io.geopath3d.action.MotionParameters motion = GeoPathNavigationSession.motionFrom(state);
        assertNotNull(motion);
        assertEquals(1.3, motion.sprintGroundSpeedFactor());
        assertEquals(0.3, motion.sneakGroundSpeedFactor());
        assertEquals(0.05, motion.sneakEdgeBackOff());
    }
}
