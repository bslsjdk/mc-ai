package io.mcai.geopath;

import io.geopath3d.action.Action;
import io.geopath3d.action.ActionMotionChecker;
import io.geopath3d.action.MotionParameters;
import io.geopath3d.action.SnapshotMotionQuery;
import io.geopath3d.api.GeoPath3D;
import io.geopath3d.api.PlannerRequest;
import io.geopath3d.api.MovementMode;
import io.geopath3d.api.goal.GoalContext;
import io.geopath3d.api.goal.GoalResolution;
import io.geopath3d.api.goal.GoalSpec;
import io.geopath3d.api.goal.ResolvedGoal;
import io.geopath3d.collision.ContactPolicy;
import io.geopath3d.dynamic.DynamicObstacle;
import io.geopath3d.environment.CollisionWorld;
import io.geopath3d.environment.EnvironmentSnapshot;
import io.geopath3d.geometry.Shape3D;
import io.geopath3d.math.Vector3;
import io.geopath3d.movement.MovementProfile;
import io.geopath3d.path.Path;
import io.geopath3d.path.PathSegment;
import io.geopath3d.planning.SearchBudget;
import io.geopath3d.runtime.ChunkCoverage;
import io.geopath3d.runtime.DynamicAdapter;
import io.geopath3d.dynamic.DynamicObstacle;
import io.geopath3d.runtime.DynamicRevision;
import io.geopath3d.runtime.EntityObservation;
import io.geopath3d.runtime.IncrementalSnapshotCollector;
import io.geopath3d.runtime.LocalSupportQuery;
import io.geopath3d.runtime.MinecraftPlayerProfiles;
import io.geopath3d.runtime.NavigationCoordinator;
import io.geopath3d.runtime.NavigationExecutionController;
import io.geopath3d.runtime.PlanScheduleGate;
import io.geopath3d.runtime.RecoverySession;
import io.geopath3d.runtime.RunningDynamicMonitor;
import io.geopath3d.runtime.TemporalActionPlanner;
import io.geopath3d.runtime.TimedPath;
import io.geopath3d.runtime.RecoveryState;
import io.geopath3d.runtime.PlayerState;
import io.geopath3d.runtime.RegionVersion;
import io.geopath3d.runtime.WorldStateSource;

import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/**
 * Stage 5 chain over the bridge state source: IncrementalSnapshotCollector -> GoalResolver ->
 * PlanOutput -> NavigationExecutionController. One {@link #tick} per client tick; the caller
 * applies the returned input to the real player and releases it when not RUNNING.
 */
public final class GeoPathNavigationSession {
    public enum Phase { COLLECTING, PLANNING, RUNNING, RECOVERING, ARRIVED, FAILED, STALE }

    public record Step(Phase phase, NavigationExecutionController.Output output, String detail) {
        public boolean releaseInput() {
            return output == null || phase != Phase.RUNNING || output.releaseInput();
        }
    }

    private static final int JUMP_LAUNCH_WINDOW_TICKS = 6;
    /** One margin for every path-scoped RegionVersion (handle, per-tick live, recovery resume). */
    private static final double PATH_CHUNK_MARGIN = 0.5;

    private final WorldStateSource source;
    private final Object worldToken;
    private final String dimension;
    private final GeoPath3D api;
    private final MovementMode mode;
    /** Package-private test hook only; production sessions always honor capabilities(). */
    private final boolean allowUnsupportedMode;
    private GoalSpec goalSpec;
    private NavigationExecutionController controller = newController();
    private final int minX, minY, minZ, maxX, maxY, maxZ, blocksPerSlice;

    private IncrementalSnapshotCollector collector;
    private ChunkCoverage coverage;
    private RegionVersion planVersion;
    private final ExecutorService plannerExecutor = Executors.newSingleThreadExecutor(r -> {
        Thread thread = new Thread(r, "geopath-planner");
        thread.setDaemon(true);
        return thread;
    });
    private NavigationCoordinator coordinator;
    private CompletableFuture<NavigationCoordinator.Result> pending;
    private CompletableFuture<ModePlan> pendingMode;
    private boolean planning;
    private Map<Long, EntityObservation> entities = Map.of();
    private RecoverySession recovery;
    private BridgeRecoveryPorts recoveryPorts;
    private MotionParameters activeMotion;
    private MovementProfile activeProfile;
    private final RunningDynamicMonitor dynamicMonitor = new RunningDynamicMonitor(ContactPolicy.ALLOW_TOUCHING);
    private boolean recovering;
    private Vector3 pendingGoal;
    private boolean dynamicAttempted;
    private boolean dynamicObstaclesEmpty;
    private long planDynamicRevision = -1;
    private int collectionRestarts;
    private boolean planned;
    private boolean failed;
    private boolean terminal;
    private int approachAttempts;
    private int initialPlanRetries;
    private String detail = "";
    private String pendingGate = "";

    public GeoPathNavigationSession(WorldStateSource source, GoalSpec goalSpec,
                                    int minX, int minY, int minZ, int maxX, int maxY, int maxZ,
                                    int blocksPerSlice) {
        this(source, goalSpec, minX, minY, minZ, maxX, maxY, maxZ, blocksPerSlice, MovementMode.WALK, false);
    }

    public GeoPathNavigationSession(WorldStateSource source, GoalSpec goalSpec,
                                    int minX, int minY, int minZ, int maxX, int maxY, int maxZ,
                                    int blocksPerSlice, MovementMode mode) {
        this(source, goalSpec, minX, minY, minZ, maxX, maxY, maxZ, blocksPerSlice, mode, false);
    }

    /** Package-private test harness constructor; allowUnsupportedMode bypasses the capability gate. */
    GeoPathNavigationSession(WorldStateSource source, GoalSpec goalSpec,
                             int minX, int minY, int minZ, int maxX, int maxY, int maxZ,
                             int blocksPerSlice, MovementMode mode, boolean allowUnsupportedMode) {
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
        this.mode = mode == null ? MovementMode.WALK : mode;
        this.allowUnsupportedMode = allowUnsupportedMode;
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
        if (planned) {
            return Phase.RUNNING;
        }
        return planning ? Phase.PLANNING : Phase.COLLECTING;
    }

    public String detail() { return detail; }

    /** Underlying controller state, exposed for acceptance checks and diagnostics. */
    public NavigationExecutionController.State controllerState() {
        return controller.state();
    }

    /** Goal feet position resolved for the current plan (NaN-free once resolved). */
    public Vector3 resolvedGoalFeet() {
        return pendingGoal;
    }

    /** One-shot gate diagnostic for the last tick (ok adopted / stale ...). */
    public String gateNote() {
        String note = pendingGate;
        pendingGate = "";
        return note;
    }

    public String recoveryState() {
        return recovery == null ? "" : String.valueOf(recovery.state());
    }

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
        if (recovering) {
            return recoveryTick(player, state, sessionTick);
        }
        if (!planned) {
            if (planning) {
                boolean waiting = mode != MovementMode.WALK
                        ? pendingMode == null || !pendingMode.isDone()
                        : pending == null || !pending.isDone();
                if (waiting) {
                    detail = "planning";
                    return new Step(Phase.PLANNING, null, detail);
                }
                if (mode != MovementMode.WALK) {
                    ModePlan modePlan = pendingMode == null ? null : pendingMode.join();
                    pendingMode = null;
                    planning = false;
                    if (modePlan == null || !modePlan.success()) {
                        detail = modePlan == null ? "mode planning produced no result" : modePlan.note();
                        terminal = true;
                        return new Step(Phase.FAILED, null, detail);
                    }
                    if (!applyModePlan(modePlan, player, sessionTick)) {
                        terminal = true;
                        return new Step(Phase.FAILED, null, detail);
                    }
                    planned = true;
                    return execute(player, state, manualTakeover, sessionTick);
                }
                NavigationCoordinator.Result result = pending.join();
                pending = null;
                planning = false;
                if (!result.usable() && dynamicAttempted && dynamicObstaclesEmpty
                        && result.status() == NavigationCoordinator.Status.REJECTED
                        && result.note() != null && result.note().contains("dynamic planning failed")) {
                    dynamicAttempted = false;
                    pending = coordinator.submit(collector, player, pendingGoal, 0.5,
                            SearchBudget.unlimited(), null);
                    planning = true;
                    detail = "dynamic planning rejected, retrying static: " + result.note();
                    return new Step(Phase.PLANNING, null, detail);
                }
                if (!applyResult(result, player, sessionTick)) {
                    // A fresh snapshot can legitimately go STALE while planning: the player is
                    // still walking/loading chunks and the live region version advances. Do not
                    // turn that transient into a terminal move failure; recollect a fresh bounded
                    // snapshot and replan, keeping the real STALE check and its bounds intact.
                    if (detail != null && detail.contains("plan rejected: STALE")
                            && initialPlanRetries < 3) {
                        initialPlanRetries++;
                        collector = null;
                        planned = false;
                        planning = false;
                        failed = false;
                        detail = "plan rejected STALE, retrying with fresh snapshot ("
                                + initialPlanRetries + "/3)";
                        return new Step(Phase.COLLECTING, null, detail);
                    }
                    terminal = true;
                    return new Step(Phase.FAILED, null, detail);
                }
                planned = true;
            } else {
                if (!collect(player)) {
                    if (failed) {
                        terminal = true;
                        return new Step(Phase.FAILED, null, detail);
                    }
                    return new Step(Phase.COLLECTING, null, detail);
                }
                if (!startPlanning(player, state, sessionTick)) {
                    terminal = true;
                    return new Step(Phase.FAILED, null, detail);
                }
                planning = true;
                detail = "planning submitted";
                return new Step(Phase.PLANNING, null, detail);
            }
        }
        return execute(player, state, manualTakeover, sessionTick);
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

    private static NavigationExecutionController newController() {
        NavigationExecutionController controller = new NavigationExecutionController();
        controller.setJumpLaunchWindowTicks(JUMP_LAUNCH_WINDOW_TICKS);
        return controller;
    }

    static MotionParameters motionFrom(io.mcai.bridge.protocol.PlayerState state) {
        if (!Double.isFinite(state.gravity()) || !Double.isFinite(state.stepHeight())
                || !Double.isFinite(state.jumpVelocity()) || !Double.isFinite(state.groundSpeed())
                || !Double.isFinite(state.groundSlipperiness()) || !Double.isFinite(state.airSpeed())
                || !Double.isFinite(state.sprintAirSpeed())) {
            return null;
        }
        MotionParameters base = MotionParameters.minecraftDefaults();
        try {
            return new MotionParameters(state.gravity(), base.verticalDrag(), base.horizontalDrag(),
                    state.groundSlipperiness(), state.groundSpeed(), base.groundSpeedFactor(),
                    state.airSpeed(), state.sprintAirSpeed(), state.jumpVelocity(), base.sprintJumpBoost(),
                    state.stepHeight(), base.velocityMultiplier(), base.velocityZeroThreshold(),
                    base.inputScale(), base.jumpCooldownTicks(),
                    base.sprintGroundSpeedFactor(), base.sneakGroundSpeedFactor(), base.sneakEdgeBackOff());
        } catch (IllegalArgumentException e) {
            return null;
        }
    }

    private boolean startPlanning(PlayerState player, io.mcai.bridge.protocol.PlayerState state,
                                  long sessionTick) {
        float yaw = state.yaw();
        if (!player.groundNavigationEligible()) {
            detail = "player not eligible for ground navigation";
            return false;
        }
        EnvironmentSnapshot snapshot = collector.build().snapshot();
        MotionParameters motion = motionFrom(state);
        activeMotion = motion;
        MovementProfile profile = MinecraftPlayerProfiles.fromState(player, motion,
                new SnapshotMotionQuery(snapshot), snapshot.hasSurfaceProperties());
        activeProfile = profile;
        GoalContext ctx = new GoalContext(snapshot, player, yaw, sessionTick, entities, profile,
                GoalContext.DEFAULT_INTERACTION_REACH, GoalContext.DEFAULT_EYE_HEIGHT);
        GoalResolution resolution = api.resolveGoal(goalSpec, ctx);
        if (!resolution.resolved()) {
            detail = "goal resolution " + resolution.status();
            return false;
        }
        ResolvedGoal goal = resolution.best();
        if (coordinator == null) {
            coordinator = new NavigationCoordinator(plannerExecutor);
        }
        coordinator.bindWorld(worldToken, dimension);
        planDynamicRevision = DynamicRevision.current();
        List<DynamicObstacle> obstacles = null;
        if (motion != null && snapshot.hasSurfaceProperties()) {
            obstacles = DynamicAdapter.obstacles(new ArrayList<>(entities.values()), worldToken, dimension,
                    sessionTick);
        }
        pendingGoal = goal.feetPosition();
        dynamicAttempted = obstacles != null;
        dynamicObstaclesEmpty = obstacles != null && obstacles.isEmpty();
        if (mode != MovementMode.WALK) {
            if (!allowUnsupportedMode && !api.capabilities().supportedMovementModes().contains(mode)) {
                detail = "mode " + mode + " not supported by capabilities (pre-open gate)";
                return false;
            }
            if (motion == null) {
                detail = "mode planning requires real motion parameters";
                return false;
            }
            final EnvironmentSnapshot modeEnv = snapshot;
            final MovementProfile modeProfile = MinecraftPlayerProfiles.fromStateForMode(player, motion,
                    new SnapshotMotionQuery(snapshot), snapshot.hasSurfaceProperties(), mode);
            // 0.5.0 facade path: build the declared-mode planner request via request().mode(...).
            // The low-level TemporalActionPlanner below still handles dynamic entity obstacles;
            // this call verifies the engine facade accepts the mode/profile snapshot request.
            try {
                PlannerRequest facadeRequest = api.request()
                        .start(player.feet()).goal(goal.feetPosition())
                        .profile(modeProfile).environment(snapshot).mode(mode).build();
                if (facadeRequest.mode() != mode) {
                    detail = "facade request mode mismatch: " + facadeRequest.mode();
                    return false;
                }
            } catch (RuntimeException rejected) {
                detail = "mode " + mode + " rejected by facade request: " + rejected.getMessage();
                return false;
            }
            activeProfile = modeProfile;
            final Vector3 modeStart = player.feet();
            final Vector3 modeGoal = goal.feetPosition();
            // Snapshot the obstacles on the client thread before submitting the plan: the worker
            // only reads the immutable environment snapshot and the copied obstacle list.
            final List<DynamicObstacle> modeObstacles = obstacles == null
                    ? List.of() : List.copyOf(obstacles);
            pendingMode = CompletableFuture.supplyAsync(() ->
                    planWithMode(modeEnv, modeProfile, modeStart, modeGoal, sessionTick, modeObstacles),
                    plannerExecutor);
            return true;
        }
        if (obstacles != null) {
            long windowEnd = sessionTick + api.capabilities().limits().maxScheduleLeadTicks();
            pending = coordinator.submit(collector, player, goal.feetPosition(), 0.5,
                    SearchBudget.unlimited(), motion, obstacles, sessionTick, windowEnd);
        } else {
            pending = coordinator.submit(collector, player, goal.feetPosition(), 0.5,
                    SearchBudget.unlimited(), motion);
        }
        return true;
    }

    private record ModePlan(Path path, TimedPath timedPath, boolean success, String note) {
    }

    private ModePlan planWithMode(EnvironmentSnapshot env, MovementProfile profile, Vector3 start, Vector3 goal,
                                  long sessionTick, List<DynamicObstacle> obstacles) {
        try {
            CollisionWorld world = new CollisionWorld(env);
            ActionMotionChecker checker = new ActionMotionChecker(world, profile, true, mode);
            TemporalActionPlanner.Config cfg = new TemporalActionPlanner.Config(
                    TemporalActionPlanner.Mode.ASTAR, 20000, 60, 5, 0.2, true);
            TemporalActionPlanner planner = new TemporalActionPlanner(checker, profile, env, cfg);
            long windowEnd = sessionTick + api.capabilities().limits().maxScheduleLeadTicks();
            TemporalActionPlanner.Result result = planner.plan(start, goal, sessionTick, obstacles, windowEnd);
            if (!result.success() || result.path() == null || result.timedPath() == null) {
                return new ModePlan(null, null, false, "mode planning " + mode + " failed: " + result.reason());
            }
            return new ModePlan(result.path(), result.timedPath(), true, "mode plan " + mode
                    + " arrival=" + result.arrivalTick());
        } catch (RuntimeException failure) {
            return new ModePlan(null, null, false, "mode planning " + mode + " error: " + failure);
        }
    }

    /**
     * Near the goal the planner can return a single waypoint (current cell == goal cell). The
     * execution handle requires >=2 waypoints, so prepend the current feet position. The added
     * zero/short segment is a real path from where the player currently is to the goal waypoint;
     * arrival still has to be confirmed by the controller and NavigationArrivalVerifier.
     */
    private Path executablePath(Path path, PlayerState player, long expectedEnv) {
        if (path == null || path.waypoints().isEmpty()) return null;
        List<Vector3> points = new ArrayList<>();
        if (path.waypoints().size() < 2) {
            points.add(player.feet());
            points.addAll(path.waypoints());
        } else {
            points.addAll(path.waypoints());
        }
        // The planner can end a plan on a cell node up to ~1 block away from the resolved goal;
        // pin the final waypoint to the resolved goal only after real validation: environment
        // revision must match, the goal must be collision-free and supported, and the clamped
        // segment must be collision-free. Failure never pins (or fails a single-waypoint path);
        // the verifier tolerance is untouched.
        boolean hasActions = false;
        for (PathSegment segment : path.segments()) {
            if (segment.action() != null) { hasActions = true; break; }
        }
        if (pendingGoal != null && !hasActions) {
            Vector3 last = points.get(points.size() - 1);
            double horizontal = Math.hypot(last.x() - pendingGoal.x(), last.z() - pendingGoal.z());
            double vertical = Math.abs(last.y() - pendingGoal.y());
            if (horizontal > 1e-6 && horizontal <= 1.5 && vertical <= 1.0) {
                // Path.environmentRevision() is the planner snapshot's content revision, while
                // expectedEnv is RegionVersion.environmentVersion(); they are different domains
                // and comparing them in production skipped every pin (leaving controller arrival
                // 0.6-0.74 away from the resolved goal). The plan gate / RegionVersion chunk
                // checks still validate the snapshot; here we validate the clamped segment against
                // the live source (support + collision) before pinning.
                Vector3 previous = points.size() >= 2 ? points.get(points.size() - 2) : player.feet();
                if (goalPinSafe(source, player, previous, pendingGoal)) {
                    points.set(points.size() - 1, pendingGoal);
                } else if (points.size() < 2) {
                    return null;
                }
            }
        }
        if (points.size() < 2) return null;
        boolean changed = path.waypoints().size() < 2 || !points.equals(path.waypoints());
        if (!changed) return path;
        Path rebuilt = Path.of(points, path.movementProfile(), path.environmentRevision());
        if (path.validationStatus() == Path.ValidationStatus.VALID) {
            // A clamped segment was validated above against live support/collision; preserve the
            // source path's stable validation metadata so ExecutionHandle accepts the rebuilt path.
            rebuilt = rebuilt.withValidationStatus(Path.ValidationStatus.VALID, path.validationFailures());
        }
        return rebuilt;
    }

    /** Conservative real validation for pinning a replanned terminal waypoint to the goal. */
    static boolean goalPinSafe(WorldStateSource source, PlayerState player, Vector3 previous, Vector3 goal) {
        if (source == null || player == null || previous == null || goal == null) return false;
        PlayerState goalState;
        try {
            goalState = PlayerState.ofMinecraftFeet(goal.x(), goal.y(), goal.z(),
                    player.width(), player.height(), true, false, false, false, false, false);
        } catch (RuntimeException failure) {
            return false;
        }
        if (!LocalSupportQuery.isSupported(source, goalState)) return false;
        if (collides(source, goal.x(), goal.y(), goal.z(), player.width(), player.height())) return false;
        double[] samples = {0.25, 0.5, 0.75, 1.0};
        for (double t : samples) {
            double x = previous.x() + (goal.x() - previous.x()) * t;
            double y = previous.y() + (goal.y() - previous.y()) * t;
            double z = previous.z() + (goal.z() - previous.z()) * t;
            if (collides(source, x, y, z, player.width(), player.height())) return false;
        }
        return true;
    }

    private static boolean collides(WorldStateSource source, double x, double y, double z,
                                    double width, double height) {
        int minX = (int) Math.floor(x - width / 2.0 + 1e-4);
        int maxX = (int) Math.floor(x + width / 2.0 - 1e-4);
        int minZ = (int) Math.floor(z - width / 2.0 + 1e-4);
        int maxZ = (int) Math.floor(z + width / 2.0 - 1e-4);
        int minY = (int) Math.floor(y + 0.01);
        int maxY = (int) Math.floor(y + height - 0.01);
        for (int bx = minX; bx <= maxX; bx++) {
            for (int bz = minZ; bz <= maxZ; bz++) {
                for (int by = minY; by <= maxY; by++) {
                    if (source.collisionShapeAt(bx, by, bz) != null) return true;
                }
            }
        }
        return false;
    }

    private boolean applyModePlan(ModePlan plan, PlayerState player, long sessionTick) {
        try {
            var keys = RegionVersion.pathChunkKeys(plan.path().waypoints(), PATH_CHUNK_MARGIN);
            RegionVersion scoped = planVersion.subset(keys);
            if (scoped.chunkCount() != keys.size()) {
                detail = "mode plan path chunks missing from snapshot version: keys=" + keys.size()
                        + " scoped=" + scoped.chunkCount();
                return false;
            }
            Path executable = executablePath(plan.path(), player, planVersion.environmentVersion());
            if (executable == null) {
                detail = "mode plan has no waypoints";
                return false;
            }
            if (executable != plan.path()) {
                keys = RegionVersion.pathChunkKeys(executable.waypoints(), PATH_CHUNK_MARGIN);
                scoped = planVersion.subset(keys);
                if (scoped.chunkCount() != keys.size()) {
                    detail = "mode plan path chunks missing from snapshot version: keys=" + keys.size()
                            + " scoped=" + scoped.chunkCount();
                    return false;
                }
            }
            PlanScheduleGate.Verdict verdict = PlanScheduleGate.validate(plan.timedPath(), sessionTick,
                    DynamicRevision.current(), DynamicRevision.current(), 600);
            if (!verdict.accepted()) {
                detail = "mode plan schedule rejected: " + verdict.reason();
                return false;
            }
            approachAttempts = 0;
            controller = newController();
            controller.start(new NavigationExecutionController.ExecutionHandle(0L, executable, worldToken,
                    dimension, scoped, coverage));
            startRecoverySession(0L);
            detail = plan.note() + " waypoints=" + plan.path().waypoints().size();
            return true;
        } catch (RuntimeException failure) {
            detail = "mode plan apply failed: " + failure;
            return false;
        }
    }

    private boolean applyResult(NavigationCoordinator.Result result, PlayerState player, long sessionTick) {
        if (result == null) {
            detail = "no planning result";
            return false;
        }
        if (!result.usable()) {
            detail = "plan " + result.status() + " " + result.note();
            return false;
        }
        RegionVersion live = RegionVersion.capture(source, worldToken, dimension,
                collector.minX(), collector.minZ(), collector.maxX(), collector.maxZ());
        NavigationCoordinator.Result accepted = coordinator.acceptResult(result, worldToken, player,
                live, dimension, DynamicRevision.current());
        if (accepted == null || !accepted.usable()) {
            detail = "plan rejected: " + (accepted == null ? "null"
                    : accepted.status() + " " + accepted.note());
            return false;
        }
        PlanScheduleGate.Verdict verdict = PlanScheduleGate.validate(accepted.timedPath(), sessionTick,
                accepted.dynamicRevision(), DynamicRevision.current(), 600);
        if (!verdict.accepted()) {
            detail = "plan schedule rejected: " + verdict.reason();
            return false;
        }
        Path executable = executablePath(accepted.path(), player, accepted.regionVersion().environmentVersion());
        if (executable == null) {
            detail = "plan has no waypoints";
            return false;
        }
        RegionVersion scoped = accepted.regionVersion().subset(
                RegionVersion.pathChunkKeys(executable.waypoints(), PATH_CHUNK_MARGIN));
        if (scoped.chunkCount() != RegionVersion.pathChunkKeys(executable.waypoints(), PATH_CHUNK_MARGIN).size()) {
            detail = "plan path chunks missing from snapshot version";
            return false;
        }
        approachAttempts = 0;
        controller = newController();
        controller.start(new NavigationExecutionController.ExecutionHandle(accepted.requestId(),
                executable, worldToken, dimension, scoped, coverage));
        startRecoverySession(accepted.requestId());
        detail = "planned waypoints=" + accepted.path().waypoints().size()
                + " status=" + accepted.status();
        if (executable != accepted.path()) {
            detail += " executableWaypoints=" + executable.waypoints().size();
        }
        return true;
    }

    private Step execute(PlayerState player, io.mcai.bridge.protocol.PlayerState state, boolean manualTakeover,
                         long sessionTick) {
        RegionVersion live = RegionVersion.captureForChunks(source, worldToken, dimension,
                RegionVersion.pathChunkKeys(controller.handle().path().waypoints(), PATH_CHUNK_MARGIN));
        WorldStateSource.ChangeRange range = source.changesBetween(
                controller.handle().regionVersion().environmentVersion());
        List<WorldStateSource.BlockChange> changes = range == null ? List.of() : range.changes();
        boolean complete = range != null && range.complete();
        boolean frontBlocked = frontBlocked(source, player, state.yaw());
        boolean supported = LocalSupportQuery.isSupported(source, player);
        boolean coverageValid = coverage.covers(player.box());
        long liveEnv = live.environmentVersion();
        long handleEnv = controller.handle().regionVersion().environmentVersion();
        Action currentAction = controller.currentAction();
        if (currentAction != null && activeProfile != null && !entities.isEmpty()) {
            List<DynamicObstacle> obstacles = DynamicAdapter.obstacles(
                    new ArrayList<>(entities.values()), worldToken, dimension, sessionTick);
            long predictionWindowEnd = sessionTick
                    + api.capabilities().limits().maxScheduleLeadTicks();
            var verdict = dynamicMonitor.check(currentAction, controller.actionTick(), sessionTick,
                    predictionWindowEnd, activeProfile, obstacles);
            if (verdict.risk()) {
                return enterRecovery(sessionTick, "dynamic risk: " + verdict.reason());
            }
        }
        NavigationExecutionController.Input input = new NavigationExecutionController.Input(player,
                worldToken, dimension, live, frontBlocked, supported, coverageValid, manualTakeover,
                System.nanoTime(), changes, complete, range, state.vx(), state.vy(), state.vz());
        NavigationExecutionController.Output output = controller.tick(input);
        if (controller.state() == NavigationExecutionController.State.STALE) {
            pendingGate = "stale " + controller.note();
        } else if (controller.state() == NavigationExecutionController.State.RUNNING && liveEnv != handleEnv) {
            pendingGate = "ok adopted env=" + handleEnv + "->" + liveEnv;
        }
        switch (controller.state()) {
            case ARRIVED -> {
                // A controller can legally ARRIVE within its waypoint radius while the path's
                // final grid waypoint is still 0.6-0.7 blocks from the resolved goal (action/
                // mode paths are not repinned). Before declaring arrival, close that residual
                // distance with a real short controller path to pendingGoal; never fake ARRIVED
                // and never change the caller's verifier tolerance.
                Vector3 targetGoal = pendingGoal;
                double goalDistance = targetGoal == null ? 0
                        : Math.hypot(player.x() - targetGoal.x(), player.z() - targetGoal.z());
                if (targetGoal != null && goalDistance > 0.45 && approachAttempts < 2
                        && goalPinSafe(source, player, player.feet(), targetGoal)) {
                    try {
                        Path approach = Path.of(List.of(player.feet(), targetGoal),
                                controller.handle().path().movementProfile(),
                                controller.handle().path().environmentRevision())
                                .withValidationStatus(Path.ValidationStatus.VALID, List.of());
                        var approachKeys = RegionVersion.pathChunkKeys(approach.waypoints(), PATH_CHUNK_MARGIN);
                        RegionVersion approachVersion = RegionVersion.captureForChunks(
                                source, worldToken, dimension, approachKeys);
                        if (approachVersion.chunkCount() == approachKeys.size()) {
                            long reqId = controller.handle().requestId();
                            approachAttempts++;
                            controller = newController();
                            controller.start(new NavigationExecutionController.ExecutionHandle(reqId,
                                    approach, worldToken, dimension, approachVersion, coverage));
                            detail = "arrived at waypoint, approaching goal dist="
                                    + String.format(java.util.Locale.ROOT, "%.3f", goalDistance);
                            return new Step(Phase.RUNNING, null, detail);
                        }
                    } catch (Throwable failure) {
                        detail = "approach setup failed: " + failure;
                    }
                }
                terminal = true;
                detail = "arrived";
                return new Step(Phase.ARRIVED, output, detail);
            }
            case STALE -> {
                return enterRecovery(sessionTick, "stale: " + controller.note());
            }
            case FAILED -> {
                return enterRecovery(sessionTick, "failed: " + controller.note());
            }
            case PAUSED -> {
                return enterRecovery(sessionTick, "paused: " + controller.note());
            }
            case STOPPED -> {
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

    private void startRecoverySession(long requestId) {
        if (recoveryPorts != null) recoveryPorts.shutdown();
        recoveryPorts = new BridgeRecoveryPorts(source, activeMotion, () -> entities);
        recovery = new RecoverySession(3, 0, 1024, 600);
        recovery.setMotion(activeMotion);
        recovery.setLocalBlocksPerSlice(1024);
        recovery.beginExecution(pendingGoal, requestId, worldToken, dimension);
        recovering = false;
    }

    private Step enterRecovery(long sessionTick, String reason) {
        if (recovery == null) {
            terminal = true;
            detail = reason;
            return new Step(Phase.FAILED, null, detail);
        }
        if (coordinator != null) coordinator.cancelActive();
        if (controller.state() == NavigationExecutionController.State.PAUSED) {
            controller.stop();
        }
        recovery.invalidate(sessionTick, reason, controller.currentAction(), controller.actionTick());
        recovering = true;
        detail = "recovery: " + reason;
        return new Step(Phase.RECOVERING, null, detail);
    }

    private Step recoveryTick(PlayerState player, io.mcai.bridge.protocol.PlayerState state, long sessionTick) {
        recoveryPorts.setNowTick(sessionTick);
        RecoverySession.Output out = recovery.tick(sessionTick, new RecoverySession.RealState(player,
                state.vx(), state.vy(), state.vz(), state.yaw(), false, worldToken, dimension), recoveryPorts);
        if (out.readyPath() != null) {
            if (out.readyPath().waypoints().isEmpty()) {
                detail = "recovery path has no waypoints";
                recovery.invalidate(sessionTick, detail, null, 0);
                return new Step(Phase.RECOVERING, null, detail);
            }
            Path executable = executablePath(out.readyPath(), player, out.version().environmentVersion());
            if (executable == null) {
                detail = "recovery goal failed safety validation for single-waypoint path";
                recovery.invalidate(sessionTick, detail, null, 0);
                return new Step(Phase.RECOVERING, null, detail);
            }
            boolean synthesized = executable != out.readyPath();
            TimedPath gateTimed = out.timedPath();
            if (gateTimed == null && out.readyPath().waypoints().size() <= 1) {
                // CompactTemporalActionPlanner returns a zero-length (goal-at-start) schedule
                // with timedPath == null (the path is just the current feet point). Do NOT fake
                // ARRIVED: build a real validated two-point path from current feet to the
                // resolved goal and let the controller execute/arrive normally. The live
                // support/collision check below keeps this safe; any failure goes back through
                // the normal recovery retry/invalidation path.
                Vector3 zeroGoal = pendingGoal != null ? pendingGoal : out.readyPath().waypoints().get(0);
                if (!goalPinSafe(source, player, player.feet(), zeroGoal)) {
                    detail = "zero-length recovery goal failed safety validation";
                    recovery.invalidate(sessionTick, detail, null, 0);
                    return new Step(Phase.RECOVERING, null, detail);
                }
                Path zeroPath = Path.of(List.of(player.feet(), zeroGoal), out.readyPath().movementProfile(),
                        out.readyPath().environmentRevision()).withValidationStatus(Path.ValidationStatus.VALID, List.of());
                var zeroKeys = RegionVersion.pathChunkKeys(zeroPath.waypoints(), PATH_CHUNK_MARGIN);
                RegionVersion zeroScoped = out.version().subset(zeroKeys);
                if (zeroScoped.chunkCount() != zeroKeys.size()) {
                    detail = "zero-length recovery path chunks missing from snapshot version";
                    recovery.invalidate(sessionTick, detail, null, 0);
                    return new Step(Phase.RECOVERING, null, detail);
                }
                controller = newController();
                controller.start(new NavigationExecutionController.ExecutionHandle(out.requestId(), zeroPath,
                        worldToken, dimension, zeroScoped, out.coverage()));
                recovering = false;
                detail = "recovery resumed (zero-length goal path)";
                return new Step(Phase.RUNNING, null, detail);
            }
            if (synthesized && gateTimed != null) {
                gateTimed = TimedPath.of(executable, gateTimed.planStartTick(), gateTimed.arrivalTick(),
                        gateTimed.dynamicRevision());
            }
            PlanScheduleGate.Verdict verdict = gateTimed == null
                    ? new PlanScheduleGate.Verdict(false, "missing recovery timed path")
                    : PlanScheduleGate.validate(gateTimed, sessionTick,
                    out.dynamicRevision(), DynamicRevision.current(),
                    api.capabilities().limits().maxScheduleLeadTicks());
            if (verdict.accepted()) {
                var keys = RegionVersion.pathChunkKeys(executable.waypoints(), PATH_CHUNK_MARGIN);
                RegionVersion scoped = out.version().subset(keys);
                if (scoped.chunkCount() != keys.size()) {
                    // subset silently drops chunks the recovery snapshot did not cover; never start
                    // a handle whose path chunks are missing from its own version token.
                    detail = "recovery path chunks missing from snapshot version: keys=" + keys.size()
                            + " scoped=" + scoped.chunkCount();
                    recovery.invalidate(sessionTick, detail, null, 0);
                    return new Step(Phase.RECOVERING, null, detail);
                }
                controller = newController();
                controller.start(new NavigationExecutionController.ExecutionHandle(out.requestId(),
                        executable, worldToken, dimension, scoped, out.coverage()));
                recovering = false;
                detail = "recovery resumed";
                if (synthesized) detail += " (single-waypoint path anchored at current feet)";
                return new Step(Phase.RUNNING, null, detail);
            }
            detail = "recovery schedule rejected: " + verdict.reason();
            // tickReady() has already transitioned the recovery state machine to RUNNING
            // before returning readyPath. If the schedule gate rejects the path we must
            // invalidate so the next tick re-evaluates instead of observing RUNNING with a
            // null readyPath forever (observed as long-run "recovery RUNNING" hangs).
            recovery.invalidate(sessionTick, detail, null, 0);
            return new Step(Phase.RECOVERING, null, detail);
        }
        if (out.state() == io.geopath3d.runtime.RecoveryState.RUNNING && out.readyPath() == null) {
            detail = "recovery RUNNING without ready path";
            recovery.invalidate(sessionTick, detail, null, 0);
            return new Step(Phase.RECOVERING, null, detail);
        }
        if (recovery.isTerminalFailure()) {
            recovering = false;
            terminal = true;
            detail = "recovery failed: " + recovery.failure() + " " + recovery.failureDetail();
            return new Step(Phase.FAILED, null, detail);
        }
        if (out.state() == RecoveryState.BRAKING || out.state() == RecoveryState.AIRBORNE_RECOVERY) {
            NavigationExecutionController.Output control = new NavigationExecutionController.Output(
                    NavigationExecutionController.State.RUNNING, out.forward(), out.sideways(),
                    out.yawDegrees(), null, 0, false, "recovery " + out.state(), out.jump(),
                    NavigationExecutionController.ActionPhase.NONE, null);
            detail = "recovery " + out.state();
            return new Step(Phase.RUNNING, control, detail);
        }
        detail = "recovery " + out.state() + " " + out.detail();
        return new Step(Phase.RECOVERING, null, detail);
    }

    /** Re-plans for a new goal against the already collected snapshot without re-collecting. */
    public void retry(GoalSpec newGoal) {
        if (newGoal == null) throw new IllegalArgumentException("goal required");
        if (collector == null || !collector.isComplete() || !collector.isConsistent()) {
            throw new IllegalStateException("no consistent collected snapshot to retry on");
        }
        cancelPlanning();
        clearRecovery();
        this.goalSpec = newGoal;
        this.controller = newController();
        this.planned = false;
        this.failed = false;
        this.terminal = false;
        this.detail = "";
    }

    /** Drops the collected snapshot and plan; the next tick starts collection from scratch. */
    public void reset(GoalSpec newGoal) {
        if (newGoal == null) throw new IllegalArgumentException("goal required");
        this.goalSpec = newGoal;
        cancelPlanning();
        clearRecovery();
        this.collector = null;
        this.coverage = null;
        this.planVersion = null;
        this.controller = newController();
        this.planned = false;
        this.failed = false;
        this.terminal = false;
        this.collectionRestarts = 0;
        this.detail = "";
    }

    private void clearRecovery() {
        recovering = false;
        recovery = null;
        if (recoveryPorts != null) {
            recoveryPorts.shutdown();
            recoveryPorts = null;
        }
    }

    private void cancelPlanning() {
        if (coordinator != null) {
            coordinator.cancelActive();
        }
        pending = null;
        pendingMode = null;
        planning = false;
    }

    public void release() {
        cancelPlanning();
        clearRecovery();
        plannerExecutor.shutdownNow();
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
