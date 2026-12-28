package io.mcai.version;

/** Test/evidence category; simulated evidence never lifts a version to SUPPORTED. */
public enum EvidenceKind {
    SIMULATED,
    REAL_CLIENT,
    REAL_SERVER,
    CI_PIPELINE
}
