package io.mcai.geopath;

import io.geopath3d.runtime.LocalSupportQuery;
import io.geopath3d.runtime.NavigationExecutionController;
import io.geopath3d.runtime.PlayerState;
import io.geopath3d.runtime.WorldStateSource;

import java.util.Locale;

/**
 * Acceptance verification after a navigation controller reports ARRIVED. The controller (not the
 * probe) decides the terminal state: a position that merely falls inside the probe's tolerance
 * while the controller is still RUNNING is not accepted. Horizontal distance, target height,
 * ground support, grounded state and movement-input release are checked separately.
 */
public final class NavigationArrivalVerifier {
    public static final double HORIZONTAL_TOLERANCE = 0.6;
    public static final double VERTICAL_TOLERANCE = 0.5;

    public record Verdict(boolean accepted, String reason) {
    }

    private NavigationArrivalVerifier() {
    }

    public static Verdict verify(GeoPathNavigationSession.Phase phase,
                                 NavigationExecutionController.State controllerState,
                                 io.mcai.bridge.protocol.PlayerState state,
                                 double goalX, double goalY, double goalZ,
                                 boolean inputReleased, WorldStateSource source) {
        if (phase != GeoPathNavigationSession.Phase.ARRIVED) {
            return new Verdict(false, "session phase is " + phase + ", not ARRIVED");
        }
        if (controllerState != NavigationExecutionController.State.ARRIVED) {
            return new Verdict(false, "controller state is " + controllerState + ", not ARRIVED");
        }
        if (!inputReleased) {
            return new Verdict(false, "movement input is still held");
        }
        double horizontal = Math.hypot(state.x() - goalX, state.z() - goalZ);
        if (horizontal > HORIZONTAL_TOLERANCE) {
            return new Verdict(false, String.format(Locale.ROOT,
                    "horizontal distance %.3f exceeds %.2f", horizontal, HORIZONTAL_TOLERANCE));
        }
        double vertical = Math.abs(state.y() - goalY);
        if (vertical > VERTICAL_TOLERANCE) {
            return new Verdict(false, String.format(Locale.ROOT,
                    "vertical distance %.3f exceeds %.2f", vertical, VERTICAL_TOLERANCE));
        }
        if (!state.onGround()) {
            return new Verdict(false, "player is not on ground at arrival");
        }
        boolean supported;
        try {
            PlayerState player = PlayerState.ofMinecraftFeet(state.x(), state.y(), state.z(),
                    state.width(), state.height(), state.onGround(), state.inWater(), state.inLava(),
                    state.flying(), state.swimming(), state.passenger());
            supported = LocalSupportQuery.isSupported(source, player);
        } catch (RuntimeException failure) {
            return new Verdict(false, "support check failed: " + failure.getMessage());
        }
        if (!supported) {
            return new Verdict(false, "no ground support under arrival position");
        }
        return new Verdict(true, String.format(Locale.ROOT,
                "controller ARRIVED, horizontal=%.3f vertical=%.3f onGround=true supported=true inputReleased=true",
                horizontal, vertical));
    }
}
