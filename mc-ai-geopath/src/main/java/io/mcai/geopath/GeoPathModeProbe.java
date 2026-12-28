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
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Set;

/**
 * Real-client probe for SPRINT / SNEAK movement: drives the same program Move node through the
 * mode-aware navigation session and bridge input, compares tick counts against WALK over the same
 * distance, and verifies the client reports sprinting/sneaking state.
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
        if (args.length < 1) throw new IllegalArgumentException("usage: GeoPathModeProbe <endpoint.json> [timeoutSeconds]");
        Path endpointFile = Path.of(args[0]);
        long deadline = System.currentTimeMillis() + (args.length > 1 ? Long.parseLong(args[1]) : 180) * 1000L;
        while (!Files.isRegularFile(endpointFile)) {
            if (System.currentTimeMillis() > deadline) throw new java.io.IOException("endpoint file not found");
            Thread.sleep(200);
        }
        BridgeEndpoint endpoint = BridgeEndpoint.read(endpointFile);
        BridgeWorldStateSource source = new BridgeWorldStateSource();
        try (BridgeClient client = BridgeClient.connect(endpoint)) {
            System.out.println("GEO_MODE_PROBE_HELLO " + client.hello());
            PlayerState start = waitForStart(client, source, deadline);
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
            if (!requestAndWait(client, source, "mode1", minX, minY, minZ, maxX, maxY, maxZ, deadline)) {
                System.err.println("GEO_MODE_PROBE_FAILED no blocks_snapshot");
                return 1;
            }
            GeoPathTaskBridgeHost host = new GeoPathTaskBridgeHost(client, source, minX, minY, minZ, maxX, maxY, maxZ);
            GoalSpec home = new GoalSpec.WorldPosition(new Vector3(bx + 0.5, by, bz + 0.5));
            GoalSpec east = new GoalSpec.WorldPosition(new Vector3(bx + 4.5, by, bz + 0.5));
            long runDeadline = System.currentTimeMillis() + 120_000L;

            MoveResult walk = move(host, MovementMode.WALK, east, runDeadline);
            if (!walk.ok) return fail("walk", walk);
            MoveResult back1 = move(host, MovementMode.WALK, home, runDeadline);
            if (!back1.ok) return fail("walk-back", back1);
            MoveResult sprint = move(host, MovementMode.SPRINT, east, runDeadline);
            if (!sprint.ok) return fail("sprint", sprint);
            MoveResult back2 = move(host, MovementMode.WALK, home, runDeadline);
            if (!back2.ok) return fail("walk-back2", back2);
            MoveResult sneak = move(host, MovementMode.SNEAK, east, runDeadline);
            if (!sneak.ok) return fail("sneak", sneak);

            PlayerState last = host.lastState();
            double movedWalk = Math.hypot(walk.endX - start.x(), walk.endZ - start.z());
            System.out.println(String.format(Locale.ROOT,
                    "GEO_MODE_PROBE_MOVE_BACK1 ticks=%d start=%.3f end=%.3f,%s",
                    back1.ticks, back1.startX, back1.endX, back1.detail));
            System.out.println(String.format(Locale.ROOT,
                    "GEO_MODE_PROBE_MOVE_BACK2 ticks=%d start=%.3f end=%.3f,%s",
                    back2.ticks, back2.startX, back2.endX, back2.detail));
            System.out.println(String.format(Locale.ROOT,
                    "GEO_MODE_PROBE_WALK ticks=%d start=%.3f end=%.3f,%.3f,%.3f sprintSeen=%s sneakSeen=%s",
                    walk.ticks, walk.startX, walk.endX, walk.endY, walk.endZ, walk.sprintSeen, walk.sneakSeen));
            System.out.println(String.format(Locale.ROOT,
                    "GEO_MODE_PROBE_SPRINT ticks=%d start=%.3f end=%.3f,%.3f,%.3f sprintSeen=%s sneakSeen=%s ratio=%.2f",
                    sprint.ticks, sprint.startX, sprint.endX, sprint.endY, sprint.endZ, sprint.sprintSeen, sprint.sneakSeen,
                    walk.ticks == 0 ? 0.0 : (double) sprint.ticks / walk.ticks));
            System.out.println(String.format(Locale.ROOT,
                    "GEO_MODE_PROBE_SNEAK ticks=%d start=%.3f end=%.3f,%.3f,%.3f sprintSeen=%s sneakSeen=%s ratio=%.2f",
                    sneak.ticks, sneak.startX, sneak.endX, sneak.endY, sneak.endZ, sneak.sprintSeen, sneak.sneakSeen,
                    walk.ticks == 0 ? 0.0 : (double) sneak.ticks / walk.ticks));

            boolean ok = sprint.ticks < walk.ticks && sneak.ticks > walk.ticks
                    && sprint.sprintSeen && sneak.sneakSeen && last != null && last.onGround();
            if (!ok) {
                System.err.println("GEO_MODE_PROBE_FAILED ticks walk=" + walk.ticks + " sprint=" + sprint.ticks
                        + " sneak=" + sneak.ticks + " sprintSeen=" + sprint.sprintSeen
                        + " sneakSeen=" + sneak.sneakSeen);
                return 1;
            }
            System.out.println("GEO_MODE_PROBE_OK");
            return 0;
        }
    }

    private static int fail(String what, MoveResult result) {
        System.err.println("GEO_MODE_PROBE_FAILED " + what + " detail=" + result.detail + " ticks=" + result.ticks);
        return 1;
    }

    private record MoveResult(boolean ok, int ticks, double startX, double endX, double endY, double endZ,
                              boolean sprintSeen, boolean sneakSeen, String detail) {
    }

    private static MoveResult move(GeoPathTaskBridgeHost host, MovementMode mode, GoalSpec goal, long deadline) {
        GeoPathTaskSession session = new GeoPathTaskSession(compile(new ProgramNode.Move(mode, goal)));
        PlayerState before = host.lastState();
        double startX = before == null ? Double.NaN : before.x();
        session.start();
        int ticks = 0;
        boolean sprintSeen = false;
        boolean sneakSeen = false;
        while (session.state() == GeoPathTaskSession.State.RUNNING && ticks++ < 3000) {
            session.tick(host);
            PlayerState state = host.lastState();
            if (state != null) {
                sprintSeen |= state.sprinting();
                sneakSeen |= state.sneaking();
            }
            if (System.currentTimeMillis() > deadline) break;
        }
        PlayerState last = host.lastState();
        double ex = last == null ? 0 : last.x();
        double ey = last == null ? 0 : last.y();
        double ez = last == null ? 0 : last.z();
        boolean ok = session.state() == GeoPathTaskSession.State.COMPLETED;
        return new MoveResult(ok, ticks, startX, ex, ey, ez, sprintSeen, sneakSeen, session.detail());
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
