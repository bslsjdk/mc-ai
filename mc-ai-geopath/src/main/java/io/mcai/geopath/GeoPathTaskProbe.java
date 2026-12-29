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
import java.util.List;
import java.util.Map;

/**
 * Real-client probe for the task lifecycle runtime ({@link GeoPathTaskSession}): a program is
 * paused mid-move (input released, no movement while paused), resumed to completion; a second
 * program is replaced via MODIFY (stale version rejected, matching version restarts on the new
 * program); a third program is cancelled mid-move (input released, player stops).
 */
public final class GeoPathTaskProbe {
    private GeoPathTaskProbe() {
    }

    public static void main(String[] args) {
        try {
            int code = run(args);
            if (code != 0) System.exit(code);
        } catch (Exception e) {
            System.err.println("GEO_TASK_PROBE_ERROR " + e);
            System.exit(2);
        }
    }

    private static ProgramCompiler.CompiledProgram compile(ProgramNode root) {
        Capabilities caps = new GeoPath3D().capabilities();
        ProgramCompiler.CompileResult result = ProgramCompiler.compile(root, Map.of(), caps, caps.limits());
        if (!result.ok()) throw new IllegalStateException("compile errors: " + result.errors());
        return result.requireProgram();
    }

    static int run(String[] args) throws Exception {
        if (args.length < 1) throw new IllegalArgumentException("usage: GeoPathTaskProbe <endpoint.json> [timeoutSeconds]");
        Path endpointFile = Path.of(args[0]);
        long deadline = System.currentTimeMillis() + (args.length > 1 ? Long.parseLong(args[1]) : 150) * 1000L;
        while (!Files.isRegularFile(endpointFile)) {
            if (System.currentTimeMillis() > deadline) throw new java.io.IOException("endpoint file not found");
            Thread.sleep(200);
        }
        BridgeEndpoint endpoint = BridgeEndpoint.read(endpointFile);
        BridgeWorldStateSource source = new BridgeWorldStateSource();
        try (BridgeClient client = BridgeClient.connect(endpoint)) {
            System.out.println("GEO_TASK_PROBE_HELLO " + client.hello());
            PlayerState start = waitForStart(client, source, deadline);
            if (start == null) {
                System.err.println("GEO_TASK_PROBE_FAILED player never became controllable");
                return 1;
            }
            deadline = System.currentTimeMillis() + 120_000L;
            int bx = (int) Math.floor(start.x());
            int by = (int) Math.floor(start.y());
            int bz = (int) Math.floor(start.z());
            int minX = bx - 6, maxX = bx + 8;
            int minY = by - 4, maxY = by + 4;
            int minZ = bz - 4, maxZ = bz + 4;
            if (!requestAndWait(client, source, "task1", minX, minY, minZ, maxX, maxY, maxZ, deadline)) {
                System.err.println("GEO_TASK_PROBE_FAILED no blocks_snapshot");
                return 1;
            }
            GeoPathTaskBridgeHost host = new GeoPathTaskBridgeHost(client, source, minX, minY, minZ, maxX, maxY, maxZ);
            GoalSpec east = new GoalSpec.WorldPosition(new Vector3(bx + 4.5, by, bz + 0.5));

            // A) PAUSE mid-move -> no movement while paused -> RESUME -> COMPLETED
            GeoPathTaskSession sessionA = new GeoPathTaskSession(compile(new ProgramNode.Sequence(List.of(
                    new ProgramNode.Move(MovementMode.WALK, east),
                    new ProgramNode.Wait(4),
                    new ProgramNode.LookAt(90f, 0f)))));
            sessionA.start();
            int ticks = 0;
            boolean paused = false;
            double movedWhilePaused = Double.NaN;
            while (sessionA.state() == GeoPathTaskSession.State.RUNNING && ticks++ < 2000) {
                if (!paused && ticks >= 15) {
                    sessionA.pause();
                    paused = true;
                    double xAtPause = host.lastState() == null ? 0 : host.lastState().x();
                    for (int i = 0; i < 10; i++) {
                        host.pump();
                    }
                    movedWhilePaused = host.lastState() == null ? 0 : Math.abs(host.lastState().x() - xAtPause);
                    System.out.println("GEO_TASK_PROBE_PAUSE state=" + sessionA.state()
                            + " movedWhilePaused=" + movedWhilePaused);
                    if (sessionA.state() != GeoPathTaskSession.State.PAUSED) {
                        System.err.println("GEO_TASK_PROBE_FAILED pause state " + sessionA.state());
                        return 1;
                    }
                    sessionA.resume();
                }
                sessionA.tick(host);
                if (System.currentTimeMillis() > deadline) {
                    System.err.println("GEO_TASK_PROBE_FAILED timeout in pause scenario");
                    return 1;
                }
            }
            if (sessionA.state() != GeoPathTaskSession.State.COMPLETED || !paused || movedWhilePaused > 1.0) {
                System.err.println("GEO_TASK_PROBE_FAILED pause scenario state=" + sessionA.state()
                        + " paused=" + paused + " moved=" + movedWhilePaused + " detail=" + sessionA.detail());
                return 1;
            }
            System.out.println("GEO_TASK_PROBE_PAUSE_OK ticks=" + ticks);

            // B) MODIFY: stale version rejected, matching version replaces the program
            for (int i = 0; i < 10; i++) {
                host.pump();
            }
            GeoPathTaskSession sessionB = new GeoPathTaskSession(compile(
                    new ProgramNode.Move(MovementMode.WALK, new GoalSpec.WorldPosition(
                            new Vector3(bx - 3.5, by, bz + 0.5)))));
            sessionB.start();
            for (int i = 0; i < 8; i++) {
                sessionB.tick(host);
            }
            ProgramNode modified = new ProgramNode.Sequence(List.of(
                    new ProgramNode.Wait(2),
                    new ProgramNode.LookAt(180f, 0f)));
            System.out.println("GEO_TASK_PROBE_MODIFY_PRE state=" + sessionB.state()
                    + " detail=" + sessionB.detail() + " note=" + host.note()
                    + " player=" + (host.lastState() == null ? "null"
                    : String.format(java.util.Locale.ROOT, "%.3f,%.3f,%.3f", host.lastState().x(),
                    host.lastState().y(), host.lastState().z())));
            boolean staleRejected = !sessionB.modify(compile(modified), 5);
            boolean modifiedOk = sessionB.modify(compile(modified), 0);
            if (!modifiedOk && sessionB.version() == 0) {
                // The stage verifies optimistic-concurrency MODIFY, not navigation; if the
                // preceding Move terminated early (transient nav failure), restart this stage
                // once with fresh pump/settle instead of reporting a version-handling failure.
                System.out.println("GEO_TASK_PROBE_MODIFY_RETRY state=" + sessionB.state()
                        + " detail=" + sessionB.detail() + " note=" + host.note());
                for (int i = 0; i < 10; i++) host.pump();
                sessionB = new GeoPathTaskSession(compile(
                        new ProgramNode.Move(MovementMode.WALK, new GoalSpec.WorldPosition(
                                new Vector3(bx - 3.5, by, bz + 0.5)))));
                sessionB.start();
                for (int i = 0; i < 8; i++) sessionB.tick(host);
                staleRejected = !sessionB.modify(compile(modified), 5);
                modifiedOk = sessionB.modify(compile(modified), 0);
            }
            System.out.println("GEO_TASK_PROBE_MODIFY staleRejected=" + staleRejected
                    + " applied=" + modifiedOk + " version=" + sessionB.version()
                    + " state=" + sessionB.state() + " detail=" + sessionB.detail()
                    + " note=" + host.note());
            if (!staleRejected || !modifiedOk || sessionB.version() != 1) {
                System.err.println("GEO_TASK_PROBE_FAILED modify version handling");
                return 1;
            }
            int modTicks = 0;
            while (sessionB.state() == GeoPathTaskSession.State.RUNNING && modTicks++ < 300) {
                sessionB.tick(host);
            }
            if (sessionB.state() != GeoPathTaskSession.State.COMPLETED) {
                System.err.println("GEO_TASK_PROBE_FAILED modified program state=" + sessionB.state()
                        + " detail=" + sessionB.detail());
                return 1;
            }
            System.out.println("GEO_TASK_PROBE_MODIFY_OK ticks=" + modTicks);

            // C) CANCEL mid-move: input released, player stops
            GeoPathTaskSession sessionC = new GeoPathTaskSession(compile(
                    new ProgramNode.Move(MovementMode.WALK, new GoalSpec.WorldPosition(
                            new Vector3(bx + 7.5, by, bz + 0.5)))));
            sessionC.start();
            for (int i = 0; i < 10 && sessionC.state() == GeoPathTaskSession.State.RUNNING; i++) {
                sessionC.tick(host);
            }
            boolean cancelled = sessionC.cancel();
            double xAtCancel = host.lastState() == null ? 0 : host.lastState().x();
            for (int i = 0; i < 15; i++) {
                host.pump();
            }
            double movedAfterCancel = host.lastState() == null ? 0 : Math.abs(host.lastState().x() - xAtCancel);
            System.out.println("GEO_TASK_PROBE_CANCEL cancelled=" + cancelled + " state=" + sessionC.state()
                    + " movedAfterCancel=" + movedAfterCancel);
            if (!cancelled || sessionC.state() != GeoPathTaskSession.State.CANCELLED || movedAfterCancel > 1.0) {
                System.err.println("GEO_TASK_PROBE_FAILED cancel scenario");
                return 1;
            }
            System.out.println("GEO_TASK_PROBE_CANCEL_OK");
            System.out.println("GEO_TASK_PROBE_OK");
            return 0;
        }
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
        JsonObject lastPlayerMessage = null;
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
                lastPlayerMessage = message;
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
        if (start == null && lastPlayerMessage != null) {
            System.out.println("GEO_TASK_PROBE_WAIT_TIMEOUT"
                    + " screen=" + (lastPlayerMessage.has("screen") ? lastPlayerMessage.get("screen").getAsString() : "?")
                    + " health=" + (lastPlayerMessage.has("health") ? lastPlayerMessage.get("health").getAsString() : "?")
                    + " maxHealth=" + (lastPlayerMessage.has("maxHealth") ? lastPlayerMessage.get("maxHealth").getAsString() : "?")
                    + " food=" + (lastPlayerMessage.has("foodLevel") ? lastPlayerMessage.get("foodLevel").getAsString() : "?")
                    + " onGround=" + (lastPlayerMessage.has("onGround") ? lastPlayerMessage.get("onGround").getAsString() : "?")
                    + " pos=" + lastPlayerMessage.get("x") + "," + lastPlayerMessage.get("y") + "," + lastPlayerMessage.get("z")
                    + " tick=" + (lastPlayerMessage.has("tick") ? lastPlayerMessage.get("tick").getAsString() : "?"));
        }
        return start;
    }
}
