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
}
