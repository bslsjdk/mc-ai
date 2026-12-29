package io.mcai.geopath;

import com.google.gson.JsonObject;
import io.geopath3d.api.GeoPath3D;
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
 * Real-client probe for the program runner: Move (east) -> Wait -> LookAt -> Move (back), driven
 * through GeoPathBridgeHost over the bridge (navigation session + set_look/set_input).
 */
public final class GeoPathProgramProbe {
    private GeoPathProgramProbe() {
    }

    public static void main(String[] args) {
        try {
            int code = run(args);
            if (code != 0) System.exit(code);
        } catch (Exception e) {
            System.err.println("GEO_PROGRAM_PROBE_ERROR " + e);
            System.exit(2);
        }
    }

    static int run(String[] args) throws Exception {
        if (args.length < 1) throw new IllegalArgumentException("usage: GeoPathProgramProbe <endpoint.json> [timeoutSeconds]");
        Path endpointFile = Path.of(args[0]);
        long deadline = System.currentTimeMillis() + (args.length > 1 ? Long.parseLong(args[1]) : 150) * 1000L;
        while (!Files.isRegularFile(endpointFile)) {
            if (System.currentTimeMillis() > deadline) throw new java.io.IOException("endpoint file not found");
            Thread.sleep(200);
        }
        BridgeEndpoint endpoint = BridgeEndpoint.read(endpointFile);
        BridgeWorldStateSource source = new BridgeWorldStateSource();
        try (BridgeClient client = BridgeClient.connect(endpoint)) {
            System.out.println("GEO_PROGRAM_PROBE_HELLO " + client.hello());
            PlayerState start = waitForStart(client, source, deadline);
            if (start == null) {
                System.err.println("GEO_PROGRAM_PROBE_FAILED player never became controllable");
                return 1;
            }
            int bx = (int) Math.floor(start.x());
            int by = (int) Math.floor(start.y());
            int bz = (int) Math.floor(start.z());
            int minX = bx - 6, maxX = bx + 8;
            int minY = by - 4, maxY = by + 4;
            int minZ = bz - 4, maxZ = bz + 4;
            JsonObject request = BridgeClient.message("request_blocks");
            request.addProperty("requestId", "prog1");
            request.addProperty("minX", minX);
            request.addProperty("minY", minY);
            request.addProperty("minZ", minZ);
            request.addProperty("maxX", maxX);
            request.addProperty("maxY", maxY);
            request.addProperty("maxZ", maxZ);
            client.send(request);
            boolean gotSnapshot = false;
            long limit = System.currentTimeMillis() + 15000L;
            while (System.currentTimeMillis() < limit) {
                JsonObject message = client.read();
                if (message == null) throw new java.io.IOException("bridge closed while waiting for blocks");
                source.apply(message);
                if ("blocks_snapshot".equals(message.get("type").getAsString())
                        && "prog1".equals(message.get("requestId").getAsString())) {
                    gotSnapshot = true;
                    break;
                }
            }
            if (!gotSnapshot) {
                System.err.println("GEO_PROGRAM_PROBE_FAILED no blocks_snapshot");
                return 1;
            }
            int goalX = bx + 4;
            double targetY = by;
            GoalSpec out = new GoalSpec.WorldPosition(new Vector3(goalX + 0.5, targetY, bz + 0.5));
            GoalSpec back = new GoalSpec.WorldPosition(new Vector3(start.x(), start.y(), start.z()));
            ProgramNode root = new ProgramNode.Sequence(List.of(
                    new ProgramNode.Move(io.geopath3d.api.MovementMode.WALK, out),
                    new ProgramNode.Wait(5),
                    new ProgramNode.LookAt(90f, 0f),
                    new ProgramNode.Move(io.geopath3d.api.MovementMode.WALK, back)));
            var caps = new GeoPath3D().capabilities();
            var compiled = ProgramCompiler.compile(root, Map.of(), caps, caps.limits());
            if (!compiled.ok()) {
                System.err.println("GEO_PROGRAM_PROBE_FAILED compile: " + compiled.errors());
                return 1;
            }
            GeoPathBridgeHost host = new GeoPathBridgeHost(client, source, minX, minY, minZ, maxX, maxY, maxZ);
            GeoPathProgramRunner.Result result = new GeoPathProgramRunner(compiled.requireProgram(), host).run();
            System.out.println("GEO_PROGRAM_PROBE_RESULT ok=" + result.ok() + " note=" + result.note()
                    + " hostNote=" + host.note());
            if (!result.ok()) {
                System.err.println("GEO_PROGRAM_PROBE_FAILED " + result.note());
                return 1;
            }
            System.out.println("GEO_PROGRAM_PROBE_OK");
            return 0;
        }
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
            System.out.println("GEO_PROGRAM_PROBE_WAIT_TIMEOUT"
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
