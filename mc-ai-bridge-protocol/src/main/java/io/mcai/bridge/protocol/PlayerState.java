package io.mcai.bridge.protocol;

import com.google.gson.JsonObject;

/** Player state sampled by the agent on the client main thread. */
public record PlayerState(long tick, double x, double y, double z, double vx, double vy, double vz,
                          float yaw, float pitch, boolean onGround, boolean controllable,
                          double width, double height, boolean inWater, boolean inLava,
                          boolean flying, boolean swimming, boolean passenger,
                          boolean sneaking, boolean sprinting, double eyeHeight,
                          double gravity, double stepHeight, double jumpVelocity, double groundSpeed,
                          double groundSlipperiness, double airSpeed, double sprintAirSpeed) {
    /** Defaults keep older agents readable: vanilla standing player size, all flags false. */
    public static final double DEFAULT_WIDTH = 0.6;
    public static final double DEFAULT_HEIGHT = 1.8;
    public static final double DEFAULT_EYE_HEIGHT = 1.62;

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
                object.has("passenger") && object.get("passenger").getAsBoolean(),
                object.has("sneaking") && object.get("sneaking").getAsBoolean(),
                object.has("sprinting") && object.get("sprinting").getAsBoolean(),
                object.has("eyeHeight") ? object.get("eyeHeight").getAsDouble() : DEFAULT_EYE_HEIGHT,
                number(object, "gravity"), number(object, "stepHeight"), number(object, "jumpVelocity"),
                number(object, "groundSpeed"), number(object, "groundSlipperiness"),
                number(object, "airSpeed"), number(object, "sprintAirSpeed"));
    }

    /** Missing motion fields read as NaN: the adapter then keeps the static (no motion) planner. */
    private static double number(JsonObject object, String key) {
        return object.has(key) ? object.get(key).getAsDouble() : Double.NaN;
    }
}
