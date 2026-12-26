package io.mcai.runtime;

import java.util.Objects;
import java.util.concurrent.CopyOnWriteArrayList;
import java.util.function.Consumer;

/**
 * Thread-safe listener registry and event dispatcher.
 *
 * <p>Registration is idempotent (the same listener instance is only stored once). Dispatch
 * iterates a snapshot; a listener throwing any {@link Throwable} never prevents other listeners
 * from receiving the event. Exceptions are reported to the optional error handler, which itself
 * is also isolated from dispatch.
 */
public final class RuntimeEventDispatcher {
    private final CopyOnWriteArrayList<RuntimeEventListener> listeners = new CopyOnWriteArrayList<>();
    private volatile Consumer<Throwable> errorHandler;

    public void addListener(RuntimeEventListener listener) {
        if (listener == null) {
            throw new IllegalArgumentException("listener must not be null");
        }
        listeners.addIfAbsent(listener);
    }

    public void removeListener(RuntimeEventListener listener) {
        if (listener == null) {
            return;
        }
        listeners.remove(listener);
    }

    public int listenerCount() {
        return listeners.size();
    }

    public void setErrorHandler(Consumer<Throwable> handler) {
        this.errorHandler = handler;
    }

    /** Delivers the event to every listener, isolating listener failures. Returns delivery count. */
    public int dispatch(RuntimeEvent event) {
        Objects.requireNonNull(event, "event");
        int delivered = 0;
        for (RuntimeEventListener listener : listeners) {
            try {
                listener.onRuntimeEvent(event);
                delivered++;
            } catch (Throwable failure) {
                Consumer<Throwable> handler = errorHandler;
                if (handler != null) {
                    try {
                        handler.accept(failure);
                    } catch (Throwable ignored) {
                        // error reporting must never break dispatch or the client tick
                    }
                }
            }
        }
        return delivered;
    }
}
