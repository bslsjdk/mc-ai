package io.mcai.geopath;

import io.geopath3d.api.goal.GoalSpec;
import io.geopath3d.environment.SurfaceProperties;
import io.geopath3d.geometry.AABB;
import io.geopath3d.geometry.BoxShape;
import io.geopath3d.geometry.Shape3D;
import io.geopath3d.math.Vector3;
import io.geopath3d.geometry.BoxShape;
import io.geopath3d.runtime.EntityObservation;
import io.geopath3d.runtime.NavigationExecutionController;
import io.geopath3d.runtime.WorldStateSource;
import io.mcai.bridge.protocol.PlayerState;

import java.util.List;
import java.util.Map;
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

    private static final class ThreadTrackingWorld extends FlatWorld {
        final java.util.Set<String> readerThreads = java.util.concurrent.ConcurrentHashMap.newKeySet();

        @Override public Shape3D collisionShapeAt(int blockX, int blockY, int blockZ) {
            readerThreads.add(Thread.currentThread().getName());
            return super.collisionShapeAt(blockX, blockY, blockZ);
        }

        @Override public SurfaceProperties surfacePropertiesAt(int blockX, int blockY, int blockZ) {
            readerThreads.add(Thread.currentThread().getName());
            return super.surfacePropertiesAt(blockX, blockY, blockZ);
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

    private static EntityObservation unknownEntity(long id, double x, double z, long observedTick) {
        return new EntityObservation(id, "minecraft:zombie",
                new BoxShape(AABB.of(-0.3, 0, -0.3, 0.3, 1.95, 0.3)),
                new Vector3(x, 64.0, z), new Vector3(0, 0, 0),
                observedTick, "world-1", "overworld", observedTick + 600, Double.NaN);
    }

    @Test
    void modePlanningFeedsEntityObstaclesToTemporalPlanner() throws Exception {
        FlatWorld source = new FlatWorld();
        GoalSpec goal = new GoalSpec.WorldPosition(new Vector3(3.5, 64.0, 0.5));
        GeoPathNavigationSession session = new GeoPathNavigationSession(source, goal,
                -4, 62, -4, 4, 66, 4, 64, io.geopath3d.api.MovementMode.SPRINT);
        // A wall of UNKNOWN-motion entities blocks the corridor; the mode planner must see the
        // dynamic obstacles and refuse to plan through them (before this wiring it used List.of()).
        Map<Long, EntityObservation> wall = new java.util.HashMap<>();
        long id = 1;
        for (double z = -4.5; z <= 4.5; z += 0.75) {
            wall.put(id, unknownEntity(id, 2.0, z, 100L));
            id++;
        }
        session.setEntities(wall);
        GeoPathNavigationSession.Step step = null;
        for (int i = 0; i < 3000; i++) {
            step = session.tick(playerWithMotion(0.5, 64.0, 0.5), 100L + i, false);
            Thread.sleep(1);
            if (step.phase() == GeoPathNavigationSession.Phase.FAILED) break;
            if (step.phase() == GeoPathNavigationSession.Phase.RUNNING) break;
        }
        assertNotNull(step);
        assertEquals(GeoPathNavigationSession.Phase.FAILED, step.phase(),
                "UNKNOWN dynamic wall must be passed to the mode planner; detail=" + session.detail());
        assertTrue(session.detail().contains("mode planning SPRINT failed"), session.detail());
    }

    @Test
    void runningModeActionChecksDynamicMonitor() throws Exception {
        FlatWorld source = new FlatWorld();
        GoalSpec goal = new GoalSpec.WorldPosition(new Vector3(3.5, 64.0, 0.5));
        GeoPathNavigationSession session = new GeoPathNavigationSession(source, goal,
                -4, 62, -4, 4, 66, 4, 64, io.geopath3d.api.MovementMode.SPRINT);
        GeoPathNavigationSession.Step step = null;
        int ticks = 0;
        while (ticks++ < 3000) {
            step = session.tick(playerWithMotion(0.5, 64.0, 0.5), 100L + ticks, false);
            Thread.sleep(1);
            if (step.phase() == GeoPathNavigationSession.Phase.RUNNING && step.output() != null) break;
            if (step.phase() == GeoPathNavigationSession.Phase.FAILED) {
                throw new AssertionError("mode planning failed: " + session.detail());
            }
        }
        assertNotNull(step);
        assertEquals(GeoPathNavigationSession.Phase.RUNNING, step.phase(), session.detail());
        // Insert an entity on the running action; the next tick must flag dynamic risk and enter
        // recovery instead of continuing the stale action.
        session.setEntities(Map.of(1L, unknownEntity(1L, 1.5, 0.5, 100L)));
        GeoPathNavigationSession.Step risk = null;
        for (int i = 0; i < 50; i++) {
            risk = session.tick(playerWithMotion(0.5, 64.0, 0.5), 200L + i, false);
            Thread.sleep(1);
            if (risk.phase() == GeoPathNavigationSession.Phase.RECOVERING) break;
        }
        assertNotNull(risk);
        assertEquals(GeoPathNavigationSession.Phase.RECOVERING, risk.phase(), "detail=" + session.detail());
        assertTrue(session.detail().contains("dynamic risk"), session.detail());
        assertTrue(risk.releaseInput(), "dynamic risk recovery must release sprint/sneak input");
        session.release();
    }

    @Test
    void defaultSessionAllowsDeclaredModesAndRejectsUndeclaredSwimClimb() throws Exception {
        io.geopath3d.api.Capabilities caps = new io.geopath3d.api.GeoPath3D().capabilities();
        assertTrue(caps.supportedMovementModes().contains(io.geopath3d.api.MovementMode.SPRINT));
        assertTrue(caps.supportedMovementModes().contains(io.geopath3d.api.MovementMode.SNEAK));
        assertFalse(caps.supportedMovementModes().contains(io.geopath3d.api.MovementMode.SWIM));
        assertFalse(caps.supportedMovementModes().contains(io.geopath3d.api.MovementMode.CLIMB));
        for (io.geopath3d.api.MovementMode mode : new io.geopath3d.api.MovementMode[]{
                io.geopath3d.api.MovementMode.SPRINT, io.geopath3d.api.MovementMode.SNEAK}) {
            FlatWorld source = new FlatWorld();
            GoalSpec goal = new GoalSpec.WorldPosition(new Vector3(3.5, 64.0, 0.5));
            GeoPathNavigationSession session = new GeoPathNavigationSession(source, goal,
                    -4, 62, -4, 4, 66, 4, 64, mode);
            GeoPathNavigationSession.Step step = null;
            boolean running = false;
            for (int i = 0; i < 500 && !running; i++) {
                step = session.tick(playerWithMotion(0.5, 64.0, 0.5), 100L + i, false);
                Thread.sleep(1);
                running = step.phase() == GeoPathNavigationSession.Phase.RUNNING && step.output() != null;
                if (step.phase() == GeoPathNavigationSession.Phase.FAILED) {
                    throw new AssertionError("declared mode " + mode + " was rejected: " + session.detail());
                }
            }
            assertTrue(running, "declared mode " + mode + " never reached RUNNING: " + session.detail());
            session.release();
        }
        for (io.geopath3d.api.MovementMode mode : new io.geopath3d.api.MovementMode[]{
                io.geopath3d.api.MovementMode.SWIM, io.geopath3d.api.MovementMode.CLIMB}) {
            FlatWorld source = new FlatWorld();
            GoalSpec goal = new GoalSpec.WorldPosition(new Vector3(3.5, 64.0, 0.5));
            GeoPathNavigationSession session = new GeoPathNavigationSession(source, goal,
                    -4, 62, -4, 4, 66, 4, 64, mode);
            GeoPathNavigationSession.Step step = null;
            for (int i = 0; i < 300; i++) {
                step = session.tick(playerWithMotion(0.5, 64.0, 0.5), 100L + i, false);
                if (step.phase() == GeoPathNavigationSession.Phase.FAILED) break;
            }
            assertEquals(GeoPathNavigationSession.Phase.FAILED, step.phase(),
                    "undeclared mode " + mode + " must be gated: " + session.detail());
            assertTrue(session.detail().contains("not supported by capabilities"), session.detail());
            session.release();
        }
    }

    @Test
    void facadeModeBuilderAcceptsSprintSneakAndRejectsSwimClimb() throws Exception {
        FlatWorld source = new FlatWorld();
        io.geopath3d.runtime.IncrementalSnapshotCollector collector =
                new io.geopath3d.runtime.IncrementalSnapshotCollector(source, "world-1", "overworld",
                        -4, 62, -4, 4, 66, 4, 4096);
        while (!collector.isComplete()) collector.collectSlice(4096);
        io.geopath3d.environment.EnvironmentSnapshot env = collector.build().snapshot();
        io.geopath3d.action.MotionParameters motion = io.geopath3d.action.MotionParameters.minecraftDefaults();
        io.geopath3d.api.GeoPath3D api = new io.geopath3d.api.GeoPath3D();
        for (io.geopath3d.api.MovementMode mode : new io.geopath3d.api.MovementMode[]{
                io.geopath3d.api.MovementMode.SPRINT, io.geopath3d.api.MovementMode.SNEAK}) {
            io.geopath3d.runtime.PlayerState state = io.geopath3d.runtime.PlayerState.ofMinecraftFeet(
                    0.5, 64.0, 0.5, 0.6, mode == io.geopath3d.api.MovementMode.SNEAK ? 1.5 : 1.8,
                    true, false, false, false, false, false);
            io.geopath3d.movement.MovementProfile profile = io.geopath3d.runtime.MinecraftPlayerProfiles
                    .fromStateForMode(state, motion, new io.geopath3d.action.SnapshotMotionQuery(env),
                            env.hasSurfaceProperties(), mode);
            io.geopath3d.api.PlannerRequest req = api.request()
                    .start(new Vector3(0.5, 64.0, 0.5)).goal(new Vector3(3.5, 64.0, 0.5))
                    .profile(profile).environment(env).mode(mode).build();
            assertEquals(mode, req.mode());
            io.geopath3d.planning.PathResult result = api.plan(req);
            assertNotNull(result.path(), "facade mode " + mode + " failed: " + result.status() + " " + result.diagnostics());
            assertTrue(result.status() == io.geopath3d.planning.PathStatus.SUCCESS
                    || result.status() == io.geopath3d.planning.PathStatus.PARTIAL, result.status().name());
        }
        io.geopath3d.runtime.PlayerState walkState = io.geopath3d.runtime.PlayerState.ofMinecraftFeet(
                0.5, 64.0, 0.5, 0.6, 1.8, true, false, false, false, false, false);
        io.geopath3d.movement.MovementProfile walkProfile = io.geopath3d.runtime.MinecraftPlayerProfiles
                .fromStateForMode(walkState, motion, new io.geopath3d.action.SnapshotMotionQuery(env),
                        env.hasSurfaceProperties(), io.geopath3d.api.MovementMode.WALK);
        for (io.geopath3d.api.MovementMode mode : new io.geopath3d.api.MovementMode[]{
                io.geopath3d.api.MovementMode.SWIM, io.geopath3d.api.MovementMode.CLIMB}) {
            org.junit.jupiter.api.Assertions.assertThrows(IllegalArgumentException.class, () -> api.request()
                    .start(new Vector3(0.5, 64.0, 0.5)).goal(new Vector3(3.5, 64.0, 0.5))
                    .profile(walkProfile).environment(env).mode(mode).build());
        }
    }

    @Test
    void walkOutputNeverCarriesModeFlagsAndCapabilitiesDeclareModes() throws Exception {
        io.geopath3d.api.Capabilities caps = new io.geopath3d.api.GeoPath3D().capabilities();
        assertTrue(caps.supportedMovementModes().contains(io.geopath3d.api.MovementMode.SPRINT));
        assertTrue(caps.supportedMovementModes().contains(io.geopath3d.api.MovementMode.SNEAK));
        assertFalse(caps.supportedMovementModes().contains(io.geopath3d.api.MovementMode.SWIM));
        assertFalse(caps.supportedMovementModes().contains(io.geopath3d.api.MovementMode.CLIMB));
        FlatWorld source = new FlatWorld();
        GoalSpec goal = new GoalSpec.WorldPosition(new Vector3(2.5, 64.0, 0.5));
        GeoPathNavigationSession session = new GeoPathNavigationSession(source, goal,
                -4, 62, -4, 4, 66, 4, 64);
        GeoPathNavigationSession.Step step = null;
        int running = 0;
        for (int i = 0; i < 2000 && running < 3; i++) {
            step = session.tick(player(0.5, 64.0, 0.5), 100L + i, false);
            Thread.sleep(1);
            if (step.phase() == GeoPathNavigationSession.Phase.RUNNING && step.output() != null) {
                running++;
                assertFalse(step.output().sprint(), "WALK output must not carry sprint");
                assertFalse(step.output().sneak(), "WALK output must not carry sneak");
            }
            if (step.phase() == GeoPathNavigationSession.Phase.FAILED) {
                throw new AssertionError("WALK planning failed: " + session.detail());
            }
        }
        assertTrue(running > 0, "WALK session never reached RUNNING: " + session.detail());
        session.release();
    }

    @Test
    void backgroundModePlanningReadsOnlyTheImmutableSnapshot() throws Exception {
        ThreadTrackingWorld source = new ThreadTrackingWorld();
        GoalSpec goal = new GoalSpec.WorldPosition(new Vector3(3.5, 64.0, 0.5));
        GeoPathNavigationSession session = new GeoPathNavigationSession(source, goal,
                -4, 62, -4, 4, 66, 4, 64, io.geopath3d.api.MovementMode.SPRINT);
        EntityObservation farEntity = new EntityObservation(1L, "minecraft:zombie",
                new BoxShape(AABB.of(-0.3, 0, -0.3, 0.3, 1.95, 0.3)),
                new Vector3(3.0, 64.0, 3.0), new Vector3(0, 0, 0),
                100L, "world-1", "overworld", 700L, 0.0);
        session.setEntities(Map.of(1L, farEntity));
        GeoPathNavigationSession.Step step = null;
        for (int i = 0; i < 3000; i++) {
            step = session.tick(playerWithMotion(0.5, 64.0, 0.5), 100L + i, false);
            Thread.sleep(1);
            if (step.phase() == GeoPathNavigationSession.Phase.RUNNING && step.output() != null) break;
            if (step.phase() == GeoPathNavigationSession.Phase.FAILED) {
                throw new AssertionError("mode planning failed: " + session.detail());
            }
        }
        assertNotNull(step);
        assertEquals(GeoPathNavigationSession.Phase.RUNNING, step.phase(), session.detail());
        session.release();
        assertEquals(java.util.Set.of(Thread.currentThread().getName()), source.readerThreads,
                "the background planner must only read the immutable EnvironmentSnapshot");
    }
}
