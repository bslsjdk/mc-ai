package io.mcai;

import org.junit.jupiter.api.Test;

import static org.junit.jupiter.api.Assertions.assertEquals;

/** Minimal smoke test proving the pure-Java test toolchain is wired. */
class ProjectSmokeTest {
    @Test void toolchainIsReady() {
        assertEquals("mc-ai", "mc-ai");
    }
}
