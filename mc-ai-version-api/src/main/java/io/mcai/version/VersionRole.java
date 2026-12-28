package io.mcai.version;

/** Role of a version in the support matrix. */
public enum VersionRole {
    /** Current primary target (latest user-requested release). */
    PRIMARY_TARGET,
    /** Kept as a regression baseline only. */
    REGRESSION_BASELINE,
    /** Exploratory/next release; not a committed target. */
    EXPERIMENTAL,
    /** Explicitly unsupported and excluded. */
    UNSUPPORTED
}
