package io.mcai.geopath;

import com.google.gson.JsonObject;
import io.geopath3d.api.goal.GoalSpec;
import io.geopath3d.math.Vector3;
import io.geopath3d.runtime.NavigationExecutionController;
import io.geopath3d.runtime.RegionVersion;
import io.geopath3d.runtime.WorldStateSource;
import io.mcai.bridge.protocol.BridgeClient;
import io.mcai.bridge.protocol.BridgeEndpoint;
import io.mcai.bridge.protocol.PlayerState;

import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;

/**
 * Real-client probe for the full stage 5 chain: bridge messages -> BridgeWorldStateSource ->
 * IncrementalSnapshotCollector -> GoalResolver -> PlanOutput -> NavigationExecutionController,
 * with the controller's input written back to the client through the bridge.
 */
public final class GeoPathNavProbe {
    private GeoPathNavProbe() {
    }

    public static void main(String[] args) {
        try {
            int code = run(args);
            if (code != 0) {
                System.exit(code);
            }
        } catch (Exception e) {
            System.err.println("GEO_NAV_PROBE_ERROR " + e);
            System.exit(2);
        }
    }

    static int run(String[] args) throws Exception {
        if (args.length < 1) {
            throw new IllegalArgumentException("usage: GeoPathNavProbe <endpoint.json> [timeoutSeconds]");
        }
        Path endpointFile = Path.of(args[0]);
        long deadline = System.currentTimeMillis() + (args.length > 1 ? Long.parseLong(args[1]) : 180) * 1000L;
        Path readyFile = args.length > 2 && !args[2].isBlank() ? Path.of(args[2]) : null;
        boolean takeoverMode = args.length > 3 && "--takeover".equals(args[3]);
        while (!Files.isRegularFile(endpointFile)) {
            if (System.currentTimeMillis() > deadline) {
                throw new java.io.IOException("endpoint file not found: " + endpointFile);
            }
            Thread.sleep(200);
        }
        BridgeEndpoint endpoint = BridgeEndpoint.read(endpointFile);
        BridgeWorldStateSource source = new BridgeWorldStateSource();
        try (BridgeClient client = BridgeClient.connect(endpoint)) {
            System.out.println("GEO_NAV_PROBE_HELLO " + client.hello());
            PlayerState start = waitForStart(client, source, deadline);
            if (start == null) {
                System.err.println("GEO_NAV_PROBE_FAILED player never became controllable");
                return 1;
            }
            int bx = (int) Math.floor(start.x());
            int by = (int) Math.floor(start.y());
            int bz = (int) Math.floor(start.z());
            int minX = bx - 8, maxX = bx + 14;
            int minY = by - 4, maxY = by + 6;
            int minZ = bz - 8, maxZ = bz + 8;
            JsonObject request = BridgeClient.message("request_blocks");
            request.addProperty("requestId", "nav1");
            request.addProperty("minX", minX);
            request.addProperty("minY", minY);
            request.addProperty("minZ", minZ);
            request.addProperty("maxX", maxX);
            request.addProperty("maxY", maxY);
            request.addProperty("maxZ", maxZ);
            client.send(request);
            boolean gotSnapshot = false;
            long blockDeadline = System.currentTimeMillis() + 30000L;
            long nextResend = System.currentTimeMillis() + 3000L;
            while (System.currentTimeMillis() < blockDeadline) {
                if (System.currentTimeMillis() >= nextResend) {
                    client.send(request);
                    nextResend = System.currentTimeMillis() + 3000L;
                }
                JsonObject message = client.read();
                if (message == null) {
                    throw new java.io.IOException("bridge closed while waiting for blocks");
                }
                source.apply(message);
                if ("blocks_snapshot".equals(message.get("type").getAsString())
                        && "nav1".equals(message.get("requestId").getAsString())) {
                    gotSnapshot = true;
                    break;
                }
            }
            if (!gotSnapshot) {
                System.err.println("GEO_NAV_PROBE_FAILED no blocks_snapshot");
                return 1;
            }
            RegionVersion stableVersion = RegionVersion.capture(source, source.worldIdentity(),
                    source.worldDimension(), minX, minZ, maxX, maxZ);
            int stableTicks = 0;
            int waitedTicks = 0;
            while (stableTicks < 20 && waitedTicks < 120 && System.currentTimeMillis() < deadline) {
                JsonObject message = client.read();
                if (message == null) {
                    throw new java.io.IOException("bridge closed while waiting for stable world");
                }
                source.apply(message);
                if ("player_state".equals(message.get("type").getAsString())) {
                    waitedTicks++;
                    RegionVersion current = RegionVersion.capture(source, source.worldIdentity(),
                            source.worldDimension(), minX, minZ, maxX, maxZ);
                    if (current.matches(stableVersion)) {
                        stableTicks++;
                    } else {
                        stableVersion = current;
                        stableTicks = 0;
                    }
                }
            }
            System.out.println("GEO_NAV_PROBE_STABLE ticks=" + stableTicks
                    + " waited=" + waitedTicks + " environmentVersion=" + source.environmentVersion());
            int snapshotSeq = 2;
            String freshId = "nav" + snapshotSeq;
            JsonObject freshRequest = blockRequest(freshId, minX, minY, minZ, maxX, maxY, maxZ);
            client.send(freshRequest);
            long freshDeadline = System.currentTimeMillis() + 15000L;
            long nextFreshResend = System.currentTimeMillis() + 3000L;
            boolean gotFresh = false;
            while (System.currentTimeMillis() < freshDeadline) {
                if (System.currentTimeMillis() >= nextFreshResend) {
                    client.send(freshRequest);
                    nextFreshResend = System.currentTimeMillis() + 3000L;
                }
                JsonObject message = client.read();
                if (message == null) {
                    throw new java.io.IOException("bridge closed while refreshing blocks");
                }
                source.apply(message);
                if ("blocks_snapshot".equals(message.get("type").getAsString())
                        && freshId.equals(message.get("requestId").getAsString())) {
                    gotFresh = true;
                    break;
                }
            }
            if (!gotFresh) {
                System.err.println("GEO_NAV_PROBE_FAILED no fresh blocks_snapshot");
                return 1;
            }
            System.out.println("GEO_NAV_PROBE_FRESH " + freshId + " environmentVersion="
                    + source.environmentVersion());
            JsonObject inventoryRequest = BridgeClient.message("request_inventory");
            inventoryRequest.addProperty("requestId", "nav-inv");
            client.send(inventoryRequest);
            JsonObject containerRequest = BridgeClient.message("request_container");
            containerRequest.addProperty("requestId", "nav-cont");
            client.send(containerRequest);
            List<double[]> candidates = new ArrayList<>();
            // Prefer a deterministic eastward goal so block-change scenarios can target fixed cells.
            int eastX = bx + 9, eastZ = bz;
            if (source.chunkState(eastX, eastZ) == WorldStateSource.ChunkState.LOADED
                    && source.collisionShapeAt(eastX, by - 1, eastZ) != null
                    && source.collisionShapeAt(eastX, by, eastZ) == null
                    && source.collisionShapeAt(eastX, by + 1, eastZ) == null) {
                candidates.add(new double[]{eastX + 0.5, by, eastZ + 0.5});
            }
            for (int distance = 2; distance <= 6; distance++) {
                for (int dx = -distance; dx <= distance; dx++) {
                    for (int dz = -distance; dz <= distance; dz++) {
                        if (Math.max(Math.abs(dx), Math.abs(dz)) != distance) continue;
                        for (int dy : new int[]{0, 1, -1, 2, -2}) {
                            int gx = bx + dx;
                            int gy = by + dy;
                            int gz = bz + dz;
                            if (source.chunkState(gx, gz) != WorldStateSource.ChunkState.LOADED) continue;
                            if (source.collisionShapeAt(gx, gy - 1, gz) == null) continue;
                            if (source.collisionShapeAt(gx, gy, gz) != null) continue;
                            if (source.collisionShapeAt(gx, gy + 1, gz) != null) continue;
                            candidates.add(new double[]{gx + 0.5, gy, gz + 0.5});
                        }
                    }
                }
            }
            if (candidates.isEmpty()) {
                System.err.println("GEO_NAV_PROBE_FAILED no standable goal candidate in region");
                return 1;
            }
            int candidate = 0;
            double[] goal = candidates.get(0);
            double goalX = goal[0];
            double goalY = goal[1];
            double goalZ = goal[2];
            GeoPathNavigationSession session = new GeoPathNavigationSession(source,
                    new GoalSpec.WorldPosition(new Vector3(goalX, goalY, goalZ)),
                    minX, minY, minZ, maxX, maxY, maxZ, 512);
            System.out.println(String.format(Locale.ROOT,
                    "GEO_NAV_PROBE_START x=%.3f y=%.3f z=%.3f goal=%.3f,%.3f,%.3f region=%d,%d,%d..%d,%d,%d",
                    start.x(), start.y(), start.z(), goalX, goalY, goalZ, minX, minY, minZ, maxX, maxY, maxZ));
            System.out.flush();
            boolean inputHeld = false;
            PlayerState last = start;
            int ticks = 0;
            int replans = 0;
            int nextSnapshotSeq = snapshotSeq + 1;
            String pendingSnapshotId = null;
            long nextPendingResend = 0L;
            long lastStateTick = -1L;
            String lastRecoveryState = "";
            boolean holdingForDelta = false;
            boolean holdDone = readyFile == null;
            boolean success = false;
            boolean takeoverVerified = false;
            boolean takeoverSent = false;
            while (System.currentTimeMillis() < deadline) {
                JsonObject message = client.read();
                if (message == null) {
                    throw new java.io.IOException("bridge closed while navigating");
                }
                source.apply(message);
                if ("block_delta".equals(message.get("type").getAsString())) {
                    var pos = message.getAsJsonArray("pos");
                    System.out.println("GEO_NAV_PROBE_DELTA pos=" + pos.get(0).getAsInt() + ","
                            + pos.get(1).getAsInt() + "," + pos.get(2).getAsInt()
                            + " stateId=" + message.get("stateId").getAsInt()
                            + " env=" + (message.has("environmentVersion")
                                    ? message.get("environmentVersion").getAsLong() : -1));
                    System.out.flush();
                    if (holdingForDelta) {
                        holdingForDelta = false;
                        holdDone = true;
                        System.out.println("GEO_NAV_PROBE_DELTA_SEEN");
                        System.out.flush();
                    }
                }
                JsonObject extra;
                while ((extra = client.poll()) != null) {
                    source.apply(extra);
                    String extraType = extra.get("type").getAsString();
                    if (pendingSnapshotId != null && "blocks_snapshot".equals(extraType)
                            && pendingSnapshotId.equals(extra.get("requestId").getAsString())) {
                        System.out.println("GEO_NAV_PROBE_SNAPSHOT_REFRESHED " + pendingSnapshotId);
                        pendingSnapshotId = null;
                        session.reset(new GoalSpec.WorldPosition(new Vector3(goalX, goalY, goalZ)));
                    }
                    if ("block_delta".equals(extraType)) {
                        var pos = extra.getAsJsonArray("pos");
                        System.out.println("GEO_NAV_PROBE_DELTA pos=" + pos.get(0).getAsInt() + ","
                                + pos.get(1).getAsInt() + "," + pos.get(2).getAsInt()
                                + " stateId=" + extra.get("stateId").getAsInt()
                                + " env=" + (extra.has("environmentVersion")
                                        ? extra.get("environmentVersion").getAsLong() : -1));
                        System.out.flush();
                        if (holdingForDelta) {
                            holdingForDelta = false;
                            holdDone = true;
                            System.out.println("GEO_NAV_PROBE_DELTA_SEEN");
                            System.out.flush();
                        }
                    }
                    if ("inventory_snapshot".equals(extraType)) {
                        System.out.println("GEO_NAV_PROBE_INVENTORY selected="
                                + (extra.has("selectedSlot") ? extra.get("selectedSlot").getAsInt() : -1)
                                + " items=" + (extra.has("slots") ? extra.getAsJsonArray("slots").size() : -1));
                        System.out.flush();
                    }
                    if ("container_snapshot".equals(extraType)) {
                        System.out.println("GEO_NAV_PROBE_CONTAINER size="
                                + (extra.has("size") ? extra.get("size").getAsInt() : -1)
                                + " items=" + (extra.has("slots") ? extra.getAsJsonArray("slots").size() : -1));
                        System.out.flush();
                    }
                    if ("player_state".equals(extraType)) {
                        message = extra;
                    }
                }
                String messageType = message.get("type").getAsString();
                if (pendingSnapshotId != null && "blocks_snapshot".equals(messageType)
                        && pendingSnapshotId.equals(message.get("requestId").getAsString())) {
                    System.out.println("GEO_NAV_PROBE_SNAPSHOT_REFRESHED " + pendingSnapshotId);
                    pendingSnapshotId = null;
                    session.reset(new GoalSpec.WorldPosition(new Vector3(goalX, goalY, goalZ)));
                    continue;
                }
                if ("container_snapshot".equals(messageType)) {
                    System.out.println("GEO_NAV_PROBE_CONTAINER size="
                            + (message.has("size") ? message.get("size").getAsInt() : -1)
                            + " items=" + (message.has("slots") ? message.getAsJsonArray("slots").size() : -1));
                    System.out.flush();
                    continue;
                }
                if ("inventory_snapshot".equals(messageType)) {
                    System.out.println("GEO_NAV_PROBE_INVENTORY selected="
                            + (message.has("selectedSlot") ? message.get("selectedSlot").getAsInt() : -1)
                            + " items=" + (message.has("slots") ? message.getAsJsonArray("slots").size() : -1)
                            + " raw=" + message.toString().substring(0, Math.min(200, message.toString().length())));
                    System.out.flush();
                    continue;
                }
                if (!"player_state".equals(messageType)) {
                    continue;
                }
                PlayerState state = PlayerState.from(message);
                last = state;
                ticks++;
                if (!state.controllable()) {
                    client.send(BridgeClient.releaseInput());
                    inputHeld = false;
                    String screen = message.has("screen") ? message.get("screen").getAsString() : "";
                    System.out.println("GEO_NAV_PROBE_SCREEN class=" + screen + " tick=" + state.tick());
                    System.out.flush();
                }
                if (lastStateTick >= 0 && state.tick() - lastStateTick > 1) {
                    // A small backlog during recovery is normal (snapshot collection / planning
                    // polls); only an actual control-lag reset while RUNNING discards the plan.
                    boolean active = session.phase() == GeoPathNavigationSession.Phase.RUNNING
                            && state.tick() - lastStateTick > 2;
                    if (inputHeld) {
                        client.send(BridgeClient.releaseInput());
                        inputHeld = false;
                    }
                    if (active) {
                        session.reset(new GoalSpec.WorldPosition(new Vector3(goalX, goalY, goalZ)));
                    }
                    lastStateTick = state.tick();
                    System.out.println("GEO_NAV_PROBE_GAP tick=" + state.tick() + " reset=" + (active ? 1 : 0));
                    if (active) {
                        continue;
                    }
                }
                lastStateTick = state.tick();
                if (pendingSnapshotId != null) {
                    if (System.currentTimeMillis() >= nextPendingResend) {
                        client.send(blockRequest(pendingSnapshotId, minX, minY, minZ, maxX, maxY, maxZ));
                        nextPendingResend = System.currentTimeMillis() + 3000L;
                    }
                    continue;
                }
                if (holdingForDelta) {
                    // Hold still WITHOUT ticking the controller so the stuck detector does not fire
                    // while the script injects the block change.
                    continue;
                }
                GeoPathNavigationSession.Step step = session.tick(state, state.tick(), !state.controllable());
                if (!holdDone && step.phase() == GeoPathNavigationSession.Phase.RUNNING && !holdingForDelta) {
                    holdingForDelta = true;
                    // Release any input the controller just issued so the player stops during the
                    // hold; otherwise it keeps walking while the controller is not ticked and the
                    // next tick's action-deviation check fails.
                    client.send(BridgeClient.releaseInput());
                    inputHeld = false;
                    Files.writeString(readyFile, "running\n");
                    System.out.println("GEO_NAV_PROBE_HOLD ready=" + readyFile);
                    System.out.flush();
                    continue;
                }
                String gate = session.gateNote();
                if (!gate.isEmpty()) {
                    System.out.println("GEO_NAV_PROBE_GATE " + gate);
                    System.out.flush();
                }
                if (step.phase() == GeoPathNavigationSession.Phase.RECOVERING) {
                    String recoveryState = session.recoveryState();
                    if (!recoveryState.equals(lastRecoveryState)) {
                        lastRecoveryState = recoveryState;
                        System.out.println("GEO_NAV_PROBE_RECOVERY state=" + recoveryState
                                + " detail=" + step.detail());
                        System.out.flush();
                    }
                } else if (!lastRecoveryState.isEmpty()) {
                    System.out.println("GEO_NAV_PROBE_RECOVERED state=" + step.phase());
                    System.out.flush();
                    lastRecoveryState = "";
                }
                if (step.phase() == GeoPathNavigationSession.Phase.RUNNING && !step.releaseInput()) {
                    NavigationInput input = new NavigationInput(step);
                    if (Float.isFinite(input.yaw())) {
                        client.send(BridgeClient.setLook(input.yaw(), 0f));
                    }
                    client.send(BridgeClient.setInput(input.forward(), input.sideways(), input.jump(),
                            input.sneak(), input.sprint()));
                    inputHeld = true;
                } else if (inputHeld || step.phase() == GeoPathNavigationSession.Phase.RECOVERING) {
                    client.send(BridgeClient.releaseInput());
                    inputHeld = false;
                }
                if (ticks % 10 == 0 || step.phase() != GeoPathNavigationSession.Phase.RUNNING) {
                    System.out.println(String.format(Locale.ROOT,
                            "GEO_NAV_PROBE_TICK tick=%d candidate=%d phase=%s x=%.3f y=%.3f z=%.3f detail=%s",
                            ticks, candidate, step.phase(), state.x(), state.y(), state.z(), step.detail()));
                    System.out.flush();
                }
                if (step.phase() == GeoPathNavigationSession.Phase.ARRIVED) {
                    if (inputHeld) {
                        client.send(BridgeClient.releaseInput());
                        inputHeld = false;
                    }
                    if (takeoverMode) {
                        System.out.println("GEO_NAV_TAKEOVER_PROBE_FAILED arrived before manual takeover");
                        System.out.flush();
                        return 1;
                    }
                    System.out.println("GEO_NAV_PROBE_ARRIVED ticks=" + ticks + " moved="
                            + Math.hypot(state.x() - start.x(), state.z() - start.z())
                            + " controller=" + session.controllerState() + " inputHeld=" + inputHeld);
                    System.out.println("GEO_NAV_PROBE_INPUT_RELEASED held=" + inputHeld);
                    System.out.flush();
                    success = true;
                    break;
                }
                if (takeoverMode && !takeoverSent && step.phase() == GeoPathNavigationSession.Phase.RUNNING
                        && ticks >= 15) {
                    JsonObject open = BridgeClient.message("open_inventory");
                    client.send(open);
                    takeoverSent = true;
                    System.out.println("GEO_NAV_PROBE_TAKEOVER_TRIGGER tick=" + ticks
                            + " x=" + state.x() + " y=" + state.y() + " z=" + state.z());
                    System.out.flush();
                }
                if (takeoverMode && step.phase() == GeoPathNavigationSession.Phase.FAILED
                        && step.detail() != null && step.detail().contains("manual takeover")) {
                    if (inputHeld) {
                        client.send(BridgeClient.releaseInput());
                        inputHeld = false;
                    }
                    takeoverVerified = true;
                    System.out.println("GEO_NAV_PROBE_TAKEOVER_DETECTED ticks=" + ticks
                            + " phase=" + step.phase() + " controller=" + session.controllerState()
                            + " inputHeld=" + inputHeld + " detail=" + step.detail());
                    System.out.println("GEO_NAV_PROBE_TAKEOVER_NOT_ARRIVED phase=" + step.phase()
                            + " arrived=" + (step.phase() == GeoPathNavigationSession.Phase.ARRIVED));
                    System.out.flush();
                    break;
                }
                if (step.phase() == GeoPathNavigationSession.Phase.FAILED
                        || step.phase() == GeoPathNavigationSession.Phase.STALE) {
                    double movedSoFar = Math.hypot(state.x() - start.x(), state.z() - start.z());
                    boolean needsFreshSnapshot = step.detail() != null
                            && (step.detail().startsWith("no loaded chunks")
                            || step.detail().startsWith("snapshot inconsistent")
                            || step.detail().startsWith("snapshot version kept moving")
                            || step.detail().startsWith("world identity changed"));
                    if (needsFreshSnapshot) {
                        if (step.detail().contains("not reliable")) {
                            JsonObject resync = BridgeClient.message("resync");
                            resync.addProperty("requestId", "nav-resync");
                            client.send(resync);
                            System.out.println("GEO_NAV_PROBE_RESYNC");
                        }
                        pendingSnapshotId = "nav" + (nextSnapshotSeq++);
                        client.send(blockRequest(pendingSnapshotId, minX, minY, minZ, maxX, maxY, maxZ));
                        nextPendingResend = System.currentTimeMillis() + 3000L;
                        if (inputHeld) {
                            client.send(BridgeClient.releaseInput());
                            inputHeld = false;
                        }
                        System.out.println("GEO_NAV_PROBE_REFRESH " + pendingSnapshotId);
                        continue;
                    }
                    boolean planFailure = step.detail() != null
                            && (step.detail().startsWith("goal resolution") || step.detail().startsWith("plan "));
                    if (movedSoFar < 0.5 && candidate + 1 < candidates.size()) {
                        candidate++;
                        goal = candidates.get(candidate);
                        goalX = goal[0];
                        goalY = goal[1];
                        goalZ = goal[2];
                        session.retry(new GoalSpec.WorldPosition(new Vector3(goalX, goalY, goalZ)));
                        System.out.println(String.format(Locale.ROOT,
                                "GEO_NAV_PROBE_RETRY candidate=%d goal=%.3f,%.3f,%.3f",
                                candidate, goalX, goalY, goalZ));
                        continue;
                    }
                    if ((step.phase() == GeoPathNavigationSession.Phase.STALE
                            || (step.phase() == GeoPathNavigationSession.Phase.FAILED && movedSoFar >= 0.5))
                            && replans < 4) {
                        replans++;
                        session.reset(new GoalSpec.WorldPosition(new Vector3(goalX, goalY, goalZ)));
                        System.out.println("GEO_NAV_PROBE_REPLAN replans=" + replans
                                + " reason=" + step.detail());
                        continue;
                    }
                    break;
                }
            }
            if (inputHeld) {
                client.send(BridgeClient.releaseInput());
                inputHeld = false;
                Thread.sleep(300L);
            }
            boolean inputReleased = !inputHeld;
            if (takeoverMode) {
                NavigationExecutionController.State cs = session.controllerState();
                boolean terminalNotArrived = cs == NavigationExecutionController.State.FAILED
                        || cs == NavigationExecutionController.State.STOPPED;
                if (takeoverVerified && session.phase() == GeoPathNavigationSession.Phase.FAILED
                        && terminalNotArrived && inputReleased) {
                    System.out.println("GEO_NAV_PROBE_RESULT ticks=" + ticks + " phase=FAILED controller=" + cs
                            + " inputReleased=true detail=" + session.detail());
                    System.out.println("GEO_NAV_TAKEOVER_PROBE_OK");
                    return 0;
                }
                System.err.println("GEO_NAV_TAKEOVER_PROBE_FAILED verified=" + takeoverVerified
                        + " phase=" + session.phase() + " controller=" + session.controllerState()
                        + " inputReleased=" + inputReleased + " detail=" + session.detail());
                return 1;
            }
            double moved = Math.hypot(last.x() - start.x(), last.z() - start.z());
            double remaining = Math.hypot(last.x() - goalX, last.z() - goalZ);
            double vertical = Math.abs(last.y() - goalY);
            NavigationArrivalVerifier.Verdict verdict = NavigationArrivalVerifier.verify(
                    session.phase(), session.controllerState(), last, goalX, goalY, goalZ, inputReleased, source);
            System.out.println(String.format(Locale.ROOT,
                    "GEO_NAV_PROBE_RESULT ticks=%d moved=%.3f remaining=%.3f vertical=%.3f phase=%s controller=%s onGround=%s inputReleased=%s detail=%s",
                    ticks, moved, remaining, vertical, session.phase(), session.controllerState(),
                    last.onGround(), inputReleased, session.detail()));
            System.out.println("GEO_NAV_PROBE_ARRIVAL_CHECK accepted=" + verdict.accepted()
                    + " reason=" + verdict.reason());
            System.out.flush();
            if (verdict.accepted()) {
                System.out.println("GEO_NAV_PROBE_OK");
                return 0;
            }
            System.err.println("GEO_NAV_PROBE_FAILED success=" + success + " phase=" + session.phase()
                    + " controller=" + session.controllerState() + " reason=" + verdict.reason()
                    + " detail=" + session.detail());
            return 1;
        }
    }

    private static JsonObject blockRequest(String requestId, int minX, int minY, int minZ,
                                           int maxX, int maxY, int maxZ) {
        JsonObject request = BridgeClient.message("request_blocks");
        request.addProperty("requestId", requestId);
        request.addProperty("minX", minX);
        request.addProperty("minY", minY);
        request.addProperty("minZ", minZ);
        request.addProperty("maxX", maxX);
        request.addProperty("maxY", maxY);
        request.addProperty("maxZ", maxZ);
        return request;
    }

    private record NavigationInput(float yaw, double forward, double sideways, boolean jump, boolean sneak,
                                   boolean sprint) {
        NavigationInput(GeoPathNavigationSession.Step step) {
            this(step.output().yawDegrees(), step.output().forward(), step.output().sideways(), step.output().jump(),
                    step.output().sneak(), step.output().sprint());
        }
    }

    private static PlayerState waitForStart(BridgeClient client, BridgeWorldStateSource source,
                                            long deadline) throws Exception {
        PlayerState start = null;
        int eligible = 0;
        JsonObject lastPlayerMessage = null;
        while (System.currentTimeMillis() < deadline) {
            JsonObject message = client.read();
            if (message == null) {
                throw new java.io.IOException("bridge closed");
            }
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
            System.out.println("GEO_NAV_PROBE_WAIT_TIMEOUT"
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
