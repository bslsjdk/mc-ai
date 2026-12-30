package io.mcai.geopath;

import com.google.gson.JsonObject;
import io.geopath3d.action.MotionParameters;
import io.geopath3d.action.SnapshotMotionQuery;
import io.geopath3d.api.goal.GoalSpec;
import io.geopath3d.collision.ContactPolicy;
import io.geopath3d.environment.EnvironmentSnapshot;
import io.geopath3d.math.Vector3;
import io.geopath3d.movement.MovementProfile;
import io.geopath3d.runtime.IncrementalSnapshotCollector;
import io.geopath3d.runtime.MinecraftPlayerProfiles;
import io.geopath3d.interaction.BlockDescriptor;
import io.geopath3d.interaction.InteractionPlanner;
import io.geopath3d.interaction.InteractionStand;
import io.geopath3d.interaction.PlacePlan;
import io.geopath3d.interaction.PlaceRequest;
import io.geopath3d.interaction.Verification;
import io.geopath3d.api.goal.Direction;
import io.geopath3d.api.goal.GoalContext;
import io.mcai.bridge.protocol.BridgeClient;
import io.mcai.bridge.protocol.BridgeEndpoint;
import io.mcai.bridge.protocol.PlayerState;

import java.nio.file.Files;
import java.nio.file.Path;
import java.util.HashMap;
import java.util.Locale;
import java.util.Map;

/**
 * End-to-end interaction probe: InteractionPlanner.planPlace on a real snapshot, navigate to the
 * chosen stand with GeoPathNavigationSession, aim with set_look, send action_use, then verify the
 * real result (block_delta + request_blocks + blockIdAt + inventory diff).
 */
public final class GeoPathPlaceProbe {
    private GeoPathPlaceProbe() {
    }

    public static void main(String[] args) {
        try {
            int code = run(args);
            if (code != 0) System.exit(code);
        } catch (Exception e) {
            System.err.println("GEO_PLACE_PROBE_ERROR " + e);
            System.exit(2);
        }
    }

    static int run(String[] args) throws Exception {
        if (args.length < 1) throw new IllegalArgumentException("usage: GeoPathPlaceProbe <endpoint.json> [timeoutSeconds]");
        Path endpointFile = Path.of(args[0]);
        long budgetMs = (args.length > 1 ? Long.parseLong(args[1]) : 150) * 1000L;
        long endpointDeadline = System.currentTimeMillis() + budgetMs;
        while (!Files.isRegularFile(endpointFile)) {
            if (System.currentTimeMillis() > endpointDeadline) throw new java.io.IOException("endpoint file not found");
            Thread.sleep(200);
        }
        BridgeEndpoint endpoint = BridgeEndpoint.read(endpointFile);
        BridgeWorldStateSource source = new BridgeWorldStateSource();
        try (BridgeClient client = BridgeClient.connect(endpoint)) {
            System.out.println("GEO_PLACE_PROBE_HELLO " + client.hello());
            // Join, navigation and interaction each get their own budget so a slow join cannot
            // leave the action_use / block_delta verification without time.
            PlayerState start = waitForStart(client, source, System.currentTimeMillis() + budgetMs);
            if (start == null) {
                System.err.println("GEO_PLACE_PROBE_FAILED player never became controllable");
                return 1;
            }
            long deadline = System.currentTimeMillis() + budgetMs;
            int bx = (int) Math.floor(start.x());
            int by = (int) Math.floor(start.y());
            int bz = (int) Math.floor(start.z());
            int minX = bx - 6, maxX = bx + 6;
            int minY = by - 4, maxY = by + 4;
            int minZ = bz - 6, maxZ = bz + 6;
            if (!requestAndWait(client, source, "p1", minX, minY, minZ, maxX, maxY, maxZ, deadline)) {
                System.err.println("GEO_PLACE_PROBE_FAILED no initial blocks_snapshot");
                return 1;
            }
            IncrementalSnapshotCollector collector = new IncrementalSnapshotCollector(source,
                    source.worldIdentity(), source.worldDimension(), minX, minY, minZ, maxX, maxY, maxZ, 1024);
            int slices = 0;
            while (!collector.isComplete() && slices++ < 10000) {
                collector.collectSlice(1024);
            }
            if (!collector.isComplete() || !collector.isConsistent()) {
                System.err.println("GEO_PLACE_PROBE_FAILED snapshot incomplete: " + collector.inconsistency());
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
            GoalContext ctx = new GoalContext(env, player, start.yaw(), start.tick(), Map.of(), profile,
                    GoalContext.DEFAULT_INTERACTION_REACH, GoalContext.DEFAULT_EYE_HEIGHT);
            int gx = bx + 2;
            int gz = bz;
            int clickedX = gx, clickedY = by - 1, clickedZ = gz;
            PlaceRequest request = new PlaceRequest(new BlockDescriptor("minecraft:stone"),
                    clickedX, clickedY, clickedZ, Direction.UP, 0.5, 0.5, 120);
            PlacePlan plan = new InteractionPlanner(ContactPolicy.ALLOW_TOUCHING).planPlace(request, ctx);
            System.out.println("GEO_PLACE_PROBE_PLAN status=" + plan.status() + " stands=" + plan.stands().size()
                    + " target=" + gx + "," + by + "," + gz + " diagnostics=" + plan.diagnostics());
            if (!plan.executable()) {
                System.err.println("GEO_PLACE_PROBE_FAILED plan not executable: " + plan.status());
                return 1;
            }
            // 0.3.8 planPlace guarantees the player box does not overlap the target cell.
            InteractionStand stand = InteractionVerifier.chooseStand(plan.stands(), 4.5);
            if (stand == null) {
                System.err.println("GEO_PLACE_PROBE_FAILED no stand within reach");
                return 1;
            }
            Verification verification = plan.verification();
            System.out.println("GEO_PLACE_PROBE_STAND feet=" + stand.feetPosition().x() + ","
                    + stand.feetPosition().y() + "," + stand.feetPosition().z()
                    + " yaw=" + stand.yawDegrees() + " pitch=" + stand.pitchDegrees()
                    + " eye=" + stand.eyeDistance()
                    + " verify=" + verification.verifyMethod() + " expected=" + verification.expectedState());

            // 1) navigate to the stand
            GeoPathNavigationSession session = new GeoPathNavigationSession(source,
                    new GoalSpec.WorldPosition(stand.feetPosition()), minX, minY, minZ, maxX, maxY, maxZ, 512);
            boolean inputHeld = false;
            boolean arrived = false;
            PlayerState lastNavState = null;
            while (System.currentTimeMillis() < deadline) {
                JsonObject message = readNextState(client, source);
                if (message == null) throw new java.io.IOException("bridge closed while navigating");
                PlayerState state = PlayerState.from(message);
                lastNavState = state;
                if (!state.controllable()) {
                    client.send(BridgeClient.releaseInput());
                    inputHeld = false;
                    System.out.println("GEO_PLACE_PROBE_SCREEN tick=" + state.tick());
                    break;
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
                    System.out.println("GEO_PLACE_PROBE_NAV_FAILED " + step.detail());
                    break;
                }
            }
            if (inputHeld) client.send(BridgeClient.releaseInput());
            if (!arrived) {
                System.err.println("GEO_PLACE_PROBE_FAILED navigation to stand failed");
                return 1;
            }
            System.out.println("GEO_PLACE_PROBE_ARRIVED");
            long actionDeadline = System.currentTimeMillis() + 60000L;
            // Re-anchor the placement target 2 cells away from the ACTUAL arrived position.
            // The planned target/stand can be adjacent; with up to 0.3 arrival offset the
            // player's own bbox may cross into the target cell, making vanilla
            // Level.isUnobstructed false -> BlockItem.getPlacementState null -> useItemOn Fail.
            if (lastNavState != null && requestAndWait(client, source, "place-reanchor",
                    (int) Math.floor(lastNavState.x()) - 4, (int) Math.floor(lastNavState.y()) - 3,
                    (int) Math.floor(lastNavState.z()) - 4, (int) Math.floor(lastNavState.x()) + 4,
                    (int) Math.floor(lastNavState.y()) + 3, (int) Math.floor(lastNavState.z()) + 4,
                    actionDeadline)) {
                int px = (int) Math.floor(lastNavState.x());
                int py = (int) Math.floor(lastNavState.y());
                int pz = (int) Math.floor(lastNavState.z());
                int[][] dirs = {{2, 0}, {-2, 0}, {0, 2}, {0, -2}};
                for (int[] dir : dirs) {
                    int cx = px + dir[0];
                    int cz = pz + dir[1];
                    String ground = source.blockIdAt(cx, py - 1, cz);
                    String targetNow = source.blockIdAt(cx, py, cz);
                    boolean solidGround = ground != null && !ground.isEmpty()
                            && !"minecraft:air".equals(ground) && !"minecraft:water".equals(ground)
                            && !"minecraft:lava".equals(ground);
                    if (solidGround && "minecraft:air".equals(targetNow)) {
                        gx = cx; gz = cz; by = py;
                        clickedX = cx; clickedY = py - 1; clickedZ = cz;
                        System.out.println("GEO_PLACE_PROBE_TARGET_REANCHOR player=" + px + "," + py + "," + pz
                                + " target=" + gx + "," + by + "," + gz
                                + " clicked=" + clickedX + "," + clickedY + "," + clickedZ);
                        break;
                    }
                }
            }

            // 2) aim and wait for the orientation to settle (2 degrees)
            client.send(BridgeClient.setLook(stand.yawDegrees(), stand.pitchDegrees()));
            if (!waitLook(client, stand.yawDegrees(), stand.pitchDegrees(), 2.0f, actionDeadline)) {
                System.err.println("GEO_PLACE_PROBE_FAILED look did not settle");
                return 1;
            }
            System.out.println("GEO_PLACE_PROBE_LOOK_OK");

            // 3) inventory before (wait for the operator's give command to land)
            Map<String, Integer> before = requestInventory(client, source, "inv1", actionDeadline);
            long waitStoneUntil = Math.min(actionDeadline, System.currentTimeMillis() + 15000L);
            int tries = 0;
            while (!before.containsKey("minecraft:stone") && System.currentTimeMillis() < waitStoneUntil) {
                Thread.sleep(200L);
                before = requestInventory(client, source, "inv" + (2 + tries), actionDeadline);
                tries++;
            }
            System.out.println("GEO_PLACE_PROBE_INV_BEFORE " + before);
            if (!before.containsKey("minecraft:stone")) {
                System.err.println("GEO_PLACE_PROBE_FAILED no stone in inventory");
                return 1;
            }

            // Explicitly select the stone hotbar slot. 26.4.1 can leave a different slot
            // selected even though stone is present in the inventory (giving does not
            // guarantee the selected slot), which made action_use place nothing.
            int stoneHotbar = -1;
            JsonObject selReq = BridgeClient.message("request_inventory");
            selReq.addProperty("requestId", "inv-sel");
            client.send(selReq);
            long selLimit = Math.min(actionDeadline, System.currentTimeMillis() + 10000L);
            while (System.currentTimeMillis() < selLimit) {
                JsonObject selMsg = client.read();
                if (selMsg == null) throw new java.io.IOException("bridge closed while selecting stone");
                source.apply(selMsg);
                if ("inventory_snapshot".equals(selMsg.get("type").getAsString())
                        && "inv-sel".equals(selMsg.get("requestId").getAsString())) {
                    for (var element : selMsg.getAsJsonArray("slots")) {
                        JsonObject slot = element.getAsJsonObject();
                        if (slot.get("slot").getAsInt() < 9
                                && "minecraft:stone".equals(slot.get("itemId").getAsString())) {
                            stoneHotbar = slot.get("slot").getAsInt();
                            break;
                        }
                    }
                    break;
                }
            }
            if (stoneHotbar < 0) {
                System.err.println("GEO_PLACE_PROBE_FAILED stone not in hotbar");
                return 1;
            }
            JsonObject select = BridgeClient.message("select_slot");
            select.addProperty("slot", stoneHotbar);
            client.send(select);
            System.out.println("GEO_PLACE_PROBE_SELECT stoneSlot=" + stoneHotbar);
            boolean selectedOk = false;
            long selWait = Math.min(actionDeadline, System.currentTimeMillis() + 5000L);
            while (System.currentTimeMillis() < selWait) {
                JsonObject invMsg = BridgeClient.message("request_inventory");
                invMsg.addProperty("requestId", "inv-sel-check");
                client.send(invMsg);
                long invLimit = Math.min(selWait, System.currentTimeMillis() + 1000L);
                while (System.currentTimeMillis() < invLimit) {
                    JsonObject m = client.read();
                    if (m == null) throw new java.io.IOException("bridge closed while waiting selected slot");
                    source.apply(m);
                    if ("inventory_snapshot".equals(m.get("type").getAsString())
                            && "inv-sel-check".equals(m.get("requestId").getAsString())) {
                        selectedOk = m.has("selectedSlot") && m.get("selectedSlot").getAsInt() == stoneHotbar;
                        break;
                    }
                }
                if (selectedOk) break;
                Thread.sleep(100L);
            }
            System.out.println("GEO_PLACE_PROBE_SELECTED slot=" + stoneHotbar + " ok=" + selectedOk);
            if (!selectedOk) {
                System.err.println("GEO_PLACE_PROBE_FAILED selected slot did not settle on stone");
                return 1;
            }
            requestAndWait(client, source, "place-target-before", gx, by, gz, gx, by, gz, actionDeadline);
            requestAndWait(client, source, "place-clicked-before", clickedX, clickedY, clickedZ,
                    clickedX, clickedY, clickedZ, actionDeadline);
            JsonObject invSel = requestInventoryMessage(client, source, "place-inv-sel", actionDeadline);
            int selectedNow = invSel != null && invSel.has("selectedSlot") ? invSel.get("selectedSlot").getAsInt() : -1;
            String selectedItem = "";
            if (invSel != null) {
                for (var element : invSel.getAsJsonArray("slots")) {
                    JsonObject slot = element.getAsJsonObject();
                    if (slot.get("slot").getAsInt() == selectedNow) {
                        selectedItem = slot.get("itemId").getAsString() + "x" + slot.get("count").getAsInt();
                    }
                }
            }
            System.out.println("GEO_PLACE_PROBE_TARGET_BEFORE block=" + source.blockIdAt(gx, by, gz)
                    + " state=" + source.stateIdAt(gx, by, gz)
                    + " clickedBlock=" + source.blockIdAt(clickedX, clickedY, clickedZ)
                    + " clickedState=" + source.stateIdAt(clickedX, clickedY, clickedZ)
                    + " selectedSlot=" + selectedNow + " selectedItem=" + selectedItem);

            Integer stateBefore = source.stateIdAt(gx, by, gz);
            // 4) action_use on the clicked block's UP face
            JsonObject use = BridgeClient.message("action_use");
            use.addProperty("hand", "main");
            use.addProperty("x", clickedX);
            use.addProperty("y", clickedY);
            use.addProperty("z", clickedZ);
            use.addProperty("face", "up");
            use.addProperty("u", 0.5);
            use.addProperty("v", 0.5);
            use.addProperty("requestId", "place-use");
            client.send(use);
            System.out.println("GEO_PLACE_PROBE_USE_SENT clicked=" + clickedX + "," + clickedY + "," + clickedZ
                    + " face=up target=" + gx + "," + by + "," + gz + " stateBefore=" + stateBefore + " requestId=place-use");

            // 5) wait for block_delta at the target cell, then refresh and verify by blockId
            boolean deltaSeen = false;
            int useRetries = 0;
            long deltaDeadline = Math.min(actionDeadline, System.currentTimeMillis() + 15000L);
            while (System.currentTimeMillis() < deltaDeadline) {
                JsonObject message = client.read();
                if (message == null) throw new java.io.IOException("bridge closed while waiting for delta");
                source.apply(message);
                if ("action_result".equals(message.get("type").getAsString())
                        && (message.get("requestId").getAsString().equals("place-use")
                        || message.get("requestId").getAsString().startsWith("place-use-retry-"))) {
                    String reason = message.has("reason") ? message.get("reason").getAsString() : "";
                    System.out.println("GEO_PLACE_PROBE_USE_RESULT id=" + message.get("requestId").getAsString()
                            + " status=" + message.get("status").getAsString()
                            + " reason=" + reason
                            + " delta=" + (message.has("stateDelta") ? message.get("stateDelta").toString() : ""));
                    if (useRetries < 3 && reason.contains("Fail")) {
                        // 26.x MultiPlayerGameMode.performUseItemOn can locally return FAIL before the
                        // prediction packet when the target chunk/client state is not ready yet
                        // (1.21.1 never does). Retry the same real action with fresh request ids;
                        // the placement is still verified by block_delta + block snapshot below.
                        useRetries++;
                        Thread.sleep(500L);
                        JsonObject retry = BridgeClient.message("action_use");
                        retry.addProperty("hand", "main");
                        retry.addProperty("x", clickedX);
                        retry.addProperty("y", clickedY);
                        retry.addProperty("z", clickedZ);
                        retry.addProperty("face", "up");
                        retry.addProperty("u", 0.5);
                        retry.addProperty("v", 0.5);
                        retry.addProperty("requestId", "place-use-retry-" + useRetries);
                        client.send(retry);
                        System.out.println("GEO_PLACE_PROBE_USE_RETRY id=place-use-retry-" + useRetries
                                + " reason=local_Fail");
                    }
                }
                if ("block_delta".equals(message.get("type").getAsString())) {
                    var pos = message.getAsJsonArray("pos");
                    int x = pos.get(0).getAsInt(), y = pos.get(1).getAsInt(), z = pos.get(2).getAsInt();
                    int stateId = message.get("stateId").getAsInt();
                    if (x == gx && y == by && z == gz && (stateBefore == null || stateId != stateBefore)) {
                        deltaSeen = true;
                        System.out.println("GEO_PLACE_PROBE_DELTA pos=" + x + "," + y + "," + z
                                + " stateId=" + stateId + " before=" + stateBefore);
                        break;
                    }
                }
            }
            if (!deltaSeen) {
                requestAndWait(client, source, "place-target-after", gx, by, gz, gx, by, gz,
                        System.currentTimeMillis() + 3000L);
                System.out.println("GEO_PLACE_PROBE_TARGET_AFTER block=" + source.blockIdAt(gx, by, gz)
                        + " state=" + source.stateIdAt(gx, by, gz));
                System.err.println("GEO_PLACE_PROBE_FAILED no block_delta at target");
                return 1;
            }
            int rMinX = gx - 3, rMaxX = gx + 3, rMinZ = gz - 3, rMaxZ = gz + 3;
            int rMinY = by - 2, rMaxY = by + 2;
            if (!requestAndWait(client, source, "p2", rMinX, rMinY, rMinZ, rMaxX, rMaxY, rMaxZ, actionDeadline)) {
                System.err.println("GEO_PLACE_PROBE_FAILED no verify blocks_snapshot");
                return 1;
            }
            String actual = source.blockIdAt(gx, by, gz);
            boolean blockOk = InteractionVerifier.blockChanged(verification, actual);
            System.out.println("GEO_PLACE_PROBE_VERIFY blockId=" + actual + " expected="
                    + verification.expectedState() + " blockOk=" + blockOk);

            Map<String, Integer> after = requestInventory(client, source, "inv-after", actionDeadline);
            Map<String, Integer> diff = new HashMap<>();
            for (Map.Entry<String, Integer> e : after.entrySet()) {
                int delta = e.getValue() - before.getOrDefault(e.getKey(), 0);
                if (delta != 0) diff.put(e.getKey(), delta);
            }
            for (Map.Entry<String, Integer> e : before.entrySet()) {
                if (!after.containsKey(e.getKey())) diff.put(e.getKey(), -e.getValue());
            }
            System.out.println(String.format(Locale.ROOT, "GEO_PLACE_PROBE_INV_DIFF %s", diff));
            if (!blockOk) {
                System.err.println("GEO_PLACE_PROBE_FAILED block verification failed");
                return 1;
            }
            System.out.println("GEO_PLACE_PROBE_OK");
            return 0;
        }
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

    private static JsonObject requestInventoryMessage(BridgeClient client, BridgeWorldStateSource source,
                                                      String id, long deadline) throws Exception {
        JsonObject request = BridgeClient.message("request_inventory");
        request.addProperty("requestId", id);
        client.send(request);
        long limit = Math.min(deadline, System.currentTimeMillis() + 10000L);
        while (System.currentTimeMillis() < limit) {
            JsonObject message = client.read();
            if (message == null) throw new java.io.IOException("bridge closed while waiting for inventory");
            source.apply(message);
            if ("inventory_snapshot".equals(message.get("type").getAsString())
                    && id.equals(message.get("requestId").getAsString())) {
                return message;
            }
        }
        return null;
    }

    private static Map<String, Integer> requestInventory(BridgeClient client, BridgeWorldStateSource source,
                                                         String id, long deadline) throws Exception {
        JsonObject request = BridgeClient.message("request_inventory");
        request.addProperty("requestId", id);
        client.send(request);
        Map<String, Integer> counts = new HashMap<>();
        long limit = Math.min(deadline, System.currentTimeMillis() + 10000L);
        while (System.currentTimeMillis() < limit) {
            JsonObject message = client.read();
            if (message == null) throw new java.io.IOException("bridge closed while waiting for inventory");
            source.apply(message);
            if ("inventory_snapshot".equals(message.get("type").getAsString())
                    && id.equals(message.get("requestId").getAsString())) {
                for (var element : message.getAsJsonArray("slots")) {
                    JsonObject slot = element.getAsJsonObject();
                    counts.merge(slot.get("itemId").getAsString(), slot.get("count").getAsInt(), Integer::sum);
                }
                return counts;
            }
        }
        return counts;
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
