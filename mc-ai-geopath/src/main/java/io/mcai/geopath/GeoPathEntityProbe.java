package io.mcai.geopath;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import io.geopath3d.action.MotionParameters;
import io.geopath3d.action.SnapshotMotionQuery;
import io.geopath3d.api.goal.GoalContext;
import io.geopath3d.api.goal.GoalSpec;
import io.geopath3d.collision.ContactPolicy;
import io.geopath3d.environment.EnvironmentSnapshot;
import io.geopath3d.interaction.EntityInteractPlan;
import io.geopath3d.interaction.EntityRequest;
import io.geopath3d.interaction.InteractionPlanner;
import io.geopath3d.interaction.InteractionStand;
import io.geopath3d.interaction.Verification;
import io.geopath3d.movement.MovementProfile;
import io.geopath3d.runtime.EntityObservation;
import io.geopath3d.runtime.IncrementalSnapshotCollector;
import io.geopath3d.runtime.MinecraftPlayerProfiles;
import io.mcai.bridge.protocol.BridgeClient;
import io.mcai.bridge.protocol.BridgeEndpoint;
import io.mcai.bridge.protocol.PlayerState;

import java.nio.file.Files;
import java.nio.file.Path;
import java.util.LinkedHashMap;
import java.util.Map;

/**
 * Entity interaction probe: wait for the script to summon a sheep next to the player, observe it
 * through request_entities, plan with InteractionPlanner.planEntityInteract, navigate to the
 * stand, aim, action_attack the entity, then verify the entity is dead in a fresh snapshot.
 */
public final class GeoPathEntityProbe {
    private GeoPathEntityProbe() {
    }

    public static void main(String[] args) {
        try {
            int code = run(args);
            if (code != 0) System.exit(code);
        } catch (Exception e) {
            System.err.println("GEO_ENTITY_PROBE_ERROR " + e);
            System.exit(2);
        }
    }

    static int run(String[] args) throws Exception {
        if (args.length < 1) throw new IllegalArgumentException("usage: GeoPathEntityProbe <endpoint.json> [timeoutSeconds]");
        Path endpointFile = Path.of(args[0]);
        long deadline = System.currentTimeMillis() + (args.length > 1 ? Long.parseLong(args[1]) : 150) * 1000L;
        while (!Files.isRegularFile(endpointFile)) {
            if (System.currentTimeMillis() > deadline) throw new java.io.IOException("endpoint file not found");
            Thread.sleep(200);
        }
        BridgeEndpoint endpoint = BridgeEndpoint.read(endpointFile);
        BridgeWorldStateSource source = new BridgeWorldStateSource();
        try (BridgeClient client = BridgeClient.connect(endpoint)) {
            System.out.println("GEO_ENTITY_PROBE_HELLO " + client.hello());
            PlayerState start = waitForStart(client, source, deadline);
            if (start == null) {
                System.err.println("GEO_ENTITY_PROBE_FAILED player never became controllable");
                return 1;
            }
            // The probe process may have been launched long before the client joined the world;
            // restart the working deadline once the player is controllable.
            deadline = System.currentTimeMillis() + 120_000L;
            int bx = (int) Math.floor(start.x());
            int by = (int) Math.floor(start.y());
            int bz = (int) Math.floor(start.z());
            int minX = bx - 6, maxX = bx + 6;
            int minY = by - 4, maxY = by + 4;
            int minZ = bz - 6, maxZ = bz + 6;
            if (!requestAndWait(client, source, "e1", minX, minY, minZ, maxX, maxY, maxZ, deadline)) {
                System.err.println("GEO_ENTITY_PROBE_FAILED no blocks_snapshot");
                return 1;
            }
            IncrementalSnapshotCollector collector = new IncrementalSnapshotCollector(source,
                    source.worldIdentity(), source.worldDimension(), minX, minY, minZ, maxX, maxY, maxZ, 1024);
            int slices = 0;
            while (!collector.isComplete() && slices++ < 10000) collector.collectSlice(1024);
            if (!collector.isComplete() || !collector.isConsistent()) {
                System.err.println("GEO_ENTITY_PROBE_FAILED snapshot incomplete: " + collector.inconsistency());
                return 1;
            }
            EnvironmentSnapshot env = collector.build().snapshot();

            System.out.println("GEO_ENTITY_PROBE_POS " + bx + " " + by + " " + bz);
            System.out.println("GEO_ENTITY_PROBE_READY");
            System.out.flush();

            BridgeEntityObservations observations = new BridgeEntityObservations(
                    source.worldIdentity(), source.worldDimension());
            long huskId = -1;
            long observedTick = start.tick();
            Map<Long, EntityObservation> entities = new LinkedHashMap<>();
            long summonDeadline = Math.min(deadline, System.currentTimeMillis() + 40000L);
            int rounds = 0;
            while (System.currentTimeMillis() < summonDeadline) {
                JsonObject snapshot = requestEntities(client, source, "ent" + observedTick, 16, deadline);
                if (snapshot == null) continue;
                observedTick = snapshot.get("tick").getAsLong();
                observations.apply(snapshot);
                entities = observations.latest();
                if (rounds++ < 3) {
                    System.out.println("GEO_ENTITY_PROBE_SNAPSHOT count=" + snapshot.getAsJsonArray("entities").size()
                            + " types=" + types(snapshot) + " tick=" + observedTick);
                }
                long found = findType(snapshot, "minecraft:sheep");
                if (found >= 0) {
                    // The server can discard a freshly summoned sheep one tick after adding it;
                    // confirm it is still present before planning around it.
                    Thread.sleep(400L);
                    JsonObject confirm = requestEntities(client, source, "confirm" + observedTick, 16, deadline);
                    if (confirm != null && findType(confirm, "minecraft:sheep") == found) {
                        huskId = found;
                        break;
                    }
                }
                Thread.sleep(250L);
            }
            if (huskId < 0) {
                System.err.println("GEO_ENTITY_PROBE_FAILED no target entity observed");
                return 1;
            }
            System.out.println("GEO_ENTITY_PROBE_OBSERVED entityId=" + huskId + " entities=" + entities.size());

            io.geopath3d.runtime.PlayerState player = io.geopath3d.runtime.PlayerState.ofMinecraftFeet(
                    start.x(), start.y(), start.z(), start.width(),
                    start.height(), start.onGround(), start.inWater(), start.inLava(), start.flying(),
                    start.swimming(), start.passenger());
            MotionParameters motion = GeoPathNavigationSession.motionFrom(start);
            MovementProfile profile = MinecraftPlayerProfiles.fromState(player, motion,
                    new SnapshotMotionQuery(env), env.hasSurfaceProperties());
            GoalContext ctx = new GoalContext(env, player, start.yaw(), observedTick, entities, profile,
                    GoalContext.DEFAULT_INTERACTION_REACH, GoalContext.DEFAULT_EYE_HEIGHT);
            EntityRequest request = new EntityRequest(huskId, "dead", 120);
            EntityInteractPlan plan = new InteractionPlanner(ContactPolicy.ALLOW_TOUCHING).planEntityInteract(request, ctx);
            System.out.println("GEO_ENTITY_PROBE_PLAN status=" + plan.status() + " stands=" + plan.stands().size()
                    + " diagnostics=" + plan.diagnostics());
            if (!plan.executable()) {
                System.err.println("GEO_ENTITY_PROBE_FAILED plan not executable: " + plan.status());
                return 1;
            }
            InteractionStand stand = InteractionVerifier.chooseStand(plan.stands(), 4.5);
            if (stand == null) {
                System.err.println("GEO_ENTITY_PROBE_FAILED no stand within reach");
                return 1;
            }
            Verification verification = plan.verification();
            System.out.println("GEO_ENTITY_PROBE_STAND feet=" + stand.feetPosition().x() + ","
                    + stand.feetPosition().y() + "," + stand.feetPosition().z()
                    + " yaw=" + stand.yawDegrees() + " pitch=" + stand.pitchDegrees()
                    + " eye=" + stand.eyeDistance()
                    + " verify=" + verification.verifyMethod() + " expected=" + verification.expectedState());

            GeoPathNavigationSession session = new GeoPathNavigationSession(source,
                    new GoalSpec.WorldPosition(stand.feetPosition()), minX, minY, minZ, maxX, maxY, maxZ, 512);
            boolean inputHeld = false;
            boolean arrived = false;
            while (System.currentTimeMillis() < deadline) {
                JsonObject message = readNextState(client, source);
                if (message == null) throw new java.io.IOException("bridge closed while navigating");
                PlayerState state = PlayerState.from(message);
                if (!state.controllable()) {
                    client.send(BridgeClient.releaseInput());
                    inputHeld = false;
                    System.err.println("GEO_ENTITY_PROBE_FAILED screen open during navigation: " + state.tick());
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
                    System.out.println("GEO_ENTITY_PROBE_NAV_FAILED " + step.detail());
                    break;
                }
            }
            if (inputHeld) client.send(BridgeClient.releaseInput());
            if (!arrived) {
                System.out.println("GEO_ENTITY_PROBE_NAV_TIMEOUT sessionPhase=" + session.phase()
                        + " detail=" + session.detail());
                System.err.println("GEO_ENTITY_PROBE_FAILED navigation to stand failed");
                return 1;
            }
            System.out.println("GEO_ENTITY_PROBE_ARRIVED");

            client.send(BridgeClient.setLook(stand.yawDegrees(), stand.pitchDegrees()));
            if (!waitLook(client, stand.yawDegrees(), stand.pitchDegrees(), 2.0f, deadline)) {
                System.err.println("GEO_ENTITY_PROBE_FAILED look did not settle");
                return 1;
            }
            System.out.println("GEO_ENTITY_PROBE_LOOK_OK");

            JsonObject attack = BridgeClient.message("action_attack");
            attack.addProperty("entityId", huskId);
            client.send(attack);

            boolean dead = false;
            long verifyLimit = Math.min(deadline, System.currentTimeMillis() + 8000L);
            int round = 0;
            while (System.currentTimeMillis() < verifyLimit) {
                JsonObject snapshot = requestEntities(client, source, "verify" + (round++), 16, deadline);
                if (snapshot == null) continue;
                long id = findType(snapshot, "minecraft:sheep");
                boolean alive = id >= 0 && isAlive(snapshot, id);
                if (!alive) {
                    dead = true;
                    break;
                }
                Thread.sleep(250L);
            }
            boolean verified = InteractionVerifier.entityInteracted(verification, dead ? "dead" : "alive");
            System.out.println("GEO_ENTITY_PROBE_VERIFY entityId=" + huskId + " dead=" + dead
                    + " expected=" + verification.expectedState() + " verified=" + verified);
            if (!verified) {
                System.err.println("GEO_ENTITY_PROBE_FAILED entity still alive");
                return 1;
            }
            System.out.println("GEO_ENTITY_PROBE_OK");
            return 0;
        }
    }

    private static String types(JsonObject snapshot) {
        StringBuilder out = new StringBuilder("[");
        for (JsonElement element : snapshot.getAsJsonArray("entities")) {
            JsonObject entity = element.getAsJsonObject();
            if (out.length() > 1) out.append(",");
            out.append(entity.get("type").getAsString());
        }
        return out.append("]").toString();
    }

    private static long findType(JsonObject snapshot, String type) {
        JsonArray array = snapshot.getAsJsonArray("entities");
        for (JsonElement element : array) {
            JsonObject entity = element.getAsJsonObject();
            if (type.equals(entity.get("type").getAsString())) {
                return entity.get("entityId").getAsLong();
            }
        }
        return -1;
    }

    private static boolean isAlive(JsonObject snapshot, long entityId) {
        JsonArray array = snapshot.getAsJsonArray("entities");
        for (JsonElement element : array) {
            JsonObject entity = element.getAsJsonObject();
            if (entity.get("entityId").getAsLong() == entityId) {
                return !entity.has("alive") || entity.get("alive").getAsBoolean();
            }
        }
        return false;
    }

    private static JsonObject requestEntities(BridgeClient client, BridgeWorldStateSource source, String id,
                                              int radius, long deadline) throws Exception {
        JsonObject request = BridgeClient.message("request_entities");
        request.addProperty("requestId", id);
        request.addProperty("radius", radius);
        client.send(request);
        long limit = Math.min(deadline, System.currentTimeMillis() + 5000L);
        while (System.currentTimeMillis() < limit) {
            JsonObject message = client.read();
            if (message == null) throw new java.io.IOException("bridge closed while waiting for entities");
            source.apply(message);
            if ("entities_snapshot".equals(message.get("type").getAsString())
                    && id.equals(message.get("requestId").getAsString())) {
                return message;
            }
        }
        return null;
    }

    private static JsonObject readNextState(BridgeClient client, BridgeWorldStateSource source) throws Exception {
        while (true) {
            JsonObject message = client.read();
            if (message == null) return null;
            source.apply(message);
            if ("player_state".equals(message.get("type").getAsString())) return message;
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
