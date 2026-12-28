package io.mcai.version;

/** A concrete evidence reference (commit, CI run/job, log, probe marker). */
public record VersionEvidence(EvidenceKind kind, String reference, String note) {
    public VersionEvidence {
        if (kind == null) throw new IllegalArgumentException("evidence kind required");
        if (reference == null || reference.isBlank()) throw new IllegalArgumentException("evidence reference required");
        if (note == null) throw new IllegalArgumentException("evidence note required");
        reference = reference.strip();
        note = note.strip();
    }

    public boolean real() {
        return kind == EvidenceKind.REAL_CLIENT || kind == EvidenceKind.REAL_SERVER || kind == EvidenceKind.CI_PIPELINE;
    }
}
