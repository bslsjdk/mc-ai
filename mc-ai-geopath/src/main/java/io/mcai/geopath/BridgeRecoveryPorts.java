package io.mcai.geopath;

import io.geopath3d.action.ActionMotionChecker;
import io.geopath3d.action.MotionParameters;
import io.geopath3d.action.SnapshotMotionQuery;
import io.geopath3d.collision.ContactPolicy;
import io.geopath3d.collision.ContinuousCollisionDetector;
import io.geopath3d.dynamic.DynamicObstacle;
import io.geopath3d.environment.CollisionWorld;
import io.geopath3d.environment.EnvironmentSnapshot;
import io.geopath3d.geometry.AABB;
import io.geopath3d.math.Vector3;
import io.geopath3d.movement.MovementProfile;
import io.geopath3d.path.Path;
import io.geopath3d.runtime.ChunkCoverage;
import io.geopath3d.runtime.CompactTemporalActionPlanner;
import io.geopath3d.runtime.DynamicAdapter;
import io.geopath3d.runtime.DynamicRevision;
import io.geopath3d.runtime.EntityObservation;
import io.geopath3d.runtime.IncrementalSnapshotCollector;
import io.geopath3d.runtime.MinecraftPlayerProfiles;
import io.geopath3d.runtime.PlayerState;
import io.geopath3d.runtime.RecoverySession;
import io.geopath3d.runtime.RegionVersion;
import io.geopath3d.runtime.TimedPath;
import io.geopath3d.runtime.WorldStateSource;
import io.geopath3d.validation.PathValidator;

import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.function.Supplier;

/**
 * RecoverySession.Ports over the bridge state source: bounded snapshot collection, live version
 * capture for the same rectangular region, and background time-expanded planning on the
 * immutable snapshot (never touching the WorldStateSource from the worker thread).
 */
public final class BridgeRecoveryPorts implements RecoverySession.Ports {
    public static final int HORIZON_TICKS = 600;
    private static final int BLOCKS_PER_SLICE = 512;

    private final WorldStateSource source;
    private final Object worldToken;
    private final String dimension;
    private final MotionParameters motion;
    private final Supplier<Map<Long, EntityObservation>> entities;
    private final ExecutorService plannerExecutor = Executors.newSingleThreadExecutor(r -> {
        Thread thread = new Thread(r, "geopath-recovery-planner");
        thread.setDaemon(true);
        return thread;
    });
    private volatile long nowTick;

    public BridgeRecoveryPorts(WorldStateSource source, MotionParameters motion,
                               Supplier<Map<Long, EntityObservation>> entities) {
        if (source == null || entities == null) throw new IllegalArgumentException("source and entities required");
        this.source = source;
        this.worldToken = source.worldIdentity();
        this.dimension = source.worldDimension();
        if (worldToken == null || dimension == null) throw new IllegalArgumentException("source world identity/dimension required");
        this.motion = motion;
        this.entities = entities;
    }

    /** Current session tick; used as the absolute planning start tick. */
    public void setNowTick(long tick) {
        this.nowTick = tick;
    }

    @Override
    public RecoverySession.SnapshotSession startSnapshot(int minX, int minY, int minZ, int maxX, int maxY, int maxZ) {
        return new CollectorSnapshot(new IncrementalSnapshotCollector(source, worldToken, dimension,
                minX, minY, minZ, maxX, maxY, maxZ, BLOCKS_PER_SLICE), source);
    }

    @Override
    public RegionVersion liveVersion(int minX, int minZ, int maxX, int maxZ) {
        return RegionVersion.capture(source, worldToken, dimension, minX, minZ, maxX, maxZ);
    }

    @Override
    public WorldStateSource.ChangeRange changesBetween(long sinceEnvironmentVersion) {
        return source.changesBetween(sinceEnvironmentVersion);
    }

    @Override
    public boolean supportsChangeTracking() {
        return source.supportsChangeTracking();
    }

    @Override
    public Long currentDynamicRevision() {
        return DynamicRevision.current();
    }

    @Override
    public boolean dynamicRiskInEnvelope(long nowTick, List<AABB> remainingVolumes) {
        if (remainingVolumes == null || remainingVolumes.isEmpty()) return false;
        for (EntityObservation observation : entities.get().values()) {
            if (observation == null) continue;
            if (observation.isExpiredAt(nowTick)) return true;
            if ("UNKNOWN".equals(observation.motionCapability())
                    || !Double.isFinite(observation.errorRatePerTick())) {
                AABB bounds = observation.predict(nowTick).conservativeBoundsOver(nowTick, nowTick + 40);
                for (AABB volume : remainingVolumes) {
                    if (bounds.intersects(volume)) return true;
                }
                continue;
            }
            var prediction = observation.predict(nowTick);
            long lo = Math.max(nowTick, prediction.validFromTick());
            long hi = Math.min(nowTick + 40, prediction.validToTick());
            if (hi < lo) return true;
            AABB bounds = prediction.conservativeBoundsOver(lo, hi);
            for (AABB volume : remainingVolumes) {
                if (bounds.intersects(volume)) return true;
            }
        }
        return false;
    }

    @Override
    public RecoverySession.PlanHandle submitPlan(long generation, RecoverySession.SnapshotSession snapshot,
                                                 PlayerState start, Vector3 goal) {
        RegionVersion version = snapshot.completedVersion();
        long revision = snapshot.contentRevision();
        PlanTask handle = new PlanTask(version, revision);
        if (motion == null) {
            handle.note = "no motion parameters; cannot plan action path";
            handle.finished = true;
            return handle;
        }
        EnvironmentSnapshot env;
        try {
            env = snapshot.snapshot();
        } catch (RuntimeException e) {
            handle.note = "snapshot not usable: " + e.getMessage();
            handle.finished = true;
            return handle;
        }
        long startTick = nowTick;
        List<DynamicObstacle> obstacles = DynamicAdapter.obstacles(
                new ArrayList<>(entities.get().values()), worldToken, dimension, startTick);
        MovementProfile profile = MinecraftPlayerProfiles.fromState(start, motion,
                new SnapshotMotionQuery(env), env.hasSurfaceProperties());
        CompactTemporalActionPlanner.Config config = new CompactTemporalActionPlanner.Config(
                CompactTemporalActionPlanner.Mode.ASTAR, 12000, 60, 5, 0.2, true);
        handle.future = plannerExecutor.submit(() -> {
            try {
                if (handle.cancelled.get()) {
                    handle.note = "cancelled";
                    return;
                }
                CollisionWorld world = new CollisionWorld(env);
                ActionMotionChecker checker = new ActionMotionChecker(world, profile, true);
                CompactTemporalActionPlanner planner = new CompactTemporalActionPlanner(checker, profile, env, config);
                CompactTemporalActionPlanner.Result result = planner.plan(start.feet(), goal, startTick,
                        obstacles, startTick + HORIZON_TICKS, handle.cancelled::get);
                handle.result = result;
                if (result != null && result.success() && !handle.cancelled.get()) {
                    PathValidator validator = new PathValidator(world, new ContinuousCollisionDetector(),
                            ContactPolicy.ALLOW_TOUCHING);
                    handle.valid = validator.validate(result.path()).valid();
                    handle.note = "arrivalTick=" + result.arrivalTick();
                } else {
                    handle.note = result == null ? "no result" : String.valueOf(result.reason());
                }
            } catch (Throwable failure) {
                handle.note = "planner error: " + failure;
            } finally {
                handle.finished = true;
            }
        });
        return handle;
    }

    public void shutdown() {
        plannerExecutor.shutdownNow();
    }

    private static final class CollectorSnapshot implements RecoverySession.SnapshotSession {
        private final IncrementalSnapshotCollector collector;
        private final WorldStateSource source;

        CollectorSnapshot(IncrementalSnapshotCollector collector, WorldStateSource source) {
            this.collector = collector;
            this.source = source;
        }

        @Override public boolean collectSlice(int blocks) { return collector.collectSlice(blocks); }
        @Override public boolean isComplete() { return collector.isComplete(); }
        @Override public String inconsistency() { return collector.inconsistency(); }
        @Override public EnvironmentSnapshot snapshot() { return collector.build().snapshot(); }
        @Override public ChunkCoverage coverage() { return collector.build().coverage(); }
        @Override public RegionVersion completedVersion() { return collector.completedVersion(); }
        @Override public long contentRevision() { return collector.build().revision(); }
        @Override public void cancel() { collector.cancel(); }
        @Override public boolean isCancelled() { return collector.isCancelled(); }
        @Override public int restartCount() { return collector.restartCount(); }
        @Override public long scannedBlocks() { return collector.scannedBlocks(); }
        @Override public int minX() { return collector.minX(); }
        @Override public int minY() { return collector.minY(); }
        @Override public int minZ() { return collector.minZ(); }
        @Override public int maxX() { return collector.maxX(); }
        @Override public int maxY() { return collector.maxY(); }
        @Override public int maxZ() { return collector.maxZ(); }

        @Override
        public String chunkStatus() {
            if (!source.reliableChunkVersions()) return "CHUNK_VERSION_UNRELIABLE";
            if (!collector.isComplete()) return "CHUNK_RELOADING";
            ChunkCoverage coverage = collector.build().coverage();
            for (WorldStateSource.ChunkState state : coverage.chunkStates().values()) {
                if (state == WorldStateSource.ChunkState.UNLOADED) return "CHUNK_UNLOADED";
            }
            return "CHUNK_READY";
        }
    }

    private static final class PlanTask implements RecoverySession.PlanHandle {
        private final RegionVersion version;
        private final long revision;
        private final AtomicBoolean cancelled = new AtomicBoolean();
        private volatile boolean finished;
        private volatile boolean valid;
        private volatile CompactTemporalActionPlanner.Result result;
        private volatile String note = "";
        private Future<?> future;

        PlanTask(RegionVersion version, long revision) {
            this.version = version;
            this.revision = revision;
        }

        @Override public boolean done() { return finished; }
        @Override public boolean usable() {
            return finished && !cancelled.get() && result != null && result.success() && valid;
        }
        @Override public Path path() { return result == null ? null : result.path(); }
        @Override public String note() { return note; }
        @Override public RegionVersion version() { return version; }
        @Override public long revision() { return revision; }
        @Override public void cancel() {
            cancelled.set(true);
            if (future != null) future.cancel(true);
        }
        @Override public TimedPath timedPath() { return result == null ? null : result.timedPath(); }
        @Override public long dynamicRevision() {
            TimedPath timed = timedPath();
            return timed == null ? -1 : timed.dynamicRevision();
        }
    }
}
