package io.mcai.bridge.protocol;

import com.google.gson.JsonObject;

/** Player state sampled by the agent on the client main thread. */
public record PlayerState(long tick, double x, double y, double z, double vx, double vy, double vz,
                          float yaw, float pitch, boolean onGround, boolean controllable,
                          double width, double height, boolean inWater, boolean inLava,
                          boolean flying, boolean swimming, boolean passenger) {
    /** Defaults keep older agents readable: vanilla standing player size, all flags false. */
    public static final double DEFAULT_WIDTH = 0.6;
    public static final double DEFAULT_HEIGHT = 1.8;

    public static PlayerState from(JsonObject object) {
        return new PlayerState(object.get("tick").getAsLong(),
                object.get("x").getAsDouble(), object.get("y").getAsDouble(), object.get("z").getAsDouble(),
                object.get("vx").getAsDouble(), object.get("vy").getAsDouble(), object.get("vz").getAsDouble(),
                object.get("yaw").getAsFloat(), object.get("pitch").getAsFloat(),
                object.get("onGround").getAsBoolean(),
                !object.has("controllable") || object.get("controllable").getAsBoolean(),
                object.has("width") ? object.get("width").getAsDouble() : DEFAULT_WIDTH,
                object.has("height") ? object.get("height").getAsDouble() : DEFAULT_HEIGHT,
                object.has("inWater") && object.get("inWater").getAsBoolean(),
                object.has("inLava") && object.get("inLava").getAsBoolean(),
                object.has("flying") && object.get("flying").getAsBoolean(),
                object.has("swimming") && object.get("swimming").getAsBoolean(),
                object.has("passenger") && object.get("passenger").getAsBoolean());
    }
}
