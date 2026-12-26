package io.mcai.runtime;

/**
 * Generic client runtime adapter contract. Implementations live in loader-specific modules;
 * this interface only uses pure Java types.
 */
public interface RuntimeAdapter {
    /** Adapter identity and capabilities. */
    RuntimeDescriptor descriptor();

    /** Current immutable snapshot; safe to call from the main thread. */
    RuntimeSnapshot snapshot();

    /** Registers a listener; duplicate registration of the same instance is idempotent. */
    void addListener(RuntimeEventListener listener);

    /** Removes a listener; null is ignored. */
    void removeListener(RuntimeEventListener listener);

    /** Number of currently registered listeners. */
    int listenerCount();
}
