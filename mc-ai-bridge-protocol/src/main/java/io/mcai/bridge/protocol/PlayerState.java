package io.mcai.bridge.protocol;

import com.google.gson.JsonObject;

/** Player state sampled by the agent on the client main thread. */
public record PlayerState(long tick, double x, double y, double z, double vx, double vy, double vz,
                          float yaw, float pitch, boolean onGround, boolean controllable) {
    public static PlayerState from(JsonObject object) {
        return new PlayerState(object.get("tick").getAsLong(),
                object.get("x").getAsDouble(), object.get("y").getAsDouble(), object.get("z").getAsDouble(),
                object.get("vx").getAsDouble(), object.get("vy").getAsDouble(), object.get("vz").getAsDouble(),
                object.get("yaw").getAsFloat(), object.get("pitch").getAsFloat(),
                object.get("onGround").getAsBoolean(),
                !object.has("controllable") || object.get("controllable").getAsBoolean());
    }
}
