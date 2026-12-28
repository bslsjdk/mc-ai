package io.mcai.geopath;

import io.geopath3d.action.MotionParameters;
import io.geopath3d.environment.SurfaceProperties;
import io.geopath3d.geometry.AABB;
import io.geopath3d.geometry.BoxShape;
import io.geopath3d.geometry.Shape3D;
import io.geopath3d.math.Vector3;
import io.geopath3d.runtime.DynamicRevision;
import io.geopath3d.runtime.PlanScheduleGate;
import io.geopath3d.runtime.PlayerState;
import io.geopath3d.runtime.RecoverySession;
import io.geopath3d.runtime.WorldStateSource;
import org.junit.jupiter.api.Test;

import java.util.List;
import java.util.Map;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertTrue;

class BridgeRecoveryPortsTest {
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

    private static PlayerState player(double x, double y, double z) {
        return PlayerState.ofMinecraftFeet(x, y, z, 0.6, 1.8, true, false, false, false, false, false);
    }

    @Test
    void recoveryPlansActionPathWithTimedPath() throws Exception {
        FlatWorld source = new FlatWorld();
        BridgeRecoveryPorts ports = new BridgeRecoveryPorts(source, MotionParameters.minecraftDefaults(), Map::of);
        RecoverySession session = new RecoverySession(3, 5, 512, 600);
        Vector3 goal = new Vector3(2.5, 64.0, 0.5);
        session.beginExecution(goal, 7L, "world-1", "overworld");
        session.setMotion(MotionParameters.minecraftDefaults());
        ports.setNowTick(100L);
        session.invalidate(100L, "test invalidation", null, 0);

        RecoverySession.Output ready = null;
        int readyTick = -1;
        for (int i = 0; i < 800; i++) {
            long tick = 101L + i;
            ports.setNowTick(tick);
            RecoverySession.Output output = session.tick(tick, new RecoverySession.RealState(
                    player(0.5, 64.0, 0.5), 0.0, 0.0, 0.0, 0f, false, "world-1", "overworld"), ports);
            if (output.readyPath() != null) {
                ready = output;
                readyTick = (int) tick;
                break;
            }
            if (session.isTerminalFailure()) {
                break;
            }
            Thread.sleep(2);
        }
        assertNotNull(ready, "no readyPath; state=" + session.state() + " failure=" + session.failure()
                + " detail=" + session.failureDetail());
        assertNotNull(ready.timedPath(), "readyPath must carry timedPath");
        assertTrue(ready.dynamicRevision() >= 0, "dynamicRevision=" + ready.dynamicRevision());
        assertNotNull(ready.version());
        assertNotNull(ready.coverage());
        assertNotNull(ready.readyPath());
        assertEquals(7L, ready.requestId());
        PlanScheduleGate.Verdict verdict = PlanScheduleGate.validate(ready.timedPath(), readyTick,
                ready.dynamicRevision(), DynamicRevision.current(), 600);
        assertTrue(verdict.accepted(), "schedule rejected: " + verdict.reason());
        ports.shutdown();
    }
}
