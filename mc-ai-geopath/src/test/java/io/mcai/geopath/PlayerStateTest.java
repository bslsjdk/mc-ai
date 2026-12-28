package io.mcai.geopath;

import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import io.mcai.bridge.protocol.PlayerState;
import org.junit.jupiter.api.Test;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

class PlayerStateTest {
    private static JsonObject json(String text) {
        return JsonParser.parseString(text).getAsJsonObject();
    }

    @Test
    void oldAgentMessagesUseStandingDefaults() {
        PlayerState state = PlayerState.from(json("""
                {"tick":7,"x":1.5,"y":64.0,"z":-2.5,"vx":0.1,"vy":0.0,"vz":-0.1,
                 "yaw":90.0,"pitch":0.0,"onGround":true,"controllable":true}
                """));
        assertEquals(0.6, state.width());
        assertEquals(1.8, state.height());
        assertFalse(state.inWater());
        assertFalse(state.inLava());
        assertFalse(state.flying());
        assertFalse(state.swimming());
        assertFalse(state.passenger());
        assertFalse(state.sneaking());
        assertFalse(state.sprinting());
        assertEquals(1.62, state.eyeHeight());
        assertTrue(Double.isNaN(state.gravity()));
        assertTrue(Double.isNaN(state.groundSlipperiness()));
        assertTrue(state.onGround());
        assertTrue(state.controllable());
    }

    @Test
    void newAgentFieldsAreRead() {
        PlayerState state = PlayerState.from(json("""
                {"tick":8,"x":1.5,"y":64.0,"z":-2.5,"vx":0.1,"vy":0.2,"vz":-0.1,
                 "yaw":90.0,"pitch":0.0,"onGround":false,"controllable":true,
                 "width":0.6,"height":1.5,"inWater":true,"inLava":false,"flying":false,
                 "swimming":true,"passenger":false}
                """));
        assertEquals(0.6, state.width());
        assertEquals(1.5, state.height());
        assertTrue(state.inWater());
        assertFalse(state.inLava());
        assertFalse(state.flying());
        assertTrue(state.swimming());
        assertFalse(state.passenger());
        assertFalse(state.onGround());
    }

    @Test
    void sneakAndSprintFieldsAreRead() {
        PlayerState state = PlayerState.from(json("""
                {"tick":10,"x":1.5,"y":64.0,"z":-2.5,"vx":0.1,"vy":0.0,"vz":-0.1,
                 "yaw":90.0,"pitch":0.0,"onGround":true,"controllable":true,
                 "width":0.6,"height":1.5,"sneaking":true,"sprinting":false,"eyeHeight":1.27}
                """));
        assertTrue(state.sneaking());
        assertFalse(state.sprinting());
        assertEquals(1.27, state.eyeHeight());
        assertEquals(1.5, state.height());
    }

    @Test
    void motionFieldsAreRead() {
        PlayerState state = PlayerState.from(json("""
                {"tick":9,"x":1.5,"y":64.0,"z":-2.5,"vx":0.1,"vy":0.2,"vz":-0.1,
                 "yaw":90.0,"pitch":0.0,"onGround":true,"controllable":true,
                 "width":0.6,"height":1.8,"inWater":false,"inLava":false,"flying":false,
                 "swimming":false,"passenger":false,"gravity":0.08,"stepHeight":0.6,
                 "jumpVelocity":0.42,"groundSpeed":0.1,"groundSlipperiness":0.6,
                 "airSpeed":0.02,"sprintAirSpeed":0.025999999}
                """));
        assertEquals(0.08, state.gravity());
        assertEquals(0.6, state.stepHeight());
        assertEquals(0.42, state.jumpVelocity());
        assertEquals(0.1, state.groundSpeed());
        assertEquals(0.6, state.groundSlipperiness());
        assertEquals(0.02, state.airSpeed());
        assertEquals(0.025999999, state.sprintAirSpeed());
    }
}
