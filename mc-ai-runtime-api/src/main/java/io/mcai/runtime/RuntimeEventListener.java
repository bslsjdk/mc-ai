package io.mcai.runtime;

/**
 * Receives runtime events. Adapters invoke listeners on the game client main thread.
 * Listener exceptions are isolated by {@link RuntimeEventDispatcher}.
 */
@FunctionalInterface
public interface RuntimeEventListener {
    void onRuntimeEvent(RuntimeEvent event);
}
