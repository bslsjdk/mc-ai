package io.mcai.version;

/** Pure-Java capability detection hook for a version adapter; no game classes here. */
@FunctionalInterface
public interface CapabilityDetector {
    CapabilityReport detect(CapabilityDetectionContext context);
}
