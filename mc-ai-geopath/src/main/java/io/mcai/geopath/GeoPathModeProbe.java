package io.mcai.geopath;

import com.google.gson.JsonObject;
import io.geopath3d.action.Action;
import io.geopath3d.action.ActionKind;
import io.geopath3d.action.ActionMotionChecker;
import io.geopath3d.action.ActionTrajectory;
import io.geopath3d.action.ActionTrajectoryVerifier;
import io.geopath3d.action.JumpDynamics;
import io.geopath3d.action.MotionParameters;
import io.geopath3d.action.SnapshotMotionQuery;
import io.geopath3d.runtime.ChunkCoverage;
import io.geopath3d.runtime.LocalSupportQuery;
import io.geopath3d.runtime.NavigationExecutionController;
import io.geopath3d.runtime.RegionVersion;
import io.geopath3d.runtime.TemporalActionPlanner;
import io.geopath3d.runtime.WorldStateSource;
import io.geopath3d.api.Capabilities;
import io.geopath3d.api.GeoPath3D;
import io.geopath3d.api.MovementMode;
import io.geopath3d.api.PlannerRequest;
import io.geopath3d.planning.PathResult;
import io.geopath3d.planning.PathStatus;
import io.geopath3d.collision.ContactPolicy;
import io.geopath3d.environment.CollisionWorld;
import io.geopath3d.environment.EnvironmentSnapshot;
import io.geopath3d.geometry.AABB;
import io.geopath3d.geometry.BoxShape;
import io.geopath3d.math.Vector3;
import io.geopath3d.motion.MotionState;
import io.geopath3d.movement.MovementProfile;
import io.geopath3d.runtime.IncrementalSnapshotCollector;
import io.geopath3d.runtime.MinecraftPlayerProfiles;
import io.mcai.bridge.protocol.BridgeClient;
import io.mcai.bridge.protocol.BridgeEndpoint;
import io.mcai.bridge.protocol.PlayerState;

import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.util.ArrayList;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Set;

/**
 * Real-client probe for the GeoPath3D SPRINT/SNEAK capability checklist (§2):
 *
 *  - raw steady-state ground speed of WALK/SPRINT/SNEAK/SNEAK+SPRINT with per-tick deltas;
 *  - sprint-jump boost, sneak-jump without boost, sneak+sprint treated as sneak;
 *  - real-client rest-to-rest trajectories replayed through ActionTrajectoryVerifier/JumpDynamics
 *    (with per-tick error logging) and tampered-mode actions rejected;
 *  - a 1.50-block ceiling gap (SNEAK passes, WALK/SPRINT blocked) and the closest sub-1.50 gap
 *    the vanilla block grid can build (carpet + top slab = 1.4375), SNEAK blocked;
 *  - an elevated 3x3 platform: SNEAK edge protection in 8 directions, WALK/SPRINT fall,
 *    sneakEdgeBackOff=0 simulation falls;
 *  - applied-input writeback (agent player_state input* fields) during navigation moves,
 *    pause/arrival clearing, and the capabilities gate (SPRINT/SNEAK remain UNSUPPORTED).
 */
public final class GeoPathModeProbe {
    private static final int STEADY_WARMUP_TICKS = 30;
    private static final int STEADY_SAMPLE_TICKS = 40;
    private static final int JUMP_WARMUP_TICKS = 25;
    private static final int EDGE_TICKS = 80;
    private static final double SPEED_TOLERANCE_FRACTION = 0.05;
    private static final double WALK_SPEED_MIN = 0.19;
    private static final double WALK_SPEED_MAX = 0.24;
    private static final double JUMP_BOOST_TOLERANCE = 0.02;
    private static final double SNEAK_HEIGHT_TOLERANCE = 0.02;
    private static final double SNEAK_EYE_TOLERANCE = 0.03;

    private GeoPathModeProbe() {
    }

    public static void main(String[] args) {
        try {
            int code = run(args);
            if (code != 0) System.exit(code);
        } catch (Exception e) {
            System.err.println("GEO_MODE_PROBE_ERROR " + e);
            System.exit(2);
        }
    }

    /** One player_state including the agent's applied-input echo. */
    private record Tick(PlayerState state, float inForward, float inSideways, boolean inJump,
                        boolean inSneak, boolean inSprint, long tickDelta) {
    }

    private record EnvData(EnvironmentSnapshot snapshot, ChunkCoverage coverage, RegionVersion version,
                           int minX, int minY, int minZ, int maxX, int maxY, int maxZ) {
    }

    private record SteadyResult(String label, boolean sneak, boolean sprint, double speed,
                               double minDx, double maxDx, int badFlags, int tickGaps,
                               double height, double eyeHeight, boolean sneaking, boolean sprinting) {
    }

    private record JumpResult(String label, double groundDx, double jumpDx, double boost,
                              boolean airborne, double height) {
    }

    static int run(String[] args) throws Exception {
        if (args.length < 3) {
            throw new IllegalArgumentException(
                    "usage: GeoPathModeProbe <endpoint.json> [timeoutSeconds] <arenaDir>");
        }
        Path endpointFile = Path.of(args[0]);
        long budgetMs = (args.length > 1 ? Long.parseLong(args[1]) : 240) * 1000L;
        Path arenaDir = Path.of(args[2]);
        long endpointDeadline = System.currentTimeMillis() + budgetMs;
        while (!Files.isRegularFile(endpointFile)) {
            if (System.currentTimeMillis() > endpointDeadline) throw new java.io.IOException("endpoint file not found");
            Thread.sleep(200);
        }
        BridgeEndpoint endpoint = BridgeEndpoint.read(endpointFile);
        BridgeWorldStateSource source = new BridgeWorldStateSource();
        List<String> failures = new ArrayList<>();
        try (BridgeClient client = BridgeClient.connect(endpoint)) {
            System.out.println("GEO_MODE_PROBE_HELLO " + client.hello());
            PlayerState start = waitForStart(client, source, System.currentTimeMillis() + budgetMs);
            if (start == null) {
                System.err.println("GEO_MODE_PROBE_FAILED player never became controllable");
                return 1;
            }
            int bx = (int) Math.floor(start.x());
            int by = (int) Math.floor(start.y());
            int bz = (int) Math.floor(start.z());
            int minX = bx - 4, maxX = bx + 10;
            int minY = by - 4, maxY = by + 4;
            int minZ = bz - 6, maxZ = bz + 6;
            if (!requestAndWait(client, source, "mode1", minX, minY, minZ, maxX, maxY, maxZ,
                    System.currentTimeMillis() + 30000L)) {
                System.err.println("GEO_MODE_PROBE_FAILED no blocks_snapshot");
                return 1;
            }
            Arena arena = new Arena(arenaDir);
            System.out.println(String.format(Locale.ROOT,
                    "GEO_MODE_PROBE_ARENA bx=%d by=%d bz=%d region=%d,%d,%d..%d,%d,%d",
                    bx, by, bz, minX, minY, minZ, maxX, maxY, maxZ));
            double cx = bx + 0.5;
            double cz = bz + 0.5;
            double homeY = by;
            // Flat-ground snapshot for the replay/verifier phase (before any arena edits).
            if (tpHome(arena, client, source, cx, homeY, cz, -90f) == null) {
                System.err.println("GEO_MODE_PROBE_FAILED player never settled at home");
                return 1;
            }
            EnvData envFlatData = collectEnv(source, minX, minY, minZ, maxX, maxY, maxZ);
            EnvironmentSnapshot envFlat = envFlatData.snapshot();

            // ---------------------------------------------------------------- 2.2 / 2.4 steady speed
            SteadyResult walk = steady(arena, client, source, bx, by, bz, "WALK", false, false);
            SteadyResult sprint = steady(arena, client, source, bx, by, bz, "SPRINT", false, true);
            SteadyResult sneak = steady(arena, client, source, bx, by, bz, "SNEAK", true, false);
            SteadyResult sneakSprint = steady(arena, client, source, bx, by, bz, "SNEAK_SPRINT", true, true);
            double sprintRatio = walk.speed == 0 ? 0 : sprint.speed / walk.speed;
            double sneakRatio = walk.speed == 0 ? 0 : sneak.speed / walk.speed;
            double sneakSprintRatio = walk.speed == 0 ? 0 : sneakSprint.speed / walk.speed;
            System.out.println(String.format(Locale.ROOT,
                    "GEO_MODE_PROBE_STEADY_SUMMARY walk=%.4f sprint=%.4f sneak=%.4f sneakSprint=%.4f "
                            + "sprintRatio=%.4f sneakRatio=%.4f sneakSprintRatio=%.4f tol=%.2f",
                    walk.speed, sprint.speed, sneak.speed, sneakSprint.speed,
                    sprintRatio, sneakRatio, sneakSprintRatio, SPEED_TOLERANCE_FRACTION));
            if (walk.speed < WALK_SPEED_MIN || walk.speed > WALK_SPEED_MAX) {
                failures.add("WALK steady speed out of vanilla range [" + WALK_SPEED_MIN + ","
                        + WALK_SPEED_MAX + "]: " + walk.speed);
            }
            double minSprintRatio = 1.3 * (1 - SPEED_TOLERANCE_FRACTION);
            double maxSprintRatio = 1.3 * (1 + SPEED_TOLERANCE_FRACTION);
            if (sprintRatio < minSprintRatio || sprintRatio > maxSprintRatio) {
                failures.add("SPRINT/WALK ratio " + sprintRatio + " outside [" + minSprintRatio + "," + maxSprintRatio + "]");
            }
            double minSneakRatio = 0.3 * (1 - SPEED_TOLERANCE_FRACTION);
            double maxSneakRatio = 0.3 * (1 + SPEED_TOLERANCE_FRACTION);
            if (sneakRatio < minSneakRatio || sneakRatio > maxSneakRatio) {
                failures.add("SNEAK/WALK ratio " + sneakRatio + " outside [" + minSneakRatio + "," + maxSneakRatio + "]");
            }
            if (sneakSprintRatio < minSneakRatio || sneakSprintRatio > maxSneakRatio) {
                failures.add("SNEAK_SPRINT/WALK ratio " + sneakSprintRatio + " outside [" + minSneakRatio + "," + maxSneakRatio + "]");
            }
            for (SteadyResult r : List.of(walk, sprint, sneak, sneakSprint)) {
                if (r.badFlags != 0) failures.add(r.label + " steady input echo flags mismatched ticks=" + r.badFlags);
                if (r.tickGaps != 0) failures.add(r.label + " steady tick gaps=" + r.tickGaps);
            }
            if (!sprint.sprinting) failures.add("SPRINT player_state.sprinting not true");
            if (sneak.sneaking != true) failures.add("SNEAK player_state.sneaking not true");
            if (Math.abs(sneak.height - 1.5) > SNEAK_HEIGHT_TOLERANCE) {
                failures.add("SNEAK bbox height " + sneak.height + " != 1.5");
            }
            if (Math.abs(sneak.eyeHeight - 1.27) > SNEAK_EYE_TOLERANCE) {
                failures.add("SNEAK eyeHeight " + sneak.eyeHeight + " != ~1.27");
            }
            if (!sneakSprint.sneaking) failures.add("SNEAK_SPRINT player_state.sneaking not true");
            if (sneakSprint.sprinting) failures.add("SNEAK_SPRINT player_state.sprinting must be false");
            double minSneakSprintSpeed = 0.3 * walk.speed * (1 - SPEED_TOLERANCE_FRACTION);
            double maxSneakSprintSpeed = 0.3 * walk.speed * (1 + SPEED_TOLERANCE_FRACTION);
            if (sneakSprint.speed < minSneakSprintSpeed || sneakSprint.speed > maxSneakSprintSpeed) {
                failures.add("SNEAK_SPRINT speed " + sneakSprint.speed + " outside sneak range");
            }
            System.out.println(String.format(Locale.ROOT,
                    "GEO_MODE_PROBE_SPRINT_CHECK ratio=%.4f range=[%.4f,%.4f] sprinting=%s",
                    sprintRatio, minSprintRatio, maxSprintRatio, sprint.sprinting));
            System.out.println(String.format(Locale.ROOT,
                    "GEO_MODE_PROBE_SNEAK_CHECK ratio=%.4f range=[%.4f,%.4f] sneaking=%s height=%.3f eyeHeight=%.3f",
                    sneakRatio, minSneakRatio, maxSneakRatio, sneak.sneaking, sneak.height, sneak.eyeHeight));

            // ---------------------------------------------------------------- 2.3 jumps
            JumpResult walkJump = jump(arena, client, source, bx, by, bz, "WALK", false, false);
            JumpResult sprintJump = jump(arena, client, source, bx, by, bz, "SPRINT", false, true);
            JumpResult sneakJump = jump(arena, client, source, bx, by, bz, "SNEAK", true, false);
            JumpResult sneakSprintJump = jump(arena, client, source, bx, by, bz, "SNEAK_SPRINT", true, true);
            if (!walkJump.airborne) failures.add("WALK jump never became airborne");
            if (!sprintJump.airborne) failures.add("SPRINT jump never became airborne");
            if (!sneakJump.airborne) failures.add("SNEAK jump never became airborne");
            if (!sneakSprintJump.airborne) failures.add("SNEAK_SPRINT jump never became airborne");
            if (Math.abs(walkJump.boost) > JUMP_BOOST_TOLERANCE) {
                failures.add("WALK jump boost " + walkJump.boost + " != 0");
            }
            if (Math.abs(sprintJump.boost - 0.2) > JUMP_BOOST_TOLERANCE) {
                failures.add("SPRINT jump boost " + sprintJump.boost + " != 0.2");
            }
            if (Math.abs(sneakJump.boost) > JUMP_BOOST_TOLERANCE) {
                failures.add("SNEAK jump boost " + sneakJump.boost + " != 0");
            }
            if (Math.abs(sneakSprintJump.boost) > JUMP_BOOST_TOLERANCE) {
                failures.add("SNEAK_SPRINT jump boost " + sneakSprintJump.boost + " != 0");
            }
            System.out.println(String.format(Locale.ROOT,
                    "GEO_MODE_PROBE_JUMP_SUMMARY walkBoost=%.4f sprintBoost=%.4f sneakBoost=%.4f "
                            + "sneakSprintBoost=%.4f sprintVsWalkJumpDx=%.4f tol=%.3f",
                    walkJump.boost, sprintJump.boost, sneakJump.boost, sneakSprintJump.boost,
                    sprintJump.jumpDx - walkJump.jumpDx, JUMP_BOOST_TOLERANCE));

            // ---------------------------------------------------------------- 2.7 replay/tamper + 2.9 gate
            runReplayAndGate(client, source, arena, envFlat, bx, by, bz, failures);

            // ---------------------------------------------------------------- 2.8/2.9 output writeback + capability gate
            EnvData envOutput = collectEnv(source, minX, minY, minZ, maxX, maxY, maxZ);
            runOutputGateChecks(arena, client, source, envOutput, bx, by, bz, failures);

            // ---------------------------------------------------------------- 2.6 ceiling gaps
            runGapScenarios(arena, client, source, bx, by, bz, failures);

            // ---------------------------------------------------------------- 2.5 platform edge + replay/backoff
            EnvData envPlatformData = buildPlatformArena(arena, client, source, bx, by, bz);
            runPlatformScenarios(arena, client, source, envPlatformData.snapshot(), bx, by, bz, failures);

            if (!failures.isEmpty()) {
                for (String failure : failures) {
                    System.err.println("GEO_MODE_PROBE_FAILED " + failure);
                }
                return 1;
            }
            System.out.println("GEO_MODE_PROBE_OK");
            return 0;
        }
    }

    // ---------------------------------------------------------------------------------- steady speed

    private static SteadyResult steady(Arena arena, BridgeClient client, BridgeWorldStateSource source,
                                       int bx, int by, int bz, String label, boolean sneak, boolean sprint)
            throws Exception {
        double cx = bx + 0.5;
        double cz = bz + 0.5;
        if (tpHome(arena, client, source, cx, by, cz, -90f) == null) {
            throw new java.io.IOException("never settled before steady " + label);
        }
        client.send(BridgeClient.setInput(1, 0, false, sneak, sprint));
        Tick last = null;
        for (int i = 0; i < STEADY_WARMUP_TICKS; i++) {
            last = nextTick(client, source);
            if (last == null) throw new java.io.IOException("bridge closed warming up " + label);
        }
        double sum = 0;
        double minDx = Double.POSITIVE_INFINITY;
        double maxDx = Double.NEGATIVE_INFINITY;
        int badFlags = 0;
        int tickGaps = 0;
        double minH = Double.POSITIVE_INFINITY, maxH = 0;
        double minEye = Double.POSITIVE_INFINITY, maxEye = 0;
        boolean sneaking = true, sprinting = true;
        boolean expectSneak = sneak;
        boolean expectSprint = sprint && !sneak;
        for (int i = 0; i < STEADY_SAMPLE_TICKS; i++) {
            Tick t = nextTick(client, source);
            if (t == null) throw new java.io.IOException("bridge closed sampling " + label);
            long delta = t.state.tick() - last.state.tick();
            if (delta != 1) tickGaps++;
            double dx = (t.state.x() - last.state.x()) / Math.max(1, delta);
            sum += dx;
            minDx = Math.min(minDx, dx);
            maxDx = Math.max(maxDx, dx);
            if (t.inForward < 0.99f || t.inSneak != expectSneak || t.inSprint != expectSprint) badFlags++;
            minH = Math.min(minH, t.state.height());
            maxH = Math.max(maxH, t.state.height());
            minEye = Math.min(minEye, t.state.eyeHeight());
            maxEye = Math.max(maxEye, t.state.eyeHeight());
            sneaking &= t.state.sneaking();
            sprinting &= t.state.sprinting();
            System.out.println(String.format(Locale.ROOT,
                    "GEO_MODE_PROBE_STEADY_TICK label=%s i=%d tick=%d dx=%.5f x=%.4f z=%.4f "
                            + "vx=%.5f onGround=%s sneaking=%s sprinting=%s inFwd=%.2f inSneak=%s inSprint=%s height=%.3f eye=%.3f",
                    label, i, t.state.tick(), dx, t.state.x(), t.state.z(), t.state.vx(),
                    t.state.onGround(), t.state.sneaking(), t.state.sprinting(),
                    t.inForward, t.inSneak, t.inSprint, t.state.height(), t.state.eyeHeight()));
            last = t;
        }
        client.send(BridgeClient.releaseInput());
        double speed = sum / STEADY_SAMPLE_TICKS;
        System.out.println(String.format(Locale.ROOT,
                "GEO_MODE_PROBE_STEADY label=%s speed=%.5f minDx=%.5f maxDx=%.5f height=%.3f..%.3f "
                        + "eye=%.3f..%.3f sneaking=%s sprinting=%s badFlags=%d tickGaps=%d",
                label, speed, minDx, maxDx, minH, maxH, minEye, maxEye, sneaking, sprinting, badFlags, tickGaps));
        return new SteadyResult(label, sneak, sprint, speed, minDx, maxDx, badFlags, tickGaps,
                maxH, maxEye, sneaking, sprinting);
    }

    // ---------------------------------------------------------------------------------- jump boost

    private static JumpResult jump(Arena arena, BridgeClient client, BridgeWorldStateSource source,
                                   int bx, int by, int bz, String label, boolean sneak, boolean sprint)
            throws Exception {
        double cx = bx + 0.5;
        double cz = bz + 0.5;
        if (tpHome(arena, client, source, cx, by, cz, -90f) == null) {
            throw new java.io.IOException("never settled before jump " + label);
        }
        client.send(BridgeClient.setInput(1, 0, false, sneak, sprint));
        Tick prev = null;
        for (int i = 0; i < JUMP_WARMUP_TICKS; i++) {
            prev = nextTick(client, source);
            if (prev == null) throw new java.io.IOException("bridge closed warming up jump " + label);
        }
        // Request a one-tick jump while keeping the forward/sprint/sneak flags.
        client.send(BridgeClient.setInput(1, 0, true, sneak, sprint));
        Tick jumpTick = null;
        Tick before = null;
        for (int i = 0; i < 12; i++) {
            Tick t = nextTick(client, source);
            if (t == null) throw new java.io.IOException("bridge closed waiting for jump " + label);
            if (t.inJump && t.state.onGround()) {
                jumpTick = t;
                before = prev;
                // Release the jump button right after the tick that applied it.
                client.send(BridgeClient.setInput(1, 0, false, sneak, sprint));
                break;
            }
            prev = t;
        }
        if (jumpTick == null) {
            client.send(BridgeClient.releaseInput());
            System.out.println("GEO_MODE_PROBE_JUMP label=" + label + " missingJumpTick=true");
            return new JumpResult(label, Double.NaN, Double.NaN, Double.NaN, false, Double.NaN);
        }
        Tick next = nextTick(client, source);
        if (next == null) throw new java.io.IOException("bridge closed after jump " + label);
        double groundDx = jumpTick.state.x() - before.state.x();
        double jumpDx = next.state.x() - jumpTick.state.x();
        double boost = jumpDx - groundDx;
        boolean airborne = !jumpTick.state.onGround() || !next.state.onGround() || next.state.y() > jumpTick.state.y() + 0.01;
        System.out.println(String.format(Locale.ROOT,
                "GEO_MODE_PROBE_JUMP_TICK label=%s before=%.4f,%.4f,%.4f ground=%s jump=%.4f,%.4f,%.4f onGround=%s "
                        + "next=%.4f,%.4f,%.4f onGround=%s vy=%.4f inJump=%s",
                label, before.state.x(), before.state.y(), before.state.z(), before.state.onGround(),
                jumpTick.state.x(), jumpTick.state.y(), jumpTick.state.z(), jumpTick.state.onGround(),
                next.state.x(), next.state.y(), next.state.z(), next.state.onGround(), next.state.vy(), jumpTick.inJump));
        System.out.println(String.format(Locale.ROOT,
                "GEO_MODE_PROBE_JUMP label=%s groundDx=%.5f jumpDx=%.5f boost=%.5f airborne=%s height=%.3f",
                label, groundDx, jumpDx, boost, airborne, jumpTick.state.height()));
        client.send(BridgeClient.releaseInput());
        // Let the player land before the next teleport.
        for (int i = 0; i < 60; i++) {
            Tick t = nextTick(client, source);
            if (t == null) break;
            if (t.state.onGround()) break;
        }
        return new JumpResult(label, groundDx, jumpDx, boost, airborne, jumpTick.state.height());
    }

    // ---------------------------------------------------------------------------------- replay / gate

    private record ReplayResult(MovementMode mode, int ticks, ActionTrajectoryVerifier.Result verify,
                                double maxPosError, double maxVelError, int onGroundMismatches,
                                boolean paramsHasMode) {
    }

    private static ReplayResult replayFlat(Arena arena, BridgeClient client, BridgeWorldStateSource source,
                                           EnvironmentSnapshot env, int bx, int by, int bz,
                                           MovementMode mode, List<String> failures) throws Exception {
        double cx = bx + 0.5;
        double cz = bz + 0.5;
        boolean sneak = mode == MovementMode.SNEAK;
        boolean sprint = mode == MovementMode.SPRINT;
        Tick start = tpHome(arena, client, source, cx, by, cz, -90f);
        if (start == null) {
            failures.add(mode + " replay start did not settle at home");
            throw new java.io.IOException("replay start state unavailable " + mode);
        }
        // Capture a rest-to-rest segment with applied-input echo.
        List<Tick> capture = new ArrayList<>();
        capture.add(start);
        client.send(BridgeClient.setInput(1, 0, false, sneak, sprint));
        for (int i = 0; i < 10; i++) {
            Tick t = nextTick(client, source);
            if (t == null) throw new java.io.IOException("bridge closed during replay forward " + mode);
            capture.add(t);
        }
        client.send(BridgeClient.releaseInput());
        long endWait = System.currentTimeMillis() + 8000L;
        while (System.currentTimeMillis() < endWait) {
            Tick t = nextTick(client, source);
            if (t == null) break;
            capture.add(t);
            if (t.state.onGround() && Math.hypot(t.state.vx(), t.state.vz()) < 1e-9
                    && t.inForward < 0.01f && !t.inJump) {
                break;
            }
        }
        Tick last = capture.get(capture.size() - 1);
        if (!last.state.onGround() || Math.hypot(last.state.vx(), last.state.vz()) > 1e-9 || last.inForward > 0.01f) {
            failures.add(mode + " replay capture did not end at rest (v=" + last.state.vx() + "," + last.state.vz() + ")");
        }
        int n = capture.size() - 1;
        List<ActionTrajectory.Sample> samples = new ArrayList<>(capture.size());
        for (int i = 0; i < capture.size(); i++) {
            Tick t = capture.get(i);
            ActionTrajectory.Control control = i == 0
                    ? ActionTrajectory.Control.NONE
                    : new ActionTrajectory.Control(capture.get(i - 1).inForward,
                            capture.get(i - 1).inSideways, capture.get(i - 1).inJump);
            samples.add(new ActionTrajectory.Sample(i,
                    new Vector3(t.state.x(), t.state.y(), t.state.z()),
                    new Vector3(t.state.vx(), t.state.vy(), t.state.vz()),
                    t.state.onGround(), control));
        }
        ActionTrajectory trajectory = new ActionTrajectory(samples);
        float yaw = start.state.yaw();
        Map<String, String> params = mode == MovementMode.WALK
                ? Map.of("yaw", String.valueOf(yaw))
                : Map.of("yaw", String.valueOf(yaw), "mode", mode.name());
        Action action = new Action(ActionKind.WALK, samples.get(0).position(), samples.get(samples.size() - 1).position(),
                n, samples.get(0).velocity(), samples.get(samples.size() - 1).velocity(),
                MotionState.GROUNDED, MotionState.GROUNDED, trajectory, params, 0.0);
        MovementProfile profile = profileFor(start.state, env, mode);
        CollisionWorld world = new CollisionWorld(env);
        ActionTrajectoryVerifier.Result verify =
                new ActionTrajectoryVerifier(world, profile, ContactPolicy.ALLOW_TOUCHING).verify(action);

        // Independent per-tick JumpDynamics replay error report.
        MotionParameters motion = profile.motion();
        var envQuery = profile.environmentQuery() != null
                ? profile.environmentQuery() : io.geopath3d.action.EnvironmentMotionQuery.constant(motion);
        double maxPosError = 0;
        double maxVelError = 0;
        int onGroundMismatch = 0;
        for (int i = 1; i < samples.size(); i++) {
            ActionTrajectory.Sample prev = samples.get(i - 1);
            Tick prevTick = capture.get(i - 1);
            JumpDynamics.State state = new JumpDynamics.State(prev.position(), prev.velocity(),
                    prev.onGround(), yaw, mode == MovementMode.SPRINT, mode == MovementMode.SNEAK);
            ActionTrajectory.Control c = samples.get(i).control();
            JumpDynamics.StepResult step = JumpDynamics.step(motion, world, profile.collisionShape(), state,
                    new JumpDynamics.TickInput(c.forward(), c.sideways(), c.jumping()), 100, envQuery);
            if (!step.ok()) {
                failures.add(mode + " JumpDynamics replay unsupported at tick " + i + ": " + step.reason());
                break;
            }
            JumpDynamics.State nextState = step.state();
            ActionTrajectory.Sample expected = samples.get(i);
            maxPosError = Math.max(maxPosError, nextState.position().distance(expected.position()));
            maxVelError = Math.max(maxVelError, nextState.velocity().distance(expected.velocity()));
            if (nextState.onGround() != expected.onGround()) onGroundMismatch++;
        }
        System.out.println(String.format(Locale.ROOT,
                "GEO_MODE_PROBE_REPLAY mode=%s ticks=%d status=%s maxPosError=%.6g maxVelError=%.6g "
                        + "onGroundMismatches=%d tolerance=1e-6 paramsHasMode=%s reason=%s",
                mode.name(), n, verify.status(), maxPosError, maxVelError, onGroundMismatch,
                params.containsKey("mode"), verify.reason()));
        if (verify.status() != ActionTrajectoryVerifier.Status.VALID) {
            failures.add(mode + " ActionTrajectoryVerifier " + verify.status() + ": " + verify.reason());
        }
        if (maxPosError > 1e-6 || maxVelError > 1e-6 || onGroundMismatch > 0) {
            failures.add(mode + " JumpDynamics replay error too large pos=" + maxPosError + " vel=" + maxVelError
                    + " onGroundMismatch=" + onGroundMismatch);
        }
        // Tampered mode must be INVALID.
        String tamperedMode = mode == MovementMode.WALK ? "SPRINT" : "WALK";
        Map<String, String> badParams = new java.util.HashMap<>(params);
        badParams.put("mode", tamperedMode);
        Action tampered = new Action(ActionKind.WALK, action.start(), action.end(), action.ticks(),
                action.initialVelocity(), action.terminalVelocity(), action.startState(), action.endState(),
                action.trajectory(), badParams, action.cost());
        ActionTrajectoryVerifier.Result bad = new ActionTrajectoryVerifier(world, profile, ContactPolicy.ALLOW_TOUCHING)
                .verify(tampered);
        Map<String, String> bogusParams = new java.util.HashMap<>(params);
        bogusParams.put("mode", "BOGUS");
        Action bogus = new Action(ActionKind.WALK, action.start(), action.end(), action.ticks(),
                action.initialVelocity(), action.terminalVelocity(), action.startState(), action.endState(),
                action.trajectory(), bogusParams, action.cost());
        ActionTrajectoryVerifier.Result bogusResult = new ActionTrajectoryVerifier(world, profile,
                ContactPolicy.ALLOW_TOUCHING).verify(bogus);
        System.out.println(String.format(Locale.ROOT,
                "GEO_MODE_PROBE_REPLAY_TAMPER original=%s tamper=%s status=%s bogusStatus=%s",
                mode.name(), tamperedMode, bad.status(), bogusResult.status()));
        if (bad.status() != ActionTrajectoryVerifier.Status.INVALID) {
            failures.add(mode + " tampered mode " + tamperedMode + " was not INVALID: " + bad.status());
        }
        if (bogusResult.status() != ActionTrajectoryVerifier.Status.INVALID) {
            failures.add(mode + " bogus mode was not INVALID: " + bogusResult.status());
        }
        return new ReplayResult(mode, n, verify, maxPosError, maxVelError, onGroundMismatch, params.containsKey("mode"));
    }

    private static void runReplayAndGate(BridgeClient client, BridgeWorldStateSource source, Arena arena,
                                         EnvironmentSnapshot env, int bx, int by, int bz,
                                         List<String> failures) throws Exception {
        double cx = bx + 0.5;
        double cz = bz + 0.5;
        Capabilities caps = new GeoPath3D().capabilities();
        boolean sprintDeclared = caps.supportedMovementModes().contains(MovementMode.SPRINT);
        boolean sneakDeclared = caps.supportedMovementModes().contains(MovementMode.SNEAK);
        boolean swimAbsent = !caps.supportedMovementModes().contains(MovementMode.SWIM);
        boolean climbAbsent = !caps.supportedMovementModes().contains(MovementMode.CLIMB);
        if (!sprintDeclared || !sneakDeclared) {
            failures.add("capabilities gate: SPRINT/SNEAK must be declared after 0.5.0 pin: "
                    + caps.supportedMovementModes());
        }
        if (!swimAbsent || !climbAbsent) failures.add("capabilities gate: SWIM/CLIMB must stay UNSUPPORTED");
        System.out.println("GEO_MODE_PROBE_CAPABILITY_GATE supportedModes=" + caps.supportedMovementModes()
                + " sprintDeclared=" + sprintDeclared + " sneakDeclared=" + sneakDeclared
                + " swimAbsent=" + swimAbsent + " climbAbsent=" + climbAbsent
                + " note=capabilities-from-geopath-0.5.0");

        boolean swimRejected = false;
        boolean climbRejected = false;
        // Build a real player profile from a fresh state to test ActionMotionChecker mode rejection.
        Tick probeState = tpHome(arena, client, source, cx, by, cz, -90f);
        if (probeState != null) {
            MovementProfile profile = profileFor(probeState.state, env, MovementMode.WALK);
            CollisionWorld world = new CollisionWorld(env);
            try {
                new ActionMotionChecker(world, profile, true, MovementMode.SWIM);
            } catch (IllegalArgumentException expected) {
                swimRejected = true;
            }
            try {
                new ActionMotionChecker(world, profile, true, MovementMode.CLIMB);
            } catch (IllegalArgumentException expected) {
                climbRejected = true;
            }
        } else {
            failures.add("capability gate probe state not settled");
        }
        if (!swimRejected) failures.add("ActionMotionChecker accepted SWIM");
        if (!climbRejected) failures.add("ActionMotionChecker accepted CLIMB");
        System.out.println("GEO_MODE_PROBE_MODE_REJECT swimRejected=" + swimRejected
                + " climbRejected=" + climbRejected);

        ReplayResult walkReplay = replayFlat(arena, client, source, env, bx, by, bz, MovementMode.WALK, failures);
        if (walkReplay.paramsHasMode) failures.add("WALK action params must not contain mode");
        ReplayResult sprintReplay = replayFlat(arena, client, source, env, bx, by, bz, MovementMode.SPRINT, failures);
        ReplayResult sneakReplay = replayFlat(arena, client, source, env, bx, by, bz, MovementMode.SNEAK, failures);
        if (!sprintReplay.paramsHasMode) failures.add("SPRINT action params missing mode");
        if (!sneakReplay.paramsHasMode) failures.add("SNEAK action params missing mode");
        // Reset player to home for the next phase (replay leaves the player wherever it stopped).
        if (tpHome(arena, client, source, cx, by, cz, -90f) == null) {
            failures.add("player did not settle after replay");
        }
    }

    // ---------------------------------------------------------------------------------- 2.8 outputs + 2.9 gate

    private static void runOutputGateChecks(Arena arena, BridgeClient client, BridgeWorldStateSource source,
                                            EnvData envData, int bx, int by, int bz,
                                            List<String> failures) throws Exception {
        double cx = bx + 0.5;
        double cz = bz + 0.5;
        boolean sprintAllowed = false;
        boolean sneakAllowed = false;
        for (MovementMode mode : new MovementMode[]{MovementMode.SPRINT, MovementMode.SNEAK}) {
            Tick settled = tpHome(arena, client, source, cx, by, cz, -90f);
            if (settled == null) {
                failures.add(mode + " adapter-mode start state unavailable");
                continue;
            }
            GeoPathNavigationSession session = new GeoPathNavigationSession(source,
                    new io.geopath3d.api.goal.GoalSpec.WorldPosition(new Vector3(cx + 3.0, by, cz)),
                    envData.minX, envData.minY, envData.minZ, envData.maxX, envData.maxY, envData.maxZ, 512, mode);
            GeoPathNavigationSession.Step step = null;
            boolean allowed = false;
            for (int i = 0; i < 1000; i++) {
                Tick t = nextTick(client, source);
                if (t == null) break;
                step = session.tick(t.state, t.state.tick(), false);
                if (step.phase() == GeoPathNavigationSession.Phase.RUNNING) {
                    allowed = true;
                    break;
                }
                if (step.phase() == GeoPathNavigationSession.Phase.FAILED) break;
            }
            if (mode == MovementMode.SPRINT) sprintAllowed = allowed; else sneakAllowed = allowed;
            session.release();
        }
        boolean swimGated = false;
        boolean climbGated = false;
        for (MovementMode mode : new MovementMode[]{MovementMode.SWIM, MovementMode.CLIMB}) {
            Tick settled = tpHome(arena, client, source, cx, by, cz, -90f);
            if (settled == null) continue;
            GeoPathNavigationSession session = new GeoPathNavigationSession(source,
                    new io.geopath3d.api.goal.GoalSpec.WorldPosition(new Vector3(cx + 3.0, by, cz)),
                    envData.minX, envData.minY, envData.minZ, envData.maxX, envData.maxY, envData.maxZ, 512, mode);
            GeoPathNavigationSession.Step step = null;
            for (int i = 0; i < 1000; i++) {
                Tick t = nextTick(client, source);
                if (t == null) break;
                step = session.tick(t.state, t.state.tick(), false);
                if (step.phase() == GeoPathNavigationSession.Phase.FAILED) break;
            }
            boolean rejected = step != null && step.phase() == GeoPathNavigationSession.Phase.FAILED
                    && session.detail().contains("not supported by capabilities");
            if (mode == MovementMode.SWIM) swimGated = rejected; else climbGated = rejected;
            session.release();
        }
        if (!sprintAllowed) failures.add("adapter did not allow declared SPRINT mode");
        if (!sneakAllowed) failures.add("adapter did not allow declared SNEAK mode");
        if (!swimGated) failures.add("capability gate did not reject undeclared SWIM in adapter");
        if (!climbGated) failures.add("capability gate did not reject undeclared CLIMB in adapter");
        System.out.println("GEO_MODE_PROBE_CAPABILITY_GATE_ADAPTER "
                + "adapterSprintAllowed=" + sprintAllowed + " adapterSneakAllowed=" + sneakAllowed
                + " adapterRejectsUndeclaredSwim=" + swimGated
                + " adapterRejectsUndeclaredClimb=" + climbGated
                + " note=adapter-checks-capabilities-before-mode-planning");

        // 0.5.0 facade check: request().mode(SPRINT|SNEAK) builds and plans a path;
        // SWIM/CLIMB are rejected by the facade builder.
        boolean facadeSprintOk = false;
        boolean facadeSneakOk = false;
        boolean facadeSwimRejected = false;
        boolean facadeClimbRejected = false;
        Tick facadeTick = tpHome(arena, client, source, cx, by, cz, -90f);
        if (facadeTick != null) {
            GeoPath3D facade = new GeoPath3D();
            for (MovementMode mode : new MovementMode[]{MovementMode.SPRINT, MovementMode.SNEAK}) {
                MovementProfile profile = profileFor(facadeTick.state, envData.snapshot, mode);
                PlannerRequest request = facade.request()
                        .start(new Vector3(cx, by, cz)).goal(new Vector3(cx + 2.0, by, cz))
                        .profile(profile).environment(envData.snapshot).mode(mode).build();
                PathResult result = facade.plan(request);
                boolean ok = request.mode() == mode && result.path() != null
                        && (result.status() == PathStatus.SUCCESS || result.status() == PathStatus.PARTIAL);
                if (mode == MovementMode.SPRINT) facadeSprintOk = ok; else facadeSneakOk = ok;
                System.out.println(String.format(Locale.ROOT,
                        "GEO_MODE_PROBE_FACADE_MODE mode=%s requestMode=%s status=%s path=%s ok=%s",
                        mode, request.mode(), result.status(), result.path() != null, ok));
            }
            MovementProfile walkProfile = profileFor(facadeTick.state, envData.snapshot, MovementMode.WALK);
            for (MovementMode mode : new MovementMode[]{MovementMode.SWIM, MovementMode.CLIMB}) {
                boolean rejected = false;
                try {
                    facade.request().start(new Vector3(cx, by, cz)).goal(new Vector3(cx + 2.0, by, cz))
                            .profile(walkProfile).environment(envData.snapshot).mode(mode).build();
                } catch (IllegalArgumentException expected) {
                    rejected = true;
                }
                if (mode == MovementMode.SWIM) facadeSwimRejected = rejected; else facadeClimbRejected = rejected;
            }
        } else {
            failures.add("facade mode check state not settled");
        }
        if (!facadeSprintOk) failures.add("facade mode(SPRINT) was not usable");
        if (!facadeSneakOk) failures.add("facade mode(SNEAK) was not usable");
        if (!facadeSwimRejected) failures.add("facade mode(SWIM) was not rejected");
        if (!facadeClimbRejected) failures.add("facade mode(CLIMB) was not rejected");
        System.out.println("GEO_MODE_PROBE_FACADE_SUMMARY sprint=" + facadeSprintOk + " sneak=" + facadeSneakOk
                + " swimRejected=" + facadeSwimRejected + " climbRejected=" + facadeClimbRejected);

        runOutputMode(arena, client, source, envData, bx, by, bz, MovementMode.WALK, "NORMAL", failures);
        runOutputMode(arena, client, source, envData, bx, by, bz, MovementMode.SPRINT, "NORMAL", failures);
        runOutputMode(arena, client, source, envData, bx, by, bz, MovementMode.SNEAK, "NORMAL", failures);
        runOutputMode(arena, client, source, envData, bx, by, bz, MovementMode.SPRINT, "PAUSE", failures);
        runOutputMode(arena, client, source, envData, bx, by, bz, MovementMode.SNEAK, "FAIL", failures);
    }

    private static void runOutputMode(Arena arena, BridgeClient client, BridgeWorldStateSource source,
                                      EnvData envData, int bx, int by, int bz, MovementMode mode, String kind,
                                      List<String> failures) throws Exception {
        double cx = bx + 0.5;
        double cz = bz + 0.5;
        Tick start = tpHome(arena, client, source, cx, by, cz, -90f);
        if (start == null) {
            failures.add("output " + mode + "/" + kind + " start state unavailable");
            return;
        }
        MotionParameters motion = GeoPathNavigationSession.motionFrom(start.state);
        if (motion == null) {
            failures.add("output " + mode + "/" + kind + " missing motion parameters");
            return;
        }
        MovementProfile profile = minecraftProfile(start.state, motion, envData.snapshot, mode);
        CollisionWorld world = new CollisionWorld(envData.snapshot);
        ActionMotionChecker checker = new ActionMotionChecker(world, profile, true, mode);
        TemporalActionPlanner planner = new TemporalActionPlanner(checker, profile, envData.snapshot,
                new TemporalActionPlanner.Config(TemporalActionPlanner.Mode.ASTAR, 20000, 60, 5, 0.2, true));
        long planTick = start.state.tick();
        TemporalActionPlanner.Result plan = planner.plan(new Vector3(cx, by, cz), new Vector3(cx + 3.0, by, cz),
                planTick, List.of(), planTick + 600);
        if (!plan.success() || plan.path() == null) {
            failures.add("output " + mode + "/" + kind + " plan failed: " + plan.reason());
            return;
        }
        io.geopath3d.path.Path path = plan.path();
        int actionCount = 0;
        boolean modeParamsOk = true;
        for (var segment : path.segments()) {
            if (segment.action() == null) continue;
            actionCount++;
            String paramsMode = segment.action().params().get("mode");
            if (mode == MovementMode.WALK) {
                if (paramsMode != null) modeParamsOk = false;
            } else if (!mode.name().equals(paramsMode)) {
                modeParamsOk = false;
            }
        }
        if (actionCount == 0) failures.add("output " + mode + "/" + kind + " path has no actions");
        if (!modeParamsOk) failures.add("output " + mode + "/" + kind + " action params mode mismatch");
        StringBuilder actionSummary = new StringBuilder();
        for (var segment : path.segments()) {
            if (segment.action() == null) continue;
            Action act = segment.action();
            actionSummary.append(act.kind()).append(":").append(act.ticks())
                    .append("(").append(String.format(Locale.ROOT, "%.2f,%.2f->%.2f,%.2f",
                            act.start().x(), act.start().z(), act.end().x(), act.end().z())).append(") ");
        }
        System.out.println(String.format(Locale.ROOT,
                "GEO_MODE_PROBE_OUTPUT_PLAN mode=%s kind=%s start=%.3f,%.3f,%.3f goal=%.3f,%.3f,%.3f actions=[%s]",
                mode, kind, cx, (double) by, cz, cx + 3.0, (double) by, cz, actionSummary.toString().trim()));
        var keys = RegionVersion.pathChunkKeys(path.waypoints(), 0.5);
        RegionVersion scoped = envData.version.subset(keys);
        if (scoped.chunkCount() != keys.size()) {
            failures.add("output " + mode + "/" + kind + " path chunks missing from snapshot version");
            return;
        }
        NavigationExecutionController controller = new NavigationExecutionController();
        controller.start(new NavigationExecutionController.ExecutionHandle(1L, path,
                source.worldIdentity(), source.worldDimension(), scoped, envData.coverage));
        // Drain any player_state backlog accumulated while planning (the probe JVM blocks in
        // TemporalActionPlanner and does not read the bridge socket meanwhile). Without this,
        // the controller loop would consume stale ticks faster than the client ticks and collapse
        // the action's input sequence.
        drainBacklog(client, source);
        boolean sprintOutSeen = false;
        boolean sneakOutSeen = false;
        boolean sprintInputSeen = false;
        boolean sneakInputSeen = false;
        boolean pausedTriggered = false;
        boolean failTriggered = false;
        boolean cleared = false;
        String finalState = "";
        String lastNote = "";
        boolean terminal = false;
        java.util.ArrayDeque<String> trace = new java.util.ArrayDeque<>();
        boolean manual = false;
        for (int ticks = 0; ticks < 1500 && !terminal; ticks++) {
            Tick t = nextTick(client, source);
            if (t == null) break;
            sprintInputSeen |= t.inSprint;
            sneakInputSeen |= t.inSneak;
            if ("PAUSE".equals(kind) && !pausedTriggered && (t.inSprint || t.inSneak)) {
                controller.pause();
                pausedTriggered = true;
            }
            if ("FAIL".equals(kind) && !failTriggered && (t.inSprint || t.inSneak)) {
                manual = true;
                failTriggered = true;
            }
            PlayerState s = t.state;
            io.geopath3d.runtime.PlayerState engine = enginePlayer(s);
            RegionVersion live = RegionVersion.captureForChunks(source, source.worldIdentity(),
                    source.worldDimension(), keys);
            WorldStateSource.ChangeRange range = source.changesBetween(scoped.environmentVersion());
            List<WorldStateSource.BlockChange> changes = range == null ? List.of() : range.changes();
            boolean complete = range != null && range.complete();
            boolean supported = LocalSupportQuery.isSupported(source, engine);
            boolean coverageValid = envData.coverage.covers(engine.box());
            NavigationExecutionController.Input input = new NavigationExecutionController.Input(engine,
                    source.worldIdentity(), source.worldDimension(), live, false, supported, coverageValid,
                    manual, System.nanoTime(), changes, complete, range, s.vx(), s.vy(), s.vz());
            NavigationExecutionController.Output out = controller.tick(input);
            trace.addLast(String.format(Locale.ROOT,
                    "tick=%d pos=%.4f,%.4f,%.4f out=%s note=%s fwd=%.3f rel=%s echoFwd=%.2f",
                    t.state.tick(), s.x(), s.y(), s.z(), out.state(), out.note(), out.forward(),
                    out.releaseInput(), t.inForward));
            while (trace.size() > 8) trace.removeFirst();
            sprintOutSeen |= out.sprint();
            sneakOutSeen |= out.sneak();
            if (out.state() == NavigationExecutionController.State.RUNNING && !out.releaseInput()) {
                if (Float.isFinite(out.yawDegrees())) {
                    client.send(BridgeClient.setLook(out.yawDegrees(), 0f));
                }
                client.send(BridgeClient.setInput(out.forward(), out.sideways(), out.jump(),
                        out.sneak(), out.sprint()));
                continue;
            }
            client.send(BridgeClient.releaseInput());
            boolean clearedHere = false;
            for (int i = 0; i < 10; i++) {
                Tick nt = nextTick(client, source);
                if (nt == null) break;
                if (!nt.inSprint && !nt.inSneak && nt.inForward < 0.01f) {
                    clearedHere = true;
                    break;
                }
            }
            finalState = out.state().name();
            lastNote = out.note() == null ? "" : out.note();
            cleared = clearedHere;
            terminal = true;
        }
        controller.stop();
        if (!terminal) failures.add("output " + mode + "/" + kind + " never reached a terminal/controlled state");
        boolean ok;
        if ("NORMAL".equals(kind)) {
            ok = "ARRIVED".equals(finalState) && cleared && modeParamsOk;
            if (mode == MovementMode.WALK) {
                ok &= !sprintOutSeen && !sneakOutSeen && !sprintInputSeen && !sneakInputSeen;
            } else if (mode == MovementMode.SPRINT) {
                ok &= sprintOutSeen && sprintInputSeen && !sneakOutSeen && !sneakInputSeen;
            } else {
                ok &= sneakOutSeen && sneakInputSeen && !sprintOutSeen && !sprintInputSeen;
            }
        } else if ("PAUSE".equals(kind)) {
            ok = pausedTriggered && cleared && "PAUSED".equals(finalState) && sprintOutSeen && sprintInputSeen;
        } else {
            ok = failTriggered && cleared && ("FAILED".equals(finalState) || "STOPPED".equals(finalState))
                    && sneakOutSeen && sneakInputSeen;
        }
        if (!ok) {
            failures.add("output " + mode + "/" + kind + " failed: state=" + finalState + " cleared=" + cleared
                    + " sprintOut=" + sprintOutSeen + " sneakOut=" + sneakOutSeen
                    + " sprintInputSeen=" + sprintInputSeen + " sneakInputSeen=" + sneakInputSeen
                    + " paused=" + pausedTriggered + " failTriggered=" + failTriggered
                    + " modeParamsOk=" + modeParamsOk + " note=" + lastNote + " trace=" + trace);
        }
        System.out.println(String.format(Locale.ROOT,
                "GEO_MODE_PROBE_OUTPUT mode=%s kind=%s final=%s cleared=%s sprintOut=%s sneakOut=%s "
                        + "sprintInputSeen=%s sneakInputSeen=%s paused=%s failTriggered=%s actions=%d "
                        + "actionParamsMode=%s note=%s ok=%s",
                mode.name(), kind, finalState, cleared, sprintOutSeen, sneakOutSeen,
                sprintInputSeen, sneakInputSeen, pausedTriggered, failTriggered, actionCount,
                mode == MovementMode.WALK ? "none" : mode.name(), lastNote, ok));
        client.send(BridgeClient.releaseInput());
        tpWait(arena, client, source, cx, by, cz, -90f);
    }

    // ---------------------------------------------------------------------------------- ceiling gaps

    private static void runGapScenarios(Arena arena, BridgeClient client, BridgeWorldStateSource source,
                                        int bx, int by, int bz, List<String> failures) throws Exception {
        double cx = bx + 0.5;
        double cz = bz + 0.5;
        // Clean platform remnants, put the 1.50 ceiling (top slab bottom = floor + 1.5), tp home.
        arena.run(client,
                String.format(Locale.ROOT, "fill %d %d %d %d %d %d air", bx - 1, by + 2, bz - 1, bx + 1, by + 2, bz + 1),
                String.format(Locale.ROOT, "fill %d %d %d %d %d %d air", bx - 1, by, bz - 1, bx + 5, by, bz + 1),
                String.format(Locale.ROOT, "fill %d %d %d %d %d %d air", bx - 1, by + 1, bz - 1, bx + 5, by + 1, bz + 1),
                String.format(Locale.ROOT, "fill %d %d %d %d %d %d minecraft:oak_slab[type=top]",
                        bx + 1, by + 1, bz - 1, bx + 4, by + 1, bz + 1),
                String.format(Locale.ROOT, "tp Tester %.3f %d %.3f -90 0", cx, by, cz));
        if (tpWait(arena, client, source, cx, by, cz, -90f) == null) {
            failures.add("gap150 start state unavailable");
            return;
        }
        // WALK blocked.
        client.send(BridgeClient.setLook(-90f, 0f));
        client.send(BridgeClient.setInput(1, 0, false, false, false));
        Tick walkBlocked = pump(client, source, 25);
        client.send(BridgeClient.releaseInput());
        boolean walkBlockedOk = walkBlocked != null && walkBlocked.state.x() < bx + 1.05
                && walkBlocked.state.y() >= by - 0.02;
        // SPRINT blocked.
        if (tpHome(arena, client, source, cx, by, cz, -90f) == null) {
            failures.add("gap150 sprint start state unavailable");
            return;
        }
        client.send(BridgeClient.setLook(-90f, 0f));
        client.send(BridgeClient.setInput(1, 0, false, false, true));
        Tick sprintBlocked = pump(client, source, 25);
        client.send(BridgeClient.releaseInput());
        boolean sprintBlockedOk = sprintBlocked != null && sprintBlocked.state.x() < bx + 1.05
                && sprintBlocked.state.y() >= by - 0.02;
        // SNEAK passes through the 1.50 gap.
        if (tpHome(arena, client, source, cx, by, cz, -90f) == null) {
            failures.add("gap150 squeeze start state unavailable");
            return;
        }
        client.send(BridgeClient.setLook(-90f, 0f));
        client.send(BridgeClient.setInput(1, 0, false, true, false));
        Tick sneakEnd = null;
        boolean sneakSeen = false;
        long startTick = 0;
        for (int i = 0; i < 200; i++) {
            Tick t = nextTick(client, source);
            if (t == null) break;
            if (i == 0) startTick = t.state.tick();
            sneakSeen |= t.state.sneaking();
            sneakEnd = t;
            if (t.state.x() > bx + 3.5) break;
        }
        client.send(BridgeClient.releaseInput());
        boolean sneakPassOk = sneakEnd != null && sneakSeen && sneakEnd.state.x() > bx + 3.5
                && sneakEnd.state.onGround() && Math.abs(sneakEnd.state.y() - by) <= 0.05
                && Math.abs(sneakEnd.state.height() - 1.5) <= SNEAK_HEIGHT_TOLERANCE;
        System.out.println(String.format(Locale.ROOT,
                "GEO_MODE_PROBE_GAP150 walkBlocked=%s sprintBlocked=%s sneakPass=%s sneakEnd=%.3f,%.3f,%.3f "
                        + "sneakTicks=%d sneakSeen=%s height=%.3f",
                walkBlockedOk, sprintBlockedOk, sneakPassOk,
                sneakEnd == null ? Double.NaN : sneakEnd.state.x(),
                sneakEnd == null ? Double.NaN : sneakEnd.state.y(),
                sneakEnd == null ? Double.NaN : sneakEnd.state.z(),
                sneakEnd == null || startTick == 0 ? -1 : sneakEnd.state.tick() - startTick,
                sneakSeen, sneakEnd == null ? Double.NaN : sneakEnd.state.height()));
        if (!walkBlockedOk) failures.add("gap150 WALK was not blocked");
        if (!sprintBlockedOk) failures.add("gap150 SPRINT was not blocked");
        if (!sneakPassOk) failures.add("gap150 SNEAK did not pass");

        // Sub-1.50 gap: snow layers (collision top measured from the real client) + top slab
        // (bottom = floor + 1.5). The exact 1.49 boundary is not expressible with vanilla block
        // shapes (solid block heights are on a coarse grid; carpet/moss carpet have no collision
        // and 1-layer snow has no collision), so we measure the real floor height and verify the
        // gap is strictly below 1.5 and SNEAK is blocked; engine unit tests cover exact 1.49.
        arena.run(client,
                String.format(Locale.ROOT, "fill %d %d %d %d %d %d air", bx + 1, by + 1, bz - 1, bx + 4, by + 1, bz + 1),
                String.format(Locale.ROOT, "fill %d %d %d %d %d %d minecraft:snow[layers=2]",
                        bx, by, bz - 1, bx + 4, by, bz + 1),
                String.format(Locale.ROOT, "fill %d %d %d %d %d %d minecraft:oak_slab[type=top]",
                        bx + 1, by + 1, bz - 1, bx + 4, by + 1, bz + 1),
                String.format(Locale.ROOT, "tp Tester %.3f %.3f %.3f -90 0", cx, by + 0.8, cz));
        Tick onFloor = null;
        long floorEnd = System.currentTimeMillis() + 8000L;
        while (System.currentTimeMillis() < floorEnd) {
            Tick t = nextTick(client, source);
            if (t == null) break;
            if (t.state.onGround() && Math.abs(t.state.x() - cx) < 0.12 && Math.abs(t.state.z() - cz) < 0.12
                    && t.state.vy() < -0.05 && t.state.y() > by + 0.01 && t.state.y() < by + 0.6
                    && t.inForward < 0.01f && !t.inJump) {
                onFloor = t;
                break;
            }
        }
        if (onFloor == null) {
            failures.add("gapSub150 floor state unavailable");
            return;
        }
        double measuredFloorY = onFloor.state.y();
        double measuredClearance = (by + 1.5) - measuredFloorY;
        client.send(BridgeClient.setLook(-90f, 0f));
        client.send(BridgeClient.setInput(1, 0, false, true, false));
        Tick subEnd = null;
        for (int i = 0; i < 60; i++) {
            Tick t = nextTick(client, source);
            if (t == null) break;
            subEnd = t;
        }
        client.send(BridgeClient.releaseInput());
        boolean subBlockedOk = subEnd != null && subEnd.state.x() < bx + 1.05
                && subEnd.state.onGround() && Math.abs(subEnd.state.y() - measuredFloorY) <= 0.05
                && measuredClearance > 0.0 && measuredClearance < 1.5;
        System.out.println(String.format(Locale.ROOT,
                "GEO_MODE_PROBE_GAP_SUB150 floorY=%.4f clearance=%.4f exact149Note=vanilla-solid-heights-cannot-express-1.49 "
                        + "closestBelow150=true sneakBlocked=%s end=%.3f,%.3f,%.3f onGround=%s",
                measuredFloorY, measuredClearance, subBlockedOk,
                subEnd == null ? Double.NaN : subEnd.state.x(),
                subEnd == null ? Double.NaN : subEnd.state.y(),
                subEnd == null ? Double.NaN : subEnd.state.z(),
                subEnd != null && subEnd.state.onGround()));
        if (!subBlockedOk) failures.add("sub-1.50 gap SNEAK was not blocked");
    }

    // ---------------------------------------------------------------------------------- platform arena

    private record EdgeResult(String dir, boolean ok, double finalX, double finalY, double finalZ,
                              double overhangX, double overhangZ, double finalSpeed, boolean allOnGround,
                              List<Tick> ticks) {
    }

    private static EnvData buildPlatformArena(Arena arena, BridgeClient client,
                                              BridgeWorldStateSource source,
                                              int bx, int by, int bz) throws Exception {
        double cx = bx + 0.5;
        double cz = bz + 0.5;
        double platformY = by + 3.0;
        int minX = bx - 4, maxX = bx + 10, minY = by - 4, maxY = by + 4, minZ = bz - 6, maxZ = bz + 6;
        arena.run(client,
                String.format(Locale.ROOT, "fill %d %d %d %d %d %d air", bx - 1, by + 1, bz - 1, bx + 5, by + 1, bz + 1),
                String.format(Locale.ROOT, "fill %d %d %d %d %d %d air", bx - 1, by, bz - 1, bx + 5, by, bz + 1),
                String.format(Locale.ROOT, "fill %d %d %d %d %d %d air", bx - 1, by + 2, bz - 1, bx + 1, by + 2, bz + 1),
                String.format(Locale.ROOT, "fill %d %d %d %d %d %d minecraft:stone",
                        bx - 1, by + 2, bz - 1, bx + 1, by + 2, bz + 1),
                String.format(Locale.ROOT, "tp Tester %.3f %.3f %.3f -90 0", cx, platformY, cz));
        if (!requestAndWait(client, source, "platform", minX, minY, minZ, maxX, maxY, maxZ,
                System.currentTimeMillis() + 15000L)) {
            throw new java.io.IOException("no blocks_snapshot after platform build");
        }
        return collectEnv(source, minX, minY, minZ, maxX, maxY, maxZ);
    }

    private static void runPlatformScenarios(Arena arena, BridgeClient client, BridgeWorldStateSource source,
                                             EnvironmentSnapshot env, int bx, int by, int bz,
                                             List<String> failures) throws Exception {
        double cx = bx + 0.5;
        double cz = bz + 0.5;
        double platformY = by + 3.0;
        double edgeMinX = bx - 1.0, edgeMaxX = bx + 2.0;
        double edgeMinZ = bz - 1.0, edgeMaxZ = bz + 2.0;
        String[] names = {"E", "W", "S", "N", "SE", "NW", "NE", "SW"};
        double[][] dirs = {
                {1, 0}, {-1, 0}, {0, 1}, {0, -1},
                {Math.sqrt(0.5), Math.sqrt(0.5)}, {-Math.sqrt(0.5), -Math.sqrt(0.5)},
                {Math.sqrt(0.5), -Math.sqrt(0.5)}, {-Math.sqrt(0.5), Math.sqrt(0.5)}};
        List<Tick> eastEdgeTicks = null;
        float eastEdgeYaw = -90f;
        for (int d = 0; d < names.length; d++) {
            double ux = dirs[d][0];
            double uz = dirs[d][1];
            float yaw = (float) Math.toDegrees(Math.atan2(-ux, uz));
            arena.run(client, String.format(Locale.ROOT,
                    "tp Tester %.3f %.3f %.3f %.4f 0", cx, platformY, cz, yaw));
            if (tpWait(arena, client, source, cx, platformY, cz, yaw) == null) {
                failures.add("platform edge " + names[d] + " start state unavailable");
                continue;
            }
            client.send(BridgeClient.setLook(yaw, 0f));
            client.send(BridgeClient.setInput(1, 0, false, true, false));
            List<Tick> ticks = new ArrayList<>();
            // Skip the crouch pose-change transient: start at the first settled sneak tick.
            Tick first = null;
            for (int i = 0; i < 10; i++) {
                Tick t = nextTick(client, source);
                if (t == null) break;
                if (t.inSneak && t.inForward > 0.99f && t.state.onGround() && t.state.sneaking()) {
                    first = t;
                    break;
                }
            }
            Tick last = first;
            if (first != null) {
                ticks.add(first);
                for (int i = 1; i < EDGE_TICKS; i++) {
                    Tick t = nextTick(client, source);
                    if (t == null) break;
                    ticks.add(t);
                    last = t;
                }
            }
            client.send(BridgeClient.releaseInput());
            if (last == null) {
                failures.add("platform edge " + names[d] + " no ticks");
                continue;
            }
            boolean allGround = true;
            boolean sneakSeen = false;
            double minY = Double.POSITIVE_INFINITY;
            int nonGround = 0;
            for (int ti = 0; ti < ticks.size(); ti++) {
                Tick t = ticks.get(ti);
                if (!t.state.onGround()) {
                    nonGround++;
                    System.out.println(String.format(Locale.ROOT,
                            "GEO_MODE_PROBE_EDGE_NONGROUND dir=%s i=%d tick=%d pos=%.4f,%.4f,%.4f "
                                    + "v=%.4f,%.4f,%.4f",
                            names[d], ti, t.state.tick(), t.state.x(), t.state.y(), t.state.z(),
                            t.state.vx(), t.state.vy(), t.state.vz()));
                }
                allGround &= t.state.onGround();
                sneakSeen |= t.state.sneaking();
                minY = Math.min(minY, t.state.y());
            }
            double overhangX = Math.abs(ux) < 1e-9 ? 0 : (ux > 0 ? last.state.x() - edgeMaxX : edgeMinX - last.state.x());
            double overhangZ = Math.abs(uz) < 1e-9 ? 0 : (uz > 0 ? last.state.z() - edgeMaxZ : edgeMinZ - last.state.z());
            double finalSpeed = Math.hypot(last.state.vx(), last.state.vz());
            double lastStep = 0;
            if (ticks.size() >= 2) {
                Tick prevTail = ticks.get(ticks.size() - 2);
                lastStep = Math.hypot(last.state.x() - prevTail.state.x(), last.state.z() - prevTail.state.z());
            }
            double moved = ux * (last.state.x() - cx) + uz * (last.state.z() - cz);
            boolean ok = allGround && sneakSeen && minY >= platformY - 0.05
                    && last.state.onGround() && Math.abs(last.state.y() - platformY) <= 0.05
                    && moved > 0.8 && lastStep <= 1e-4
                    && overhangX <= 0.31 && overhangZ <= 0.31
                    && overhangX >= -0.35 && overhangZ >= -0.35;
            if (!ok) {
                failures.add("platform edge " + names[d] + " failed: allGround=" + allGround + " sneak=" + sneakSeen
                        + " minY=" + minY + " final=" + last.state.x() + "," + last.state.y() + "," + last.state.z()
                        + " overhang=" + overhangX + "," + overhangZ + " speed=" + finalSpeed + " moved=" + moved);
            }
            System.out.println(String.format(Locale.ROOT,
                    "GEO_MODE_PROBE_EDGE dir=%s final=%.4f,%.4f,%.4f overhang=%.4f,%.4f moved=%.4f "
                            + "lastStep=%.6f reportedDeltaMovement=%.4f allOnGround=%s nonGround=%d "
                            + "sneakSeen=%s minY=%.4f ok=%s",
                    names[d], last.state.x(), last.state.y(), last.state.z(), overhangX, overhangZ,
                    moved, lastStep, finalSpeed, allGround, nonGround, sneakSeen, minY, ok));
            if ("E".equals(names[d])) {
                eastEdgeTicks = ticks;
                eastEdgeYaw = yaw;
            }
        }

        // Same platform: WALK and SPRINT fall off the edge.
        for (boolean sprint : new boolean[]{false, true}) {
            String mode = sprint ? "SPRINT" : "WALK";
            arena.run(client, String.format(Locale.ROOT,
                    "tp Tester %.3f %.3f %.3f -90 0", cx, platformY, cz));
            if (tpWait(arena, client, source, cx, platformY, cz, -90f) == null) {
                failures.add("platform fall " + mode + " start state unavailable");
                continue;
            }
            client.send(BridgeClient.setLook(-90f, 0f));
            client.send(BridgeClient.setInput(1, 0, false, false, sprint));
            Tick last = null;
            double minY = platformY;
            for (int i = 0; i < 80; i++) {
                Tick t = nextTick(client, source);
                if (t == null) break;
                last = t;
                minY = Math.min(minY, t.state.y());
                if (t.state.onGround() && t.state.y() < platformY - 0.5) break;
            }
            client.send(BridgeClient.releaseInput());
            boolean fell = last != null && minY < platformY - 0.5
                    && last.state.onGround() && last.state.y() < platformY - 0.5;
            System.out.println(String.format(Locale.ROOT,
                    "GEO_MODE_PROBE_EDGE_FALL mode=%s fell=%s minY=%.4f final=%.4f,%.4f,%.4f grounded=%s",
                    mode, fell, minY,
                    last == null ? Double.NaN : last.state.x(),
                    last == null ? Double.NaN : last.state.y(),
                    last == null ? Double.NaN : last.state.z(),
                    last != null && last.state.onGround()));
            if (!fell) failures.add("platform " + mode + " did not fall off the edge");
        }

        // 2.7 + 2.5: replay the captured east-edge SNEAK trajectory through JumpDynamics and
        // show that disabling sneakEdgeBackOff makes the same input fall off the platform.
        if (eastEdgeTicks != null && eastEdgeTicks.size() > 2) {
            Tick start = eastEdgeTicks.get(0);
            // Ensure the first captured sample is the pre-input rest state? The first tick may
            // already have input applied; replay from the first sample using its own controls.
            MotionParameters motion = GeoPathNavigationSession.motionFrom(start.state);
            if (motion == null) {
                failures.add("platform replay missing motion parameters");
                return;
            }
            MovementProfile profile = minecraftProfile(start.state, motion, env, MovementMode.SNEAK);
            CollisionWorld world = new CollisionWorld(env);
            var envQuery = profile.environmentQuery() != null
                    ? profile.environmentQuery() : io.geopath3d.action.EnvironmentMotionQuery.constant(motion);
            double[] defaultReplay = replayEdgeResult(world, profile, motion, envQuery, eastEdgeTicks, eastEdgeYaw);
            double maxPosErr = defaultReplay[0];
            double maxVelErr = defaultReplay[1];
            double minYDefault = defaultReplay[2];
            MotionParameters noBackOff = motion.withSneakEdgeBackOff(0.0);
            double minYNoBackOff = simulateEdgeMinY(world, profile, noBackOff, envQuery, eastEdgeTicks, eastEdgeYaw);
            boolean defaultSafe = minYDefault >= platformY - 0.05;
            boolean noBackOffFalls = minYNoBackOff < platformY - 0.5;
            System.out.println(String.format(Locale.ROOT,
                    "GEO_MODE_PROBE_EDGE_REPLAY maxPosError=%.6g maxVelError=%.6g minYDefault=%.4f "
                            + "minYNoBackOff=%.4f defaultSafe=%s noBackOffFalls=%s",
                    maxPosErr, maxVelErr,
                    minYDefault, minYNoBackOff, defaultSafe, noBackOffFalls));
            if (maxPosErr > 1e-4) failures.add("platform sneak edge replay position error " + maxPosErr);
            if (!defaultSafe) failures.add("platform sneak edge replay default did not stay on platform");
            if (!noBackOffFalls) failures.add("sneakEdgeBackOff=0 simulation did not fall");
        }
    }

    /** Counterfactual accumulating simulation (e.g. sneakEdgeBackOff=0) from the real capture. */
    private static double simulateEdgeMinY(CollisionWorld world, MovementProfile profile, MotionParameters motion,
                                           io.geopath3d.action.EnvironmentMotionQuery envQuery, List<Tick> ticks,
                                           float yaw) {
        Tick first = ticks.get(0);
        JumpDynamics.State state = new JumpDynamics.State(
                new Vector3(first.state.x(), first.state.y(), first.state.z()),
                new Vector3(first.state.vx(), first.state.vy(), first.state.vz()),
                first.state.onGround(), yaw, false, true);
        double minY = state.position().y();
        for (int i = 1; i < ticks.size(); i++) {
            Tick controlTick = ticks.get(i - 1);
            JumpDynamics.StepResult step = JumpDynamics.step(motion, world, profile.collisionShape(), state,
                    new JumpDynamics.TickInput(controlTick.inForward, controlTick.inSideways, controlTick.inJump),
                    100, envQuery);
            if (!step.ok()) {
                System.out.println("GEO_MODE_PROBE_EDGE_SIM_UNSUPPORTED tick=" + i + " reason=" + step.reason());
                break;
            }
            state = step.state();
            minY = Math.min(minY, state.position().y());
        }
        return minY;
    }

    /** Returns {maxPositionError, maxVelocityError, minY} for a JumpDynamics replay of edge ticks. */
    private static double[] replayEdgeResult(CollisionWorld world, MovementProfile profile, MotionParameters motion,
                                             io.geopath3d.action.EnvironmentMotionQuery envQuery, List<Tick> ticks,
                                             float yaw) {
        double maxPos = 0;
        double maxVel = 0;
        double minY = ticks.get(0).state.y();
        for (int i = 1; i < ticks.size(); i++) {
            Tick prev = ticks.get(i - 1);
            JumpDynamics.State state = new JumpDynamics.State(
                    new Vector3(prev.state.x(), prev.state.y(), prev.state.z()),
                    new Vector3(prev.state.vx(), prev.state.vy(), prev.state.vz()),
                    prev.state.onGround(), yaw, false, true);
            JumpDynamics.StepResult step = JumpDynamics.step(motion, world, profile.collisionShape(), state,
                    new JumpDynamics.TickInput(prev.inForward, prev.inSideways, prev.inJump), 100, envQuery);
            if (!step.ok()) break;
            JumpDynamics.State nextState = step.state();
            Tick real = ticks.get(i);
            maxPos = Math.max(maxPos, nextState.position().distance(
                    new Vector3(real.state.x(), real.state.y(), real.state.z())));
            maxVel = Math.max(maxVel, nextState.velocity().distance(
                    new Vector3(real.state.vx(), real.state.vy(), real.state.vz())));
            minY = Math.min(minY, nextState.position().y());
        }
        return new double[]{maxPos, maxVel, minY};
    }

    private static MovementProfile minecraftProfile(PlayerState state, MotionParameters motion,
                                                    EnvironmentSnapshot env, MovementMode mode) {
        io.geopath3d.runtime.PlayerState engine = enginePlayer(state);
        return MinecraftPlayerProfiles.fromStateForMode(engine, motion, new SnapshotMotionQuery(env),
                env.hasSurfaceProperties(), mode);
    }

    // ---------------------------------------------------------------------------------- helpers

    private static MovementProfile profileFor(PlayerState state, EnvironmentSnapshot env, MovementMode mode) {
        MotionParameters motion = GeoPathNavigationSession.motionFrom(state);
        if (motion == null) throw new IllegalStateException("missing motion parameters in player_state");
        return minecraftProfile(state, motion, env, mode);
    }

    private static io.geopath3d.runtime.PlayerState enginePlayer(PlayerState s) {
        return io.geopath3d.runtime.PlayerState.ofMinecraftFeet(s.x(), s.y(), s.z(), s.width(), s.height(),
                s.onGround(), s.inWater(), s.inLava(), s.flying(), s.swimming(), s.passenger());
    }

    private static EnvData collectEnv(BridgeWorldStateSource source,
                                      int minX, int minY, int minZ, int maxX, int maxY, int maxZ) {
        IncrementalSnapshotCollector collector = new IncrementalSnapshotCollector(source,
                source.worldIdentity(), source.worldDimension(),
                minX, minY, minZ, maxX, maxY, maxZ, 4096);
        int guard = 0;
        while (!collector.isComplete() && guard++ < 100) {
            collector.collectSlice(4096);
        }
        if (!collector.isComplete() || !collector.isConsistent()) {
            throw new IllegalStateException("environment snapshot incomplete: " + collector.inconsistency());
        }
        return new EnvData(collector.build().snapshot(), collector.build().coverage(), collector.completedVersion(),
                minX, minY, minZ, maxX, maxY, maxZ);
    }

    private static final class Arena {
        private final Path dir;
        private long token;

        Arena(Path dir) throws Exception {
            this.dir = dir;
            Files.createDirectories(dir);
        }

        void run(BridgeClient client, String... commands) throws Exception {
            long id = ++token;
            StringBuilder text = new StringBuilder();
            for (String command : commands) {
                if (command != null && !command.isBlank()) text.append(command).append('\n');
            }
            text.append("say MCAI_ARENA_READY ").append(id).append('\n');
            Path tmp = dir.resolve("cmd.request.tmp");
            Path request = dir.resolve("cmd.request");
            Path ready = dir.resolve("cmd.ready");
            Path error = dir.resolve("cmd.error");
            Files.deleteIfExists(ready);
            Files.deleteIfExists(error);
            Files.deleteIfExists(request);
            Files.writeString(tmp, text.toString());
            Files.move(tmp, request, StandardCopyOption.ATOMIC_MOVE);
            if (!waitForFile(ready, 25000L)) {
                throw new java.io.IOException("arena command batch " + id + " timed out");
            }
            String err = Files.exists(error) ? Files.readString(error) : "";
            Files.deleteIfExists(ready);
            Files.deleteIfExists(error);
            if (!err.isBlank()) throw new java.io.IOException("arena command batch " + id + " failed: " + err);
        }
    }

    private static Tick tpHome(Arena arena, BridgeClient client, BridgeWorldStateSource source,
                               double x, double y, double z, float yaw) throws Exception {
        client.send(BridgeClient.releaseInput());
        arena.run(client, String.format(Locale.ROOT, "tp Tester %.3f %.3f %.3f %.4f 0", x, y, z, yaw));
        return tpWait(arena, client, source, x, y, z, yaw);
    }

    private static Tick tpWait(Arena arena, BridgeClient client, BridgeWorldStateSource source,
                               double x, double y, double z, float yaw) throws Exception {
        client.send(BridgeClient.setLook(yaw, 0f));
        long end = System.currentTimeMillis() + 5000L;
        int stable = 0;
        while (System.currentTimeMillis() < end) {
            Tick t = nextTick(client, source);
            if (t == null) return null;
            boolean good = t.state.onGround() && Math.abs(t.state.x() - x) < 0.12
                    && Math.abs(t.state.z() - z) < 0.12 && Math.abs(t.state.y() - y) < 0.12
                    && Math.hypot(t.state.vx(), t.state.vz()) < 1e-9 && t.state.vy() < -0.05
                    && t.inForward < 0.01f && !t.inJump;
            if (good) {
                // Three consecutive settled ticks: skips the teleport-reset tick (vy=0) and the
                // single onGround=false transient that follows it.
                if (++stable >= 3) return t;
            } else {
                stable = 0;
            }
        }
        return null;
    }

    private static boolean waitForFile(Path file, long timeoutMs) throws InterruptedException {
        long end = System.currentTimeMillis() + timeoutMs;
        while (System.currentTimeMillis() < end) {
            if (Files.isRegularFile(file)) return true;
            Thread.sleep(50L);
        }
        return Files.isRegularFile(file);
    }

    private static void drainBacklog(BridgeClient client, BridgeWorldStateSource source) throws Exception {
        long quietUntil = System.currentTimeMillis() + 160L;
        while (System.currentTimeMillis() < quietUntil) {
            boolean any = false;
            JsonObject message;
            while ((message = client.poll()) != null) {
                source.apply(message);
                any = true;
            }
            if (!any) Thread.sleep(15L);
        }
    }

    private static Tick nextTick(BridgeClient client, BridgeWorldStateSource source) throws Exception {
        while (true) {
            JsonObject message = client.read();
            if (message == null) return null;
            source.apply(message);
            if ("player_state".equals(message.get("type").getAsString())) {
                PlayerState state = PlayerState.from(message);
                float f = message.has("inputForward") ? message.get("inputForward").getAsFloat() : 0f;
                float s = message.has("inputSideways") ? message.get("inputSideways").getAsFloat() : 0f;
                boolean j = message.has("inputJump") && message.get("inputJump").getAsBoolean();
                boolean sn = message.has("inputSneak") && message.get("inputSneak").getAsBoolean();
                boolean sp = message.has("inputSprint") && message.get("inputSprint").getAsBoolean();
                return new Tick(state, f, s, j, sn, sp, 1);
            }
        }
    }

    private static Tick pump(BridgeClient client, BridgeWorldStateSource source, int count) throws Exception {
        Tick last = null;
        for (int i = 0; i < count; i++) {
            last = nextTick(client, source);
            if (last == null) return last;
        }
        return last;
    }

    private static boolean requestAndWait(BridgeClient client, BridgeWorldStateSource source, String id,
                                          int minX, int minY, int minZ, int maxX, int maxY, int maxZ,
                                          long deadline) throws Exception {
        JsonObject request = BridgeClient.message("request_blocks");
        request.addProperty("requestId", id);
        request.addProperty("minX", minX);
        request.addProperty("minY", minY);
        request.addProperty("minZ", minZ);
        request.addProperty("maxX", maxX);
        request.addProperty("maxY", maxY);
        request.addProperty("maxZ", maxZ);
        client.send(request);
        long limit = Math.min(deadline, System.currentTimeMillis() + 15000L);
        while (System.currentTimeMillis() < limit) {
            JsonObject message = client.read();
            if (message == null) throw new java.io.IOException("bridge closed while waiting for blocks");
            source.apply(message);
            if ("blocks_snapshot".equals(message.get("type").getAsString())
                    && id.equals(message.get("requestId").getAsString())) {
                return true;
            }
        }
        return false;
    }

    private static PlayerState waitForStart(BridgeClient client, BridgeWorldStateSource source,
                                            long deadline) throws Exception {
        PlayerState start = null;
        int eligible = 0;
        while (System.currentTimeMillis() < deadline) {
            JsonObject message;
            try {
                message = client.read();
            } catch (java.net.SocketTimeoutException timeout) {
                continue;
            }
            if (message == null) throw new java.io.IOException("bridge closed");
            source.apply(message);
            if ("player_state".equals(message.get("type").getAsString())) {
                PlayerState state = PlayerState.from(message);
                if (state.onGround() && state.controllable()) {
                    eligible++;
                    if (eligible >= 10) {
                        start = state;
                        break;
                    }
                } else {
                    eligible = 0;
                }
            }
        }
        return start;
    }
}
