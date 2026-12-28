package io.mcai.version;

/** Machine-readable capability/execution error with a missing/unsupported reason. */
public record CapabilityError(String code, String message, boolean retryable, MissingReason reason) {
    public CapabilityError {
        if (code == null || code.isBlank()) throw new IllegalArgumentException("error code required");
        if (message == null || message.isBlank()) throw new IllegalArgumentException("error message required");
        if (reason == null) throw new IllegalArgumentException("missing reason required");
        code = code.strip();
        message = message.strip();
    }
}
