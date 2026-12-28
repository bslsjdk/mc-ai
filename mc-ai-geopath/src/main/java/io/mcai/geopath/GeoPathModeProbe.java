package io.mcai.geopath;

import com.google.gson.JsonObject;
import io.geopath3d.api.Capabilities;
import io.geopath3d.api.GeoPath3D;
import io.geopath3d.api.MovementMode;
import io.geopath3d.api.goal.GoalSpec;
import io.geopath3d.math.Vector3;
import io.geopath3d.program.ProgramCompiler;
import io.geopath3d.program.ProgramNode;
import io.mcai.bridge.protocol.BridgeClient;
import io.mcai.bridge.protocol.BridgeEndpoint;
import io.mcai.bridge.protocol.PlayerState;

import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.util.LinkedHashSet;
import java.util.Locale;
import java.util.Map;
import java.util.Set;

/**
 * Real-client probe for SPRINT / SNEAK movement: drives the same program Move node through the
 * mode-aware navigation session and bridge input, compares per-moving-tick speed against WALK over
 * the same distance, verifies the client reports sprinting/sneaking state, and on an arena built by
 * the CI script checks SNEAK edge protection and passage through a 1.5-block-high gap.
 */
public final class GeoPathModeProbe {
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

    private static ProgramCompiler.CompiledProgram compile(ProgramNode root) {
        Capabilities base = new GeoPath3D().capabilities();
        Set<MovementMode> modes = new LinkedHashSet<>(base.supportedMovementModes());
        modes.add(MovementMode.SPRINT);
        modes.add(MovementMode.SNEAK);
        Capabilities caps = new Capabilities(base.protocolVersion(), base.supportedGoalTypes(), modes,
                base.supportedActions(), base.supportedPlanKinds(), base.limits(), base.motionModel(),
                base.dynamicEntityModel(), base.worldStateRequirements());
        ProgramCompiler.CompileResult result = ProgramCompiler.compile(root, Map.of(), caps, caps.limits());
        if (!result.ok()) throw new IllegalStateException("compile errors: " + result.errors());
        return result.requireProgram();
    }

    static int run(String[] args) throws Exception {
        if (args.length < 3) {
            throw new IllegalArgumentException(
                    "usage: GeoPathModeProbe <endpoint.json> [timeoutSeconds] <arenaDir>");
        }
        Path endpointFile = Path.of(args[0]);
        long budgetMs = (args.length > 1 ? Long.parseLong(args[1]) : 180) * 1000L;
        Path arenaDir = Path.of(args[2]);
        long endpointDeadline = System.currentTimeMillis() + budgetMs;
        while (!Files.isRegularFile(endpointFile)) {
            if (System.currentTimeMillis() > endpointDeadline) throw new java.io.IOException("endpoint file not found");
            Thread.sleep(200);
        }
        BridgeEndpoint endpoint = BridgeEndpoint.read(endpointFile);
        BridgeWorldStateSource source = new BridgeWorldStateSource();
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
            GeoPathTaskBridgeHost host = new GeoPathTaskBridgeHost(client, source, minX, minY, minZ, maxX, maxY, maxZ);
            GoalSpec home = new GoalSpec.WorldPosition(new Vector3(bx + 0.5, by, bz + 0.5));
            GoalSpec east = new GoalSpec.WorldPosition(new Vector3(bx + 4.5, by, bz + 0.5));

            MoveResult walk = move(host, client, MovementMode.WALK, east);
            if (!walk.ok) return fail("walk", walk);
            MoveResult back1 = move(host, client, MovementMode.WALK, home);
            if (!back1.ok) return fail("walk-back", back1);
            MoveResult sprint = move(host, client, MovementMode.SPRINT, east);
            if (!sprint.ok) return fail("sprint", sprint);
            MoveResult back2 = move(host, client, MovementMode.WALK, home);
            if (!back2.ok) return fail("walk-back2", back2);
            MoveResult sneak = move(host, client, MovementMode.SNEAK, east);
            if (!sneak.ok) return fail("sneak", sneak);

            PlayerState last = host.lastState();
            System.out.println(String.format(Locale.ROOT,
                    "GEO_MODE_PROBE_MOVE_BACK1 ticks=%d movingTicks=%d distance=%.3f speed=%.4f start=%.3f end=%.3f,%s",
                    back1.ticks, back1.movingTicks, back1.distance, back1.speed, back1.startX, back1.endX, back1.detail));
            System.out.println(String.format(Locale.ROOT,
                    "GEO_MODE_PROBE_MOVE_BACK2 ticks=%d movingTicks=%d distance=%.3f speed=%.4f start=%.3f end=%.3f,%s",
                    back2.ticks, back2.movingTicks, back2.distance, back2.speed, back2.startX, back2.endX, back2.detail));
            System.out.println(String.format(Locale.ROOT,
                    "GEO_MODE_PROBE_WALK ticks=%d movingTicks=%d distance=%.3f speed=%.4f start=%.3f end=%.3f,%.3f,%.3f sprintSeen=%s sneakSeen=%s",
                    walk.ticks, walk.movingTicks, walk.distance, walk.speed, walk.startX,
                    walk.endX, walk.endY, walk.endZ, walk.sprintSeen, walk.sneakSeen));
            System.out.println(String.format(Locale.ROOT,
                    "GEO_MODE_PROBE_SPRINT ticks=%d movingTicks=%d distance=%.3f speed=%.4f start=%.3f end=%.3f,%.3f,%.3f sprintSeen=%s sneakSeen=%s ratio=%.2f",
                    sprint.ticks, sprint.movingTicks, sprint.distance, sprint.speed, sprint.startX,
                    sprint.endX, sprint.endY, sprint.endZ, sprint.sprintSeen, sprint.sneakSeen,
                    walk.speed == 0 ? 0.0 : sprint.speed / walk.speed));
            System.out.println(String.format(Locale.ROOT,
                    "GEO_MODE_PROBE_SNEAK ticks=%d movingTicks=%d distance=%.3f speed=%.4f start=%.3f end=%.3f,%.3f,%.3f sprintSeen=%s sneakSeen=%s ratio=%.2f",
                    sneak.ticks, sneak.movingTicks, sneak.distance, sneak.speed, sneak.startX,
                    sneak.endX, sneak.endY, sneak.endZ, sneak.sprintSeen, sneak.sneakSeen,
                    walk.speed == 0 ? 0.0 : sneak.speed / walk.speed));

            // Compare speed only over ticks where the player actually moved: total tick counts include
            // snapshot collection / planning wait states (WALK uses the async coordinator while
            // SPRINT/SNEAK use synchronous mode planning), so they do not measure movement speed.
            boolean speedOk = walk.movingTicks >= 3 && sprint.movingTicks >= 3 && sneak.movingTicks >= 3
                    && sprint.speed > walk.speed * 1.05
                    && sneak.speed < walk.speed * 0.90;
            boolean stateOk = sprint.sprintSeen && sneak.sneakSeen && last != null && last.onGround();
            if (!speedOk || !stateOk) {
                System.err.println("GEO_MODE_PROBE_FAILED speedWalk=" + String.format(Locale.ROOT, "%.4f", walk.speed)
                        + " speedSprint=" + String.format(Locale.ROOT, "%.4f", sprint.speed)
                        + " speedSneak=" + String.format(Locale.ROOT, "%.4f", sneak.speed)
                        + " movingTicks=" + walk.movingTicks + "/" + sprint.movingTicks + "/" + sneak.movingTicks
                        + " sprintSeen=" + sprint.sprintSeen + " sneakSeen=" + sneak.sneakSeen);
                return 1;
            }

            boolean arenaOk = runArenaScenarios(client, source, arenaDir, bx, by, bz);
            if (!arenaOk) {
                System.err.println("GEO_MODE_PROBE_FAILED arena scenarios failed");
                return 1;
            }
            System.out.println("GEO_MODE_PROBE_OK");
            return 0;
        }
    }

    private static int fail(String what, MoveResult result) {
        System.err.println("GEO_MODE_PROBE_FAILED " + what + " detail=" + result.detail
                + " ticks=" + result.ticks + " movingTicks=" + result.movingTicks);
        return 1;
    }

    private record MoveResult(boolean ok, int ticks, int movingTicks, double distance, double speed,
                              double startX, double endX, double endY, double endZ,
                              boolean sprintSeen, boolean sneakSeen, String detail) {
    }

    /** Lets residual movement decay and returns a settled player state (never null when reachable). */
    private static PlayerState calm(GeoPathTaskBridgeHost host, BridgeClient client) throws Exception {
        client.send(BridgeClient.releaseInput());
        PlayerState state = host.lastState();
        long limit = System.currentTimeMillis() + 5000L;
        for (int i = 0; i < 40 && System.currentTimeMillis() < limit; i++) {
            PlayerState next = host.pump();
            if (next == null) return state;
            state = next;
            if (next.onGround() && Math.hypot(next.vx(), next.vz()) < 0.01) break;
        }
        return state;
    }

    private static MoveResult move(GeoPathTaskBridgeHost host, BridgeClient client, MovementMode mode,
                                   GoalSpec goal) throws Exception {
        GeoPathTaskSession session = new GeoPathTaskSession(compile(new ProgramNode.Move(mode, goal)));
        PlayerState before = calm(host, client);
        double startX = before == null ? Double.NaN : before.x();
        PlayerState prev = before;
        session.start();
        int ticks = 0;
        int movingTicks = 0;
        double distance = 0;
        boolean sprintSeen = false;
        boolean sneakSeen = false;
        long deadline = System.currentTimeMillis() + 30000L;
        while (session.state() == GeoPathTaskSession.State.RUNNING && ticks < 3000) {
            session.tick(host);
            ticks++;
            PlayerState state = host.lastState();
            if (state != null) {
                if (prev != null) {
                    double step = Math.hypot(state.x() - prev.x(), state.z() - prev.z());
                    if (step > 0.002) {
                        movingTicks++;
                        distance += step;
                    }
                }
                sprintSeen |= state.sprinting();
                sneakSeen |= state.sneaking();
                prev = state;
            }
            if (System.currentTimeMillis() > deadline) break;
        }
        PlayerState last = host.lastState();
        double ex = last == null ? 0 : last.x();
        double ey = last == null ? 0 : last.y();
        double ez = last == null ? 0 : last.z();
        boolean ok = session.state() == GeoPathTaskSession.State.COMPLETED;
        double speed = movingTicks == 0 ? 0.0 : distance / movingTicks;
        return new MoveResult(ok, ticks, movingTicks, distance, speed, startX, ex, ey, ez,
                sprintSeen, sneakSeen, session.detail());
    }

    /**
     * Arena scenarios driven by the CI script through request/ready files:
     * 1) a top-slab ceiling leaves exactly a 1.5-block gap: standing is blocked, sneaking passes;
     * 2) a 3-block-deep pit starts at the platform edge: sneaking forward toward it does not fall.
     */
    private static boolean runArenaScenarios(BridgeClient client, BridgeWorldStateSource source,
                                             Path arenaDir, int bx, int by, int bz) throws Exception {
        Files.createDirectories(arenaDir);
        writeRequest(arenaDir, "gap.request", bx, by, bz);
        System.out.println("GEO_MODE_PROBE_GAP_ARENA bx=" + bx + " by=" + by + " bz=" + bz);
        System.out.flush();
        if (!waitForFile(arenaDir.resolve("gap.ready"), 30000L)) {
            System.err.println("GEO_MODE_PROBE_FAILED gap arena not ready");
            return false;
        }
        client.send(BridgeClient.setLook(-90f, 0f));
        PlayerState home = waitAt(client, source, bx + 0.5, by, bz + 0.5, 10000L);
        if (home == null) {
            System.err.println("GEO_MODE_PROBE_FAILED gap start not at home");
            return false;
        }

        // Standing player (1.8 high) must be blocked by the top slab whose bottom is at by+1.5.
        client.send(BridgeClient.setInput(1, 0, false, false, false));
        PlayerState standing = pumpTicks(client, source, 30);
        client.send(BridgeClient.releaseInput());
        pumpTicks(client, source, 8);
        double standingMaxX = standing == null ? Double.NaN : standing.x();
        boolean standingBlocked = standing != null
                && standingMaxX < bx + 1.05 && standing.y() >= by - 0.02;

        // Sneaking player (1.5 high) fits under the ceiling and advances through the gap.
        client.send(BridgeClient.setLook(-90f, 0f));
        client.send(BridgeClient.setInput(1, 0, false, true, false));
        PlayerState sneakEnd = null;
        boolean sneakSeen = false;
        long startTick = home.tick();
        long limit = System.currentTimeMillis() + 15000L;
        while (System.currentTimeMillis() < limit) {
            PlayerState state = nextPlayerState(client, source);
            if (state == null) break;
            sneakSeen |= state.sneaking();
            sneakEnd = state;
            if (state.x() > bx + 3.5 || state.tick() - startTick > 400) break;
        }
        client.send(BridgeClient.releaseInput());
        boolean gapOk = standingBlocked && sneakEnd != null && sneakSeen
                && sneakEnd.x() > bx + 3.5
                && sneakEnd.onGround() && Math.abs(sneakEnd.y() - by) <= 0.05;
        System.out.println(String.format(Locale.ROOT,
                "GEO_MODE_PROBE_GAP standingMaxX=%.3f standingBlocked=%s sneakEnd=%.3f,%.3f,%.3f sneakTicks=%d sneakSeen=%s ok=%s",
                standingMaxX, standingBlocked,
                sneakEnd == null ? Double.NaN : sneakEnd.x(),
                sneakEnd == null ? Double.NaN : sneakEnd.y(),
                sneakEnd == null ? Double.NaN : sneakEnd.z(),
                sneakEnd == null ? -1 : sneakEnd.tick() - startTick, sneakSeen, gapOk));
        System.out.flush();
        if (!gapOk) return false;

        writeRequest(arenaDir, "edge.request", bx, by, bz);
        System.out.println("GEO_MODE_PROBE_EDGE_ARENA bx=" + bx + " by=" + by + " bz=" + bz);
        System.out.flush();
        if (!waitForFile(arenaDir.resolve("edge.ready"), 30000L)) {
            System.err.println("GEO_MODE_PROBE_FAILED edge arena not ready");
            return false;
        }
        home = waitAt(client, source, bx + 0.5, by, bz + 0.5, 10000L);
        if (home == null) {
            System.err.println("GEO_MODE_PROBE_FAILED edge start not at home");
            return false;
        }
        client.send(BridgeClient.setLook(-90f, 0f));
        client.send(BridgeClient.setInput(1, 0, false, true, false));
        PlayerState edgeEnd = null;
        boolean edgeSneakSeen = false;
        startTick = home.tick();
        limit = System.currentTimeMillis() + 15000L;
        while (System.currentTimeMillis() < limit) {
            PlayerState state = nextPlayerState(client, source);
            if (state == null) break;
            edgeSneakSeen |= state.sneaking();
            edgeEnd = state;
            if (state.tick() - startTick > 160 || state.y() < by - 0.5) break;
        }
        client.send(BridgeClient.releaseInput());
        boolean edgeOk = edgeEnd != null && edgeSneakSeen && edgeEnd.onGround()
                && edgeEnd.y() >= by - 0.05 && Math.abs(edgeEnd.y() - by) <= 0.05
                // Vanilla edge protection lets the bounding box overhang (centre may pass the
                // block edge by ~half a width) but keeps the player grounded; walking into the
                // 3-deep pit would drop y. If the pit were not open the player would walk past.
                && edgeEnd.x() > bx + 2.0 && edgeEnd.x() < bx + 4.0;
        System.out.println(String.format(Locale.ROOT,
                "GEO_MODE_PROBE_EDGE edgeEnd=%.3f,%.3f,%.3f ground=%s sneakSeen=%s ticks=%d ok=%s",
                edgeEnd == null ? Double.NaN : edgeEnd.x(),
                edgeEnd == null ? Double.NaN : edgeEnd.y(),
                edgeEnd == null ? Double.NaN : edgeEnd.z(),
                edgeEnd != null && edgeEnd.onGround(), edgeSneakSeen,
                edgeEnd == null ? -1 : edgeEnd.tick() - startTick, edgeOk));
        System.out.flush();
        return edgeOk;
    }

    private static void writeRequest(Path arenaDir, String name, int bx, int by, int bz) throws Exception {
        Path tmp = arenaDir.resolve(name + ".tmp");
        Files.writeString(tmp, bx + " " + by + " " + bz + "\n");
        Files.move(tmp, arenaDir.resolve(name), StandardCopyOption.ATOMIC_MOVE);
    }

    private static boolean waitForFile(Path file, long timeoutMs) throws InterruptedException {
        long end = System.currentTimeMillis() + timeoutMs;
        while (System.currentTimeMillis() < end) {
            if (Files.isRegularFile(file)) return true;
            Thread.sleep(100L);
        }
        return Files.isRegularFile(file);
    }

    private static PlayerState nextPlayerState(BridgeClient client, BridgeWorldStateSource source) throws Exception {
        while (true) {
            JsonObject message = client.read();
            if (message == null) return null;
            source.apply(message);
            if ("player_state".equals(message.get("type").getAsString())) {
                return PlayerState.from(message);
            }
        }
    }

    private static PlayerState pumpTicks(BridgeClient client, BridgeWorldStateSource source, int count)
            throws Exception {
        PlayerState last = null;
        for (int i = 0; i < count; i++) {
            PlayerState state = nextPlayerState(client, source);
            if (state == null) return last;
            last = state;
        }
        return last;
    }

    private static PlayerState waitAt(BridgeClient client, BridgeWorldStateSource source,
                                      double x, double y, double z, long timeoutMs) throws Exception {
        long end = System.currentTimeMillis() + timeoutMs;
        while (System.currentTimeMillis() < end) {
            PlayerState state = nextPlayerState(client, source);
            if (state == null) return null;
            if (state.onGround() && Math.abs(state.x() - x) < 0.35 && Math.abs(state.z() - z) < 0.35
                    && Math.abs(state.y() - y) < 0.1 && Math.hypot(state.vx(), state.vz()) < 0.05) {
                return state;
            }
        }
        return null;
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
