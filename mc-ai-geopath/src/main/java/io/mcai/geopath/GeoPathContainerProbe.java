package io.mcai.geopath;

import com.google.gson.JsonObject;
import io.geopath3d.action.MotionParameters;
import io.geopath3d.action.SnapshotMotionQuery;
import io.geopath3d.api.goal.GoalContext;
import io.geopath3d.api.goal.GoalSpec;
import io.geopath3d.collision.ContactPolicy;
import io.geopath3d.environment.EnvironmentSnapshot;
import io.geopath3d.interaction.BlockDescriptor;
import io.geopath3d.interaction.ContainerPlan;
import io.geopath3d.interaction.ContainerRequest;
import io.geopath3d.interaction.InteractionPlanner;
import io.geopath3d.interaction.InteractionStand;
import io.geopath3d.movement.MovementProfile;
import io.geopath3d.runtime.IncrementalSnapshotCollector;
import io.geopath3d.runtime.MinecraftPlayerProfiles;
import io.mcai.bridge.protocol.BridgeClient;
import io.mcai.bridge.protocol.BridgeEndpoint;
import io.mcai.bridge.protocol.PlayerState;

import java.nio.file.Files;
import java.nio.file.Path;

/**
 * Container interaction probe: planContainer on a real snapshot of a chest placed by the server
 * console, navigate to the stand, aim, action_use the face toward the player, wait for
 * ChestScreen, read container_snapshot (size 27) and close the screen again.
 */
public final class GeoPathContainerProbe {
    private GeoPathContainerProbe() {
    }

    public static void main(String[] args) {
        try {
            int code = run(args);
            if (code != 0) System.exit(code);
        } catch (Exception e) {
            System.err.println("GEO_CONTAINER_PROBE_ERROR " + e);
            System.exit(2);
        }
    }

    static int run(String[] args) throws Exception {
        if (args.length < 1) throw new IllegalArgumentException("usage: GeoPathContainerProbe <endpoint.json> [timeoutSeconds]");
        Path endpointFile = Path.of(args[0]);
        long deadline = System.currentTimeMillis() + (args.length > 1 ? Long.parseLong(args[1]) : 150) * 1000L;
        while (!Files.isRegularFile(endpointFile)) {
            if (System.currentTimeMillis() > deadline) throw new java.io.IOException("endpoint file not found");
            Thread.sleep(200);
        }
        BridgeEndpoint endpoint = BridgeEndpoint.read(endpointFile);
        BridgeWorldStateSource source = new BridgeWorldStateSource();
        try (BridgeClient client = BridgeClient.connect(endpoint)) {
            System.out.println("GEO_CONTAINER_PROBE_HELLO " + client.hello());
            PlayerState start = waitForStart(client, source, deadline);
            if (start == null) {
                System.err.println("GEO_CONTAINER_PROBE_FAILED player never became controllable");
                return 1;
            }
            int bx = (int) Math.floor(start.x());
            int by = (int) Math.floor(start.y());
            int bz = (int) Math.floor(start.z());
            int gx = bx + 3, gy = by, gz = bz;
            System.out.println("GEO_CONTAINER_PROBE_TARGET " + gx + " " + gy + " " + gz);
            System.out.flush();
            Thread.sleep(2000L);

            int minX = bx - 6, maxX = bx + 8;
            int minY = by - 4, maxY = by + 4;
            int minZ = bz - 6, maxZ = bz + 6;
            if (!requestAndWait(client, source, "c1", minX, minY, minZ, maxX, maxY, maxZ, deadline)) {
                System.err.println("GEO_CONTAINER_PROBE_FAILED no blocks_snapshot");
                return 1;
            }
            IncrementalSnapshotCollector collector = new IncrementalSnapshotCollector(source,
                    source.worldIdentity(), source.worldDimension(), minX, minY, minZ, maxX, maxY, maxZ, 1024);
            int slices = 0;
            while (!collector.isComplete() && slices++ < 10000) collector.collectSlice(1024);
            if (!collector.isComplete() || !collector.isConsistent()) {
                System.err.println("GEO_CONTAINER_PROBE_FAILED snapshot incomplete: " + collector.inconsistency());
                return 1;
            }
            EnvironmentSnapshot env = collector.build().snapshot();
            io.geopath3d.runtime.PlayerState player = io.geopath3d.runtime.PlayerState.ofMinecraftFeet(
                    start.x(), start.y(), start.z(), start.width(),
                    start.height(), start.onGround(), start.inWater(), start.inLava(), start.flying(),
                    start.swimming(), start.passenger());
            MotionParameters motion = GeoPathNavigationSession.motionFrom(start);
            MovementProfile profile = MinecraftPlayerProfiles.fromState(player, motion,
                    new SnapshotMotionQuery(env), env.hasSurfaceProperties());
            GoalContext ctx = new GoalContext(env, player, start.yaw(), start.tick(), java.util.Map.of(), profile,
                    GoalContext.DEFAULT_INTERACTION_REACH, GoalContext.DEFAULT_EYE_HEIGHT);
            ContainerRequest request = new ContainerRequest(new BlockDescriptor("minecraft:chest"),
                    gx, gy, gz, "ContainerScreen", 120);
            ContainerPlan plan = new InteractionPlanner(ContactPolicy.ALLOW_TOUCHING).planContainer(request, ctx);
            System.out.println("GEO_CONTAINER_PROBE_PLAN status=" + plan.status() + " stands=" + plan.stands().size()
                    + " diagnostics=" + plan.diagnostics());
            if (!plan.executable()) {
                System.err.println("GEO_CONTAINER_PROBE_FAILED plan not executable: " + plan.status());
                return 1;
            }
            InteractionStand stand = InteractionVerifier.chooseStand(plan.stands(), 4.5);
            if (stand == null) {
                System.err.println("GEO_CONTAINER_PROBE_FAILED no stand within reach");
                return 1;
            }
            System.out.println("GEO_CONTAINER_PROBE_STAND feet=" + stand.feetPosition().x() + ","
                    + stand.feetPosition().y() + "," + stand.feetPosition().z() + " eye=" + stand.eyeDistance());

            GeoPathNavigationSession session = new GeoPathNavigationSession(source,
                    new GoalSpec.WorldPosition(stand.feetPosition()), minX, minY, minZ, maxX, maxY, maxZ, 512);
            boolean inputHeld = false;
            boolean arrived = false;
            while (System.currentTimeMillis() < deadline) {
                PlayerState state = nextState(client, source);
                if (state == null) throw new java.io.IOException("bridge closed while navigating");
                if (!state.controllable()) {
                    client.send(BridgeClient.releaseInput());
                    inputHeld = false;
                    System.err.println("GEO_CONTAINER_PROBE_FAILED screen open during navigation");
                    return 1;
                }
                GeoPathNavigationSession.Step step = session.tick(state, state.tick(), false);
                if (step.phase() == GeoPathNavigationSession.Phase.RUNNING && !step.releaseInput()) {
                    if (Float.isFinite(step.output().yawDegrees())) {
                        client.send(BridgeClient.setLook(step.output().yawDegrees(), 0f));
                    }
                    client.send(BridgeClient.setInput(step.output().forward(), step.output().sideways(),
                            step.output().jump(), step.output().sneak(), step.output().sprint()));
                    inputHeld = true;
                } else if (inputHeld) {
                    client.send(BridgeClient.releaseInput());
                    inputHeld = false;
                }
                if (step.phase() == GeoPathNavigationSession.Phase.ARRIVED) {
                    arrived = true;
                    break;
                }
                if (step.phase() == GeoPathNavigationSession.Phase.FAILED
                        || step.phase() == GeoPathNavigationSession.Phase.STALE) {
                    System.err.println("GEO_CONTAINER_PROBE_FAILED nav: " + step.detail());
                    break;
                }
            }
            if (inputHeld) client.send(BridgeClient.releaseInput());
            if (!arrived) {
                System.err.println("GEO_CONTAINER_PROBE_FAILED navigation to stand failed");
                return 1;
            }
            System.out.println("GEO_CONTAINER_PROBE_ARRIVED");

            client.send(BridgeClient.setLook(stand.yawDegrees(), stand.pitchDegrees()));
            if (!waitLook(client, stand.yawDegrees(), stand.pitchDegrees(), 2.0f, deadline)) {
                System.err.println("GEO_CONTAINER_PROBE_FAILED look did not settle");
                return 1;
            }
            System.out.println("GEO_CONTAINER_PROBE_LOOK_OK");

            double dx = stand.feetPosition().x() - (gx + 0.5);
            double dz = stand.feetPosition().z() - (gz + 0.5);
            String face;
            if (Math.abs(dx) >= Math.abs(dz)) face = dx > 0 ? "east" : "west";
            else face = dz > 0 ? "south" : "north";
            JsonObject use = BridgeClient.message("action_use");
            use.addProperty("hand", "main");
            use.addProperty("x", gx);
            use.addProperty("y", gy);
            use.addProperty("z", gz);
            use.addProperty("face", face);
            use.addProperty("u", 0.5);
            use.addProperty("v", 0.5);
            client.send(use);
            System.out.println("GEO_CONTAINER_PROBE_USE face=" + face);

            boolean screenOpened = false;
            long screenLimit = System.currentTimeMillis() + 8000L;
            while (System.currentTimeMillis() < screenLimit) {
                JsonObject message = client.read();
                if (message == null) throw new java.io.IOException("bridge closed while waiting for screen");
                source.apply(message);
                if ("player_state".equals(message.get("type").getAsString())
                        && message.has("screen")
                        && message.get("screen").getAsString().contains("ContainerScreen")) {
                    screenOpened = true;
                    System.out.println("GEO_CONTAINER_PROBE_SCREEN class=" + message.get("screen").getAsString());
                    break;
                }
            }
            if (!screenOpened) {
                System.err.println("GEO_CONTAINER_PROBE_FAILED chest screen did not open");
                return 1;
            }
            boolean verified = InteractionVerifier.screenOpened(plan.verification(), "ContainerScreen");
            System.out.println("GEO_CONTAINER_PROBE_VERIFY screenOk=" + verified
                    + " expected=" + plan.verification().expectedScreen());

            JsonObject container = BridgeClient.message("request_container");
            container.addProperty("requestId", "cont1");
            container.addProperty("x", gx);
            container.addProperty("y", gy);
            container.addProperty("z", gz);
            client.send(container);
            int size = -1;
            long contLimit = System.currentTimeMillis() + 5000L;
            while (System.currentTimeMillis() < contLimit) {
                JsonObject message = client.read();
                if (message == null) throw new java.io.IOException("bridge closed while waiting for container");
                source.apply(message);
                if ("container_snapshot".equals(message.get("type").getAsString())
                        && "cont1".equals(message.get("requestId").getAsString())) {
                    size = message.get("size").getAsInt();
                    break;
                }
            }
            System.out.println("GEO_CONTAINER_PROBE_SNAPSHOT size=" + size);
            // A 1.21.1 chest menu has 27 chest slots followed by the 36 player inventory slots.
            if (!verified || size != 63) {
                System.err.println("GEO_CONTAINER_PROBE_FAILED verification failed (screenOk=" + verified
                        + ", size=" + size + ")");
                return 1;
            }
            client.send(BridgeClient.message("close_screen"));
            boolean closed = false;
            long closeLimit = System.currentTimeMillis() + 5000L;
            while (System.currentTimeMillis() < closeLimit) {
                JsonObject message = client.read();
                if (message == null) throw new java.io.IOException("bridge closed while closing screen");
                source.apply(message);
                if ("player_state".equals(message.get("type").getAsString())
                        && (!message.has("screen") || message.get("screen").getAsString().isEmpty())) {
                    closed = true;
                    break;
                }
            }
            System.out.println("GEO_CONTAINER_PROBE_CLOSED " + closed);
            if (!closed) {
                System.err.println("GEO_CONTAINER_PROBE_FAILED screen did not close");
                return 1;
            }
            System.out.println("GEO_CONTAINER_PROBE_OK");
            return 0;
        }
    }

    private static PlayerState nextState(BridgeClient client, BridgeWorldStateSource source) throws Exception {
        while (true) {
            JsonObject message = client.read();
            if (message == null) return null;
            source.apply(message);
            if ("player_state".equals(message.get("type").getAsString())) return PlayerState.from(message);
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

    private static boolean waitLook(BridgeClient client, float yaw, float pitch, float tolerance,
                                    long deadline) throws Exception {
        long limit = Math.min(deadline, System.currentTimeMillis() + 5000L);
        while (System.currentTimeMillis() < limit) {
            JsonObject message = client.read();
            if (message == null) throw new java.io.IOException("bridge closed while waiting for look");
            if (!"player_state".equals(message.get("type").getAsString())) continue;
            float curYaw = message.get("yaw").getAsFloat();
            float curPitch = message.get("pitch").getAsFloat();
            float dy = Math.abs(((curYaw - yaw) % 360 + 540) % 360 - 180);
            if (dy <= tolerance && Math.abs(curPitch - pitch) <= tolerance) return true;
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
