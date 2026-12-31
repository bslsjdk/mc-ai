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
 * Tick-driven {@link GeoPathTaskSession.Host} backed by the bridge: each {@link #move} call
 * advances one player_state and one navigation tick; Wait/LookAt are driven by the session.
 * The navigation session is created lazily per Move goal and dropped when the move ends.
 */
public final class GeoPathTaskBridgeHost implements GeoPathTaskSession.Host {
    private final BridgeClient client;
    private final BridgeWorldStateSource source;
    private final int minX, minY, minZ, maxX, maxY, maxZ;
    private PlayerState last;
    private final boolean tickDriven;
    private GeoPathNavigationSession nav;
    private GoalSpec navGoal;
    private io.geopath3d.api.MovementMode navMode;
    private boolean inputHeld;
    private String note = "";
    private float lastInputForward;
    private float lastInputSideways;
    private boolean lastInputJump;
    private boolean lastInputSneak;
    private boolean lastInputSprint;

    public GeoPathTaskBridgeHost(BridgeClient client, BridgeWorldStateSource source,
                                 int minX, int minY, int minZ, int maxX, int maxY, int maxZ) {
        this(client, source, minX, minY, minZ, maxX, maxY, maxZ, false);
    }

    /**
     * @param tickDriven true for a resident task service: world messages are fed in through
     *                   {@link #applyMessage(JsonObject)} on the main loop; move/lookSettled use
     *                   the latest state instead of blocking in {@link #pump()}.
     */
    public GeoPathTaskBridgeHost(BridgeClient client, BridgeWorldStateSource source,
                                 int minX, int minY, int minZ, int maxX, int maxY, int maxZ,
                                 boolean tickDriven) {
        this.client = client;
        this.source = source;
        this.minX = minX; this.minY = minY; this.minZ = minZ;
        this.maxX = maxX; this.maxY = maxY; this.maxZ = maxZ;
        this.tickDriven = tickDriven;
    }

    public boolean tickDriven() { return tickDriven; }

    public String note() { return note; }

    public PlayerState lastState() { return last; }

    public boolean inputHeld() { return inputHeld; }

    public Object worldIdentity() { return source.worldIdentity(); }

    public String worldDimension() { return source.worldDimension(); }

    public BridgeWorldStateSource worldStateSource() { return source; }

    /**
     * Non-blocking bridge message ingestion for the tick-driven service loop. Every message is
     * applied to the world-state source; player_state additionally refreshes {@code last} and
     * the mirrored input echo fields and is returned.
     */
    public PlayerState applyMessage(JsonObject message) {
        if (message == null) return null;
        String type = message.has("type") ? message.get("type").getAsString() : "";
        source.apply(message);
        if (!"player_state".equals(type)) return null;
        last = PlayerState.from(message);
        lastInputForward = message.has("inputForward") ? message.get("inputForward").getAsFloat() : 0f;
        lastInputSideways = message.has("inputSideways") ? message.get("inputSideways").getAsFloat() : 0f;
        lastInputJump = message.has("inputJump") && message.get("inputJump").getAsBoolean();
        lastInputSneak = message.has("inputSneak") && message.get("inputSneak").getAsBoolean();
        lastInputSprint = message.has("inputSprint") && message.get("inputSprint").getAsBoolean();
        return last;
    }

    public float lastInputForward() { return lastInputForward; }
    public float lastInputSideways() { return lastInputSideways; }
    public boolean lastInputJump() { return lastInputJump; }
    public boolean lastInputSneak() { return lastInputSneak; }
    public boolean lastInputSprint() { return lastInputSprint; }

    @Override
    public GeoPathTaskSession.MoveStatus move(GoalSpec goal, long tick) {
        return move(goal, io.geopath3d.api.MovementMode.WALK, tick);
    }

    @Override
    public GeoPathTaskSession.MoveStatus move(GoalSpec goal, io.geopath3d.api.MovementMode mode, long tick) {
        PlayerState state = tickDriven ? last : pump();
        if (state == null) {
            release();
            note = tickDriven ? "no player_state while moving" : "bridge closed while moving";
            return GeoPathTaskSession.MoveStatus.FAILED;
        }
        if (!state.controllable()) {
            release();
            note = "screen open while moving";
            return GeoPathTaskSession.MoveStatus.FAILED;
        }
        if (nav == null || !goal.equals(navGoal) || navMode != mode) {
            release();
            nav = new GeoPathNavigationSession(source, goal, minX, minY, minZ, maxX, maxY, maxZ, 512, mode);
            navGoal = goal;
            navMode = mode;
        }
        GeoPathNavigationSession.Step step = nav.tick(state, state.tick(), false);
        try {
            if (step.phase() == GeoPathNavigationSession.Phase.RUNNING && !step.releaseInput()) {
                if (Float.isFinite(step.output().yawDegrees())) {
                    client.send(BridgeClient.setLook(step.output().yawDegrees(), 0f));
                }
                client.send(BridgeClient.setInput(step.output().forward(), step.output().sideways(),
                        step.output().jump(), step.output().sneak(), step.output().sprint()));
                inputHeld = true;
                return GeoPathTaskSession.MoveStatus.RUNNING;
            }
            if (inputHeld) {
                client.send(BridgeClient.releaseInput());
                inputHeld = false;
            }
        } catch (IOException e) {
            note = "move io error: " + e.getMessage();
            inputHeld = false;
            nav = null;
            navGoal = null;
            navMode = null;
            return GeoPathTaskSession.MoveStatus.FAILED;
        }
        if (step.phase() == GeoPathNavigationSession.Phase.ARRIVED) {
            nav = null;
            navGoal = null;
            navMode = null;
            return GeoPathTaskSession.MoveStatus.ARRIVED;
        }
        if (step.phase() == GeoPathNavigationSession.Phase.FAILED
                || step.phase() == GeoPathNavigationSession.Phase.STALE) {
            note = "move failed: " + step.detail();
            nav = null;
            navGoal = null;
            navMode = null;
            return GeoPathTaskSession.MoveStatus.FAILED;
        }
        return GeoPathTaskSession.MoveStatus.RUNNING;
    }

    @Override
    public void lookAt(float yawDegrees, float pitchDegrees) {
        release();
        try {
            client.send(BridgeClient.setLook(yawDegrees, pitchDegrees));
        } catch (IOException e) {
            note = "look io error: " + e.getMessage();
        }
    }

    @Override
    public boolean lookSettled(float yawDegrees, float pitchDegrees) {
        PlayerState state = tickDriven ? last : pump();
        if (state == null) return false;
        float dy = Math.abs(((state.yaw() - yawDegrees) % 360 + 540) % 360 - 180);
        return dy <= 2.0f && Math.abs(state.pitch() - pitchDegrees) <= 2.0f;
    }

    @Override
    public void releaseInput() {
        release();
    }

    /** Pumps one player_state without advancing navigation (used while paused). */
    public PlayerState pump() {
        try {
            while (true) {
                JsonObject message = client.read();
                if (message == null) return null;
                source.apply(message);
                if ("player_state".equals(message.get("type").getAsString())) {
                    last = PlayerState.from(message);
                    lastInputForward = message.has("inputForward") ? message.get("inputForward").getAsFloat() : 0f;
                    lastInputSideways = message.has("inputSideways") ? message.get("inputSideways").getAsFloat() : 0f;
                    lastInputJump = message.has("inputJump") && message.get("inputJump").getAsBoolean();
                    lastInputSneak = message.has("inputSneak") && message.get("inputSneak").getAsBoolean();
                    lastInputSprint = message.has("inputSprint") && message.get("inputSprint").getAsBoolean();
                    return last;
                }
            }
        } catch (IOException e) {
            note = "bridge io error: " + e.getMessage();
            return null;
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

    private void release() {
        if (inputHeld) {
            try {
                client.send(BridgeClient.releaseInput());
            } catch (IOException ignored) {
                // best effort
            }
            inputHeld = false;
        }
    }
}
