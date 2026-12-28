package io.mcai.geopath;

import com.google.gson.JsonObject;
import io.geopath3d.environment.SurfaceProperties;
import io.geopath3d.geometry.Shape3D;
import io.geopath3d.runtime.WorldStateSource;
import io.mcai.bridge.protocol.BridgeClient;
import io.mcai.bridge.protocol.BridgeEndpoint;
import io.mcai.bridge.protocol.PlayerState;

import java.nio.file.Files;
import java.nio.file.Path;

/**
 * Real-client probe for the GeoPath3D adapter: connects to the bridge agent, feeds bridge
 * messages into {@link BridgeWorldStateSource} and checks the WorldStateSource answers for the
 * player's loaded chunk, ground collision shape and surface properties.
 */
public final class GeoPathStateProbe {
    private GeoPathStateProbe() {
    }

    public static void main(String[] args) {
        try {
            if (args.length > 0 && "--mode".equals(args[0])) {
                String[] rest = new String[args.length - 1];
                System.arraycopy(args, 1, rest, 0, rest.length);
                int code = GeoPathModeProbe.run(rest);
                if (code != 0) {
                    System.exit(code);
                }
                return;
            }
            if (args.length > 0 && "--task".equals(args[0])) {
                String[] rest = new String[args.length - 1];
                System.arraycopy(args, 1, rest, 0, rest.length);
                int code = GeoPathTaskProbe.run(rest);
                if (code != 0) {
                    System.exit(code);
                }
                return;
            }
            if (args.length > 0 && "--entity".equals(args[0])) {
                String[] rest = new String[args.length - 1];
                System.arraycopy(args, 1, rest, 0, rest.length);
                int code = GeoPathEntityProbe.run(rest);
                if (code != 0) {
                    System.exit(code);
                }
                return;
            }
            if (args.length > 0 && "--ops".equals(args[0])) {
                String[] rest = new String[args.length - 1];
                System.arraycopy(args, 1, rest, 0, rest.length);
                int code = GeoPathOpsProbe.run(rest);
                if (code != 0) {
                    System.exit(code);
                }
                return;
            }
            if (args.length > 0 && "--container".equals(args[0])) {
                String[] rest = new String[args.length - 1];
                System.arraycopy(args, 1, rest, 0, rest.length);
                int code = GeoPathContainerProbe.run(rest);
                if (code != 0) {
                    System.exit(code);
                }
                return;
            }
            if (args.length > 0 && "--program".equals(args[0])) {
                String[] rest = new String[args.length - 1];
                System.arraycopy(args, 1, rest, 0, rest.length);
                int code = GeoPathProgramProbe.run(rest);
                if (code != 0) {
                    System.exit(code);
                }
                return;
            }
            if (args.length > 0 && "--place".equals(args[0])) {
                String[] rest = new String[args.length - 1];
                System.arraycopy(args, 1, rest, 0, rest.length);
                int code = GeoPathPlaceProbe.run(rest);
                if (code != 0) {
                    System.exit(code);
                }
                return;
            }
            if (args.length > 0 && "--delta".equals(args[0])) {
                String[] rest = new String[args.length - 1];
                System.arraycopy(args, 1, rest, 0, rest.length);
                int code = GeoPathDeltaProbe.run(rest);
                if (code != 0) {
                    System.exit(code);
                }
                return;
            }
            if (args.length > 0 && "--nav".equals(args[0])) {
                String[] rest = new String[args.length - 1];
                System.arraycopy(args, 1, rest, 0, rest.length);
                int code = GeoPathNavProbe.run(rest);
                if (code != 0) {
                    System.exit(code);
                }
                return;
            }
            int code = run(args);
            if (code != 0) {
                System.exit(code);
            }
        } catch (Exception e) {
            System.err.println("GEO_STATE_PROBE_ERROR " + e);
            System.exit(2);
        }
    }

    static int run(String[] args) throws Exception {
        if (args.length < 1) {
            throw new IllegalArgumentException("usage: GeoPathStateProbe <endpoint.json> [timeoutSeconds]");
        }
        Path endpointFile = Path.of(args[0]);
        long deadline = System.currentTimeMillis() + (args.length > 1 ? Long.parseLong(args[1]) : 120) * 1000L;
        while (!Files.isRegularFile(endpointFile)) {
            if (System.currentTimeMillis() > deadline) {
                throw new java.io.IOException("endpoint file not found: " + endpointFile);
            }
            Thread.sleep(200);
        }
        BridgeEndpoint endpoint = BridgeEndpoint.read(endpointFile);
        BridgeWorldStateSource source = new BridgeWorldStateSource();
        try (BridgeClient client = BridgeClient.connect(endpoint)) {
            System.out.println("GEO_STATE_PROBE_HELLO " + client.hello());
            int reqBx = 0, reqBy = 0, reqBz = 0;
            PlayerState start = null;
            int eligible = 0;
            while (System.currentTimeMillis() < deadline) {
                JsonObject message = client.read();
                if (message == null) {
                    throw new java.io.IOException("bridge closed");
                }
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
            if (start == null) {
                System.err.println("GEO_STATE_PROBE_FAILED player never became controllable");
                return 1;
            }
            int bx = (int) Math.floor(start.x());
            int by = (int) Math.floor(start.y());
            int bz = (int) Math.floor(start.z());
            reqBx = bx;
            reqBy = by;
            reqBz = bz;
            System.out.println("GEO_STATE_PROBE_PLAYER x=" + start.x() + " y=" + start.y() + " z=" + start.z()
                    + " block=" + bx + "," + by + "," + bz
                    + " width=" + start.width() + " height=" + start.height()
                    + " onGround=" + start.onGround() + " inWater=" + start.inWater()
                    + " inLava=" + start.inLava() + " flying=" + start.flying()
                    + " swimming=" + start.swimming() + " passenger=" + start.passenger()
                    + " sneaking=" + start.sneaking() + " sprinting=" + start.sprinting()
                    + " eyeHeight=" + start.eyeHeight()
                    + " gravity=" + start.gravity() + " stepHeight=" + start.stepHeight()
                    + " jumpVelocity=" + start.jumpVelocity() + " groundSpeed=" + start.groundSpeed()
                    + " groundSlipperiness=" + start.groundSlipperiness()
                    + " airSpeed=" + start.airSpeed() + " sprintAirSpeed=" + start.sprintAirSpeed());
            JsonObject request = BridgeClient.message("request_blocks");
            request.addProperty("requestId", "geo1");
            request.addProperty("minX", bx - 2);
            request.addProperty("minY", by - 9);
            request.addProperty("minZ", bz - 2);
            request.addProperty("maxX", bx + 2);
            request.addProperty("maxY", by + 1);
            request.addProperty("maxZ", bz + 2);
            client.send(request);
            boolean gotSnapshot = false;
            long blockDeadline = System.currentTimeMillis() + 30000L;
            while (System.currentTimeMillis() < blockDeadline) {
                JsonObject message = client.read();
                if (message == null) {
                    throw new java.io.IOException("bridge closed while waiting for blocks");
                }
                source.apply(message);
                if ("blocks_snapshot".equals(message.get("type").getAsString())
                        && "geo1".equals(message.get("requestId").getAsString())) {
                    System.out.println("GEO_STATE_PROBE_SNAPSHOT " + message.toString().substring(0,
                            Math.min(260, message.toString().length())));
                    gotSnapshot = true;
                    break;
                }
            }
            if (!gotSnapshot) {
                System.err.println("GEO_STATE_PROBE_FAILED no blocks_snapshot");
                return 1;
            }
            WorldStateSource.ChunkState chunkState = source.chunkState(bx, bz);
            Shape3D groundShape = null;
            int groundY = Integer.MIN_VALUE;
            for (int y = by - 1; y >= by - 9; y--) {
                Shape3D shape = source.collisionShapeAt(bx, y, bz);
                if (shape != null) {
                    groundShape = shape;
                    groundY = y;
                    break;
                }
            }
            SurfaceProperties surface = groundY == Integer.MIN_VALUE ? null
                    : source.surfacePropertiesAt(bx, groundY, bz);
            System.out.println("GEO_STATE_PROBE chunk=" + chunkState + " groundY=" + groundY
                    + " shape=" + (groundShape == null ? "null" : groundShape.getClass().getSimpleName())
                    + " surfaceKnown=" + (surface != null && surface.known())
                    + " environmentVersion=" + source.environmentVersion()
                    + " chunkVersion=" + source.chunkVersion(bx, bz)
                    + " lifecycle=" + source.chunkLifecycleVersion(bx, bz)
                    + " shapes=" + source.shapeCount() + " chunks=" + source.chunkCount()
                    + " stateId=" + source.stateIdAt(bx, groundY, bz)
                    + " atFeetMinus1=" + source.stateIdAt(bx, by - 1, bz)
                    + " reliable=" + source.reliableChunkVersions()
                    + " world=" + source.worldIdentity() + " dimension=" + source.worldDimension()
                    + " minY=" + source.minY() + " maxY=" + source.maxY());
            boolean ok = chunkState == WorldStateSource.ChunkState.LOADED && groundShape != null
                    && surface != null && surface.known() && source.worldIdentity() != null
                    && source.worldDimension() != null && source.minY() < source.maxY();
            if (!ok) {
                System.err.println("GEO_STATE_PROBE_FAILED state source checks failed");
                return 1;
            }
            System.out.println("GEO_STATE_PROBE_OK");
            return 0;
        }
    }
}
