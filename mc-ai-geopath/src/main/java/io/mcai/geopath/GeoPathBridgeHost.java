package io.mcai.geopath;

import com.google.gson.JsonObject;
import io.geopath3d.api.BlockPos;
import io.geopath3d.api.goal.GoalSpec;
import io.geopath3d.math.Vector3;
import io.geopath3d.program.ProgramState;
import io.mcai.bridge.protocol.BridgeClient;
import io.mcai.bridge.protocol.PlayerState;

import java.io.IOException;
import java.util.HashMap;
import java.util.Map;

/**
 * GeoPathProgramRunner.Host backed by the bridge connection: Move steps drive a fresh
 * GeoPathNavigationSession (reset semantics: new goal, new collection), Wait/LookAt release the
 * movement input and pump the bridge without advancing the navigation session.
 */
public final class GeoPathBridgeHost implements GeoPathProgramRunner.Host {
    private final BridgeClient client;
    private final BridgeWorldStateSource source;
    private final int minX, minY, minZ, maxX, maxY, maxZ;
    private PlayerState last;
    private long lastTick;
    private boolean lastLookOk;
    private String note = "";

    public GeoPathBridgeHost(BridgeClient client, BridgeWorldStateSource source,
                             int minX, int minY, int minZ, int maxX, int maxY, int maxZ) {
        this.client = client;
        this.source = source;
        this.minX = minX; this.minY = minY; this.minZ = minZ;
        this.maxX = maxX; this.maxY = maxY; this.maxZ = maxZ;
    }

    public String note() {
        return note;
    }

    public PlayerState lastState() {
        return last;
    }

    @Override
    public boolean moveTo(GoalSpec goal) {
        GeoPathNavigationSession session = new GeoPathNavigationSession(source, goal,
                minX, minY, minZ, maxX, maxY, maxZ, 512);
        boolean inputHeld = false;
        try {
            while (true) {
                PlayerState state = nextPlayerState();
                if (state == null) return false;
                if (!state.controllable()) {
                    client.send(BridgeClient.releaseInput());
                    inputHeld = false;
                    note = "screen open while moving";
                    return false;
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
                    if (inputHeld) client.send(BridgeClient.releaseInput());
                    return true;
                }
                if (step.phase() == GeoPathNavigationSession.Phase.FAILED
                        || step.phase() == GeoPathNavigationSession.Phase.STALE) {
                    if (inputHeld) client.send(BridgeClient.releaseInput());
                    note = "move failed: " + step.detail();
                    return false;
                }
            }
        } catch (IOException e) {
            note = "move io error: " + e.getMessage();
            return false;
        }
    }

    @Override
    public void lookAt(float yawDegrees, float pitchDegrees) {
        lastLookOk = false;
        try {
            client.send(BridgeClient.releaseInput());
            client.send(BridgeClient.setLook(yawDegrees, pitchDegrees));
            for (int i = 0; i < 60; i++) {
                PlayerState state = nextPlayerState();
                if (state == null) return;
                float dy = Math.abs(((state.yaw() - yawDegrees) % 360 + 540) % 360 - 180);
                if (dy <= 2.0f && Math.abs(state.pitch() - pitchDegrees) <= 2.0f) {
                    lastLookOk = true;
                    return;
                }
            }
            note = "look did not settle";
        } catch (IOException e) {
            note = "look io error: " + e.getMessage();
        }
    }

    @Override
    public boolean waitTicks(int ticks) {
        try {
            client.send(BridgeClient.releaseInput());
            for (int i = 0; i < ticks; i++) {
                if (nextPlayerState() == null) return false;
            }
            return true;
        } catch (IOException e) {
            note = "wait io error: " + e.getMessage();
            return false;
        }
    }

    @Override
    public ProgramState state() {
        PlayerState s = last;
        if (s == null) {
            return ProgramState.of(Vector3.ZERO, true, 0L);
        }
        Map<BlockPos, String> blocks = new HashMap<>();
        int bx = (int) Math.floor(s.x()), by = (int) Math.floor(s.y()), bz = (int) Math.floor(s.z());
        for (int x = bx - 2; x <= bx + 2; x++) {
            for (int y = by - 1; y <= by + 1; y++) {
                for (int z = bz - 2; z <= bz + 2; z++) {
                    String id = source.blockIdAt(x, y, z);
                    if (id != null) blocks.put(new BlockPos(x, y, z), id);
                }
            }
        }
        return new ProgramState(new Vector3(s.x(), s.y(), s.z()), new Vector3(s.vx(), s.vy(), s.vz()),
                s.onGround(), Math.max(0L, s.tick()), 0, blocks, Map.of(), Map.of());
    }

    /** Next player_state, applying every other bridge message to the source on the way. */
    private PlayerState nextPlayerState() throws IOException {
        while (true) {
            JsonObject message = client.read();
            if (message == null) return null;
            source.apply(message);
            if ("player_state".equals(message.get("type").getAsString())) {
                last = PlayerState.from(message);
                lastTick = last.tick();
                return last;
            }
        }
    }
}
