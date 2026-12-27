package io.mcai.geopath;

import io.geopath3d.api.GeoPath3D;
import io.geopath3d.api.PlanOutput;
import io.geopath3d.api.PlannerRequest;
import io.geopath3d.api.goal.GoalContext;
import io.geopath3d.api.goal.GoalResolution;
import io.geopath3d.api.goal.GoalSpec;
import io.geopath3d.api.goal.ResolvedGoal;
import io.geopath3d.collision.ContactPolicy;
import io.geopath3d.environment.EnvironmentSnapshot;
import io.geopath3d.geometry.Shape3D;
import io.geopath3d.math.Vector3;
import io.geopath3d.movement.MovementProfile;
import io.geopath3d.planning.GridSpec;
import io.geopath3d.planning.SearchAlgorithm;
import io.geopath3d.planning.SearchBudget;
import io.geopath3d.runtime.ChunkCoverage;
import io.geopath3d.runtime.DynamicRevision;
import io.geopath3d.runtime.EntityObservation;
import io.geopath3d.runtime.IncrementalSnapshotCollector;
import io.geopath3d.runtime.LocalSupportQuery;
import io.geopath3d.runtime.MinecraftPlayerProfiles;
import io.geopath3d.runtime.NavigationExecutionController;
import io.geopath3d.runtime.PlayerState;
import io.geopath3d.runtime.RegionVersion;
import io.geopath3d.runtime.WorldStateSource;

import java.util.List;
import java.util.Map;

/**
 * Stage 5 chain over the bridge state source: IncrementalSnapshotCollector -> GoalResolver ->
 * PlanOutput -> NavigationExecutionController. One {@link #tick} per client tick; the caller
 * applies the returned input to the real player and releases it when not RUNNING.
 */
public final class GeoPathNavigationSession {
    public enum Phase { COLLECTING, RUNNING, ARRIVED, FAILED, STALE }

    public record Step(Phase phase, NavigationExecutionController.Output output, String detail) {
        public boolean releaseInput() {
            return output == null || phase != Phase.RUNNING || output.releaseInput();
        }
    }

    private final WorldStateSource source;
    private final Object worldToken;
    private final String dimension;
    private final GeoPath3D api;
    private GoalSpec goalSpec;
    private NavigationExecutionController controller = new NavigationExecutionController();
    private final int minX, minY, minZ, maxX, maxY, maxZ, blocksPerSlice;

    private IncrementalSnapshotCollector collector;
    private ChunkCoverage coverage;
    private RegionVersion planVersion;
    private long requestId = 1;
    private Map<Long, EntityObservation> entities = Map.of();
    private long planDynamicRevision = -1;
    private int collectionRestarts;
    private boolean planned;
    private boolean failed;
    private boolean terminal;
    private String detail = "";

    public GeoPathNavigationSession(WorldStateSource source, GoalSpec goalSpec,
                                    int minX, int minY, int minZ, int maxX, int maxY, int maxZ,
                                    int blocksPerSlice) {
        if (source == null || goalSpec == null) throw new IllegalArgumentException("source and goal required");
        this.source = source;
        this.goalSpec = goalSpec;
        this.worldToken = source.worldIdentity();
        this.dimension = source.worldDimension();
        if (worldToken == null || dimension == null) throw new IllegalArgumentException("source world identity/dimension required");
        this.api = new GeoPath3D(ContactPolicy.ALLOW_TOUCHING);
        this.minX = minX; this.minY = minY; this.minZ = minZ;
        this.maxX = maxX; this.maxY = maxY; this.maxZ = maxZ;
        this.blocksPerSlice = blocksPerSlice;
    }

    public Phase phase() {
        if (terminal) {
            return switch (controller.state()) {
                case ARRIVED -> Phase.ARRIVED;
                case STALE -> Phase.STALE;
                case FAILED, STOPPED -> Phase.FAILED;
                default -> Phase.FAILED;
            };
        }
        return planned ? Phase.RUNNING : Phase.COLLECTING;
    }

    public String detail() { return detail; }

    /** Dynamic entity observations from the latest entities_snapshot; used by goal resolution. */
    public void setEntities(Map<Long, EntityObservation> observations) {
        this.entities = observations == null ? Map.of() : Map.copyOf(observations);
    }

    public long planDynamicRevision() { return planDynamicRevision; }

    public Step tick(io.mcai.bridge.protocol.PlayerState state, long sessionTick, boolean manualTakeover) {
        if (terminal) {
            return new Step(phase(), null, detail);
        }
        PlayerState player;
        try {
            player = PlayerState.ofMinecraftFeet(state.x(), state.y(), state.z(), state.width(), state.height(),
                    state.onGround(), state.inWater(), state.inLava(), state.flying(), state.swimming(),
                    state.passenger());
        } catch (IllegalArgumentException e) {
            terminal = true;
            detail = "invalid player state: " + e.getMessage();
            return new Step(Phase.FAILED, null, detail);
        }
        if (manualTakeover || !state.controllable()) {
            release();
            terminal = true;
            detail = "manual takeover / screen open";
            return new Step(Phase.FAILED, null, detail);
        }
        if (!planned) {
            if (!collect(player)) {
                if (failed) {
                    terminal = true;
                    return new Step(Phase.FAILED, null, detail);
                }
                return new Step(Phase.COLLECTING, null, detail);
            }
            if (!plan(player, state.yaw(), sessionTick)) {
                terminal = true;
                return new Step(Phase.FAILED, null, detail);
            }
            planned = true;
        }
        return execute(player, state, manualTakeover);
    }

    private boolean collect(PlayerState player) {
        if (collector == null) {
            if (source.worldIdentity() == null || !worldToken.equals(source.worldIdentity())
                    || !dimension.equals(source.worldDimension())) {
                detail = "world identity changed";
                failed = true;
                return false;
            }
            collector = new IncrementalSnapshotCollector(source, worldToken, dimension,
                    minX, minY, minZ, maxX, maxY, maxZ, blocksPerSlice);
        }
        if (!collector.isComplete()) {
            collector.collectSlice(blocksPerSlice);
            if (collector.inconsistency() != null) {
                detail = "snapshot inconsistent: " + collector.inconsistency();
                failed = true;
                return false;
            }
            if (!collector.isComplete()) {
                detail = "collecting " + collector.scannedBlocks() + " blocks";
                return false;
            }
        }
        if (collector.isComplete() && collector.scannedBlocks() == 0) {
            detail = "no loaded chunks in region (fresh snapshot required)";
            failed = true;
            return false;
        }
        if (!collector.isConsistent()) {
            detail = "snapshot inconsistent: " + collector.inconsistency();
            failed = true;
            return false;
        }
        if (!collector.versionStillMatches()) {
            collectionRestarts++;
            if (collectionRestarts > 8) {
                detail = "snapshot version kept moving during collection (restarts=" + collectionRestarts + ")";
                failed = true;
                return false;
            }
            collector = new IncrementalSnapshotCollector(source, worldToken, dimension,
                    minX, minY, minZ, maxX, maxY, maxZ, blocksPerSlice);
            detail = "snapshot version moved, restarting collection " + collectionRestarts;
            return false;
        }
        IncrementalSnapshotCollector.SnapshotResult built = collector.build();
        coverage = built.coverage();
        planVersion = collector.completedVersion();
        detail = "collected " + collector.scannedBlocks() + " blocks revision=" + built.revision();
        return true;
    }

    private boolean plan(PlayerState player, float yaw, long sessionTick) {
        if (!player.groundNavigationEligible()) {
            detail = "player not eligible for ground navigation";
            return false;
        }
        MovementProfile profile = MinecraftPlayerProfiles.fromState(player);
        EnvironmentSnapshot snapshot = collector.build().snapshot();
        GoalContext ctx = new GoalContext(snapshot, player, yaw, sessionTick, entities, profile,
                GoalContext.DEFAULT_INTERACTION_REACH, GoalContext.DEFAULT_EYE_HEIGHT);
        GoalResolution resolution = api.resolveGoal(goalSpec, ctx);
        if (!resolution.resolved()) {
            detail = "goal resolution " + resolution.status();
            return false;
        }
        ResolvedGoal goal = resolution.best();
        PlannerRequest request = api.request().start(player.feet()).goal(goal.feetPosition())
                .profile(profile).environment(snapshot)
                .grid(GridSpec.uniform(Vector3.ZERO, 0.5, snapshot.worldBounds()))
                .algorithm(SearchAlgorithm.ASTAR).budget(SearchBudget.unlimited()).build();
        planDynamicRevision = DynamicRevision.current();
        PlanOutput output = api.planOutput(request, goalSpec, ctx, requestId, planVersion, null, -1L);
        if (!output.executable()) {
            detail = "plan " + output.status() + " " + output.diagnostics();
            return false;
        }
        RegionVersion scoped = output.regionVersion().subset(
                RegionVersion.pathChunkKeys(output.path().waypoints(), 0.5));
        controller.start(new NavigationExecutionController.ExecutionHandle(output.planId(), output.path(),
                worldToken, dimension, scoped, coverage));
        detail = "planned waypoints=" + output.path().waypoints().size()
                + " status=" + output.status();
        return true;
    }

    private Step execute(PlayerState player, io.mcai.bridge.protocol.PlayerState state, boolean manualTakeover) {
        RegionVersion live = RegionVersion.captureForChunks(source, worldToken, dimension,
                RegionVersion.pathChunkKeys(controller.handle().path().waypoints(), 0.5));
        WorldStateSource.ChangeRange range = source.changesBetween(
                controller.handle().regionVersion().environmentVersion());
        List<WorldStateSource.BlockChange> changes = range == null ? List.of() : range.changes();
        boolean complete = range != null && range.complete();
        boolean frontBlocked = frontBlocked(source, player, state.yaw());
        boolean supported = LocalSupportQuery.isSupported(source, player);
        boolean coverageValid = coverage.covers(player.box());
        NavigationExecutionController.Input input = new NavigationExecutionController.Input(player,
                worldToken, dimension, live, frontBlocked, supported, coverageValid, manualTakeover,
                System.nanoTime(), changes, complete, range, state.vx(), state.vy(), state.vz());
        NavigationExecutionController.Output output = controller.tick(input);
        switch (controller.state()) {
            case ARRIVED -> {
                terminal = true;
                detail = "arrived";
                return new Step(Phase.ARRIVED, output, detail);
            }
            case STALE -> {
                terminal = true;
                detail = "stale: " + controller.note();
                return new Step(Phase.STALE, output, detail);
            }
            case FAILED, STOPPED -> {
                terminal = true;
                detail = "failed: " + controller.note();
                return new Step(Phase.FAILED, output, detail);
            }
            default -> {
                detail = "running " + controller.currentWaypointIndex() + "/"
                        + (controller.handle().path().waypoints().size() - 1);
                return new Step(Phase.RUNNING, output, detail);
            }
        }
    }

    /** Re-plans for a new goal against the already collected snapshot without re-collecting. */
    public void retry(GoalSpec newGoal) {
        if (newGoal == null) throw new IllegalArgumentException("goal required");
        if (collector == null || !collector.isComplete() || !collector.isConsistent()) {
            throw new IllegalStateException("no consistent collected snapshot to retry on");
        }
        this.goalSpec = newGoal;
        this.controller = new NavigationExecutionController();
        this.planned = false;
        this.failed = false;
        this.terminal = false;
        this.detail = "";
    }

    /** Drops the collected snapshot and plan; the next tick starts collection from scratch. */
    public void reset(GoalSpec newGoal) {
        if (newGoal == null) throw new IllegalArgumentException("goal required");
        this.goalSpec = newGoal;
        this.collector = null;
        this.coverage = null;
        this.planVersion = null;
        this.controller = new NavigationExecutionController();
        this.planned = false;
        this.failed = false;
        this.terminal = false;
        this.collectionRestarts = 0;
        this.detail = "";
    }

    public void release() {
        if (controller.isActive()) {
            controller.stop();
        }
    }

    private static boolean frontBlocked(WorldStateSource source, PlayerState player, float yaw) {
        double radians = Math.toRadians(yaw);
        double x = player.x() - Math.sin(radians) * 0.45;
        double z = player.z() + Math.cos(radians) * 0.45;
        int bx = (int) Math.floor(x);
        int bz = (int) Math.floor(z);
        if (source.chunkState(bx, bz) != WorldStateSource.ChunkState.LOADED) {
            return true;
        }
        for (int dy = 0; dy <= 1; dy++) {
            int by = (int) Math.floor(player.y() + 0.5 + dy);
            Shape3D shape = source.collisionShapeAt(bx, by, bz);
            if (shape != null) {
                return true;
            }
        }
        return false;
    }
}
