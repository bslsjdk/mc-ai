package io.mcai.version;

/** One invocation's execution state, result verification and error/missing reason. */
public record CapabilityExecution(String requestId, CapabilityId capability, String operation,
                                  OperationState state, boolean verified, String detail,
                                  CapabilityError error) {
    public CapabilityExecution {
        if (requestId == null || requestId.isBlank()) throw new IllegalArgumentException("requestId required");
        if (capability == null) throw new IllegalArgumentException("capability required");
        if (operation == null || operation.isBlank()) throw new IllegalArgumentException("operation required");
        if (state == null) throw new IllegalArgumentException("state required");
        if (detail == null) detail = "";
        if (state == OperationState.VERIFIED && !verified) {
            throw new IllegalArgumentException("VERIFIED execution requires verified=true");
        }
        if (state == OperationState.FAILED && error == null) {
            throw new IllegalArgumentException("FAILED execution requires an error");
        }
        if ((state == OperationState.UNSUPPORTED || state == OperationState.TIMEOUT) && detail.isBlank()) {
            throw new IllegalArgumentException(state + " execution requires a detail/missing reason");
        }
        if (state == OperationState.UNSUPPORTED && error != null && error.reason() == MissingReason.INTERNAL_ERROR) {
            throw new IllegalArgumentException("UNSUPPORTED must not report INTERNAL_ERROR");
        }
    }
}
