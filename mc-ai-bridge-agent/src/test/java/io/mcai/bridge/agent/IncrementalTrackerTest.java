package io.mcai.bridge.agent;

import org.junit.jupiter.api.Test;

import java.util.List;
import java.util.Properties;

import static org.junit.jupiter.api.Assertions.assertArrayEquals;
import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

/** Regression tests for the incremental block-delta queue. */
class IncrementalTrackerTest {

    /** Stand-in for net.minecraft.core.Vec3i (only the three coordinate getters). */
    public static class FakeVec3i {
        protected int x;
        protected int y;
        protected int z;

        public int getX() {
            return x;
        }

        public int getY() {
            return y;
        }

        public int getZ() {
            return z;
        }
    }

    /** Stand-in for BlockPos.MutableBlockPos reused by section block update packets. */
    public static class FakeBlockPos extends FakeVec3i {
        public FakeBlockPos(int x, int y, int z) {
            set(x, y, z);
        }

        public void set(int x, int y, int z) {
            this.x = x;
            this.y = y;
            this.z = z;
        }
    }

    public static class FakeLevel {
        public FakeBlockPos getBlockState(FakeBlockPos pos) {
            return pos;
        }
    }

    private static Properties mapping() {
        Properties properties = new Properties();
        properties.setProperty("level.class", FakeLevel.class.getName());
        properties.setProperty("blockpos.class", FakeBlockPos.class.getName());
        properties.setProperty("vec3i.class", FakeVec3i.class.getName());
        properties.setProperty("level.getBlockState", "getBlockState");
        properties.setProperty("vec3i.getX", "getX");
        properties.setProperty("vec3i.getY", "getY");
        properties.setProperty("vec3i.getZ", "getZ");
        return properties;
    }

    @Test
    void replayedMutableBlockPosIsSnapshottedPerUpdate() throws Exception {
        IncrementalTracker tracker = new IncrementalTracker(mapping(), null);
        tracker.resolveCoordinates(FakeLevel.class.getClassLoader());
        FakeBlockPos reused = new FakeBlockPos(0, 64, 0);
        int[][] updates = {{4, 61, -4}, {5, 61, -4}, {6, 61, -4}, {7, 61, -1}};
        for (int[] update : updates) {
            // Mirrors ClientboundSectionBlocksUpdatePacket.runUpdates: one MutableBlockPos is
            // mutated and passed to the consumer for every changed block.
            reused.set(update[0], update[1], update[2]);
            tracker.recordBlockPos(reused);
        }
        List<int[]> pending = tracker.pendingBlockPositions();
        assertEquals(4, pending.size(), "every block update must be queued with its own position");
        for (int i = 0; i < updates.length; i++) {
            assertArrayEquals(updates[i], pending.get(i));
        }
    }

    @Test
    void duplicateBlockPositionIsQueuedOnce() throws Exception {
        IncrementalTracker tracker = new IncrementalTracker(mapping(), null);
        tracker.resolveCoordinates(FakeLevel.class.getClassLoader());
        FakeBlockPos pos = new FakeBlockPos(1, 2, 3);
        tracker.recordBlockPos(pos);
        tracker.recordBlockPos(pos);
        List<int[]> pending = tracker.pendingBlockPositions();
        assertEquals(1, pending.size());
        assertArrayEquals(new int[]{1, 2, 3}, pending.get(0));
    }

    @Test
    void hookFailureMarksChunkVersionsUnreliable() throws Exception {
        IncrementalTracker tracker = new IncrementalTracker(mapping(), null);
        tracker.resolveCoordinates(FakeLevel.class.getClassLoader());
        assertTrue(tracker.reliable());
        tracker.markUnreliable();
        assertFalse(tracker.reliable(), "a failed packet hook must drop reliableChunkVersions");
        tracker.onWorldChange(new Object());
        assertTrue(tracker.reliable(), "a fresh world baseline resets a transient hook error");
    }

    @Test
    void unavailablePacketHooksStayUnreliableAcrossWorldChanges() throws Exception {
        IncrementalTracker tracker = new IncrementalTracker(mapping(), null);
        tracker.markHooksUnavailable();
        assertFalse(tracker.reliable());
        tracker.onWorldChange(new Object());
        assertFalse(tracker.reliable(), "world changes cannot restore missing packet hooks");
    }
}
