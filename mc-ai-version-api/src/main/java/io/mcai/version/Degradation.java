package io.mcai.version;

/** Declared degradation (for example render-skip instead of true headless). */
public record Degradation(CapabilityId capability, String mode, String reason, String impact) {
    public Degradation {
        if (capability == null) throw new IllegalArgumentException("degraded capability required");
        if (mode == null || mode.isBlank()) throw new IllegalArgumentException("degradation mode required");
        if (reason == null || reason.isBlank()) throw new IllegalArgumentException("degradation reason required");
        if (impact == null || impact.isBlank()) throw new IllegalArgumentException("degradation impact required");
    }
}
