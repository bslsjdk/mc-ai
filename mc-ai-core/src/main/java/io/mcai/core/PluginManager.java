package io.mcai.core;

import io.mcai.api.McAiPlugin;
import io.mcai.api.PluginApiVersion;
import io.mcai.api.PluginContext;
import io.mcai.api.PluginDependency;
import io.mcai.api.PluginDescriptor;
import io.mcai.api.PluginException;
import io.mcai.api.PluginState;

import java.util.ArrayList;
import java.util.Collections;
import java.util.LinkedHashMap;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Map;
import java.util.Optional;
import java.util.PriorityQueue;
import java.util.Set;

/**
 * Explicit plugin registry and lifecycle kernel.
 *
 * <p>Plugins are only accepted as already-constructed Java instances supplied by the program.
 * This class never scans JARs, never creates class loaders and never executes external code.
 *
 * <p>Dependency resolution uses Kahn's topological sort with a natural-order priority queue:
 * O((V + E) log V) time (V plugins, E declared dependency edges) and O(V + E) memory. A plugin
 * with no dependency edges is started in lexicographic plugin-id order, making the order
 * deterministic for the same input.
 */
public final class PluginManager {
    private final Map<String, Registration> registrations = new LinkedHashMap<>();
    private final Map<Class<?>, ServiceEntry> services = new LinkedHashMap<>();
    private final List<String> startedOrder = new ArrayList<>();

    /** Registers an explicitly constructed plugin instance. */
    public void register(McAiPlugin plugin, PluginDescriptor descriptor) {
        if (plugin == null) {
            throw new PluginException("Plugin instance must not be null");
        }
        if (descriptor == null) {
            throw new PluginException("Plugin descriptor must not be null");
        }
        String id = descriptor.id();
        if (registrations.containsKey(id)) {
            throw new PluginException(id, "Duplicate plugin id: " + id, null);
        }
        if (!PluginApiVersion.CURRENT.isCompatibleWith(descriptor.apiVersion())) {
            throw new PluginException(id, "Plugin '" + id + "' requires API " + descriptor.apiVersion()
                    + " but current API is " + PluginApiVersion.CURRENT, null);
        }
        Registration registration = new Registration(plugin, descriptor, new CorePluginContext(id));
        registrations.put(id, registration);
    }

    /**
     * Validates dependencies and returns the deterministic startup order without changing state.
     */
    public List<String> resolveOrder() {
        Map<String, Integer> indegree = new LinkedHashMap<>();
        Map<String, List<String>> dependents = new LinkedHashMap<>();
        for (String id : registrations.keySet()) {
            indegree.put(id, 0);
            dependents.put(id, new ArrayList<>());
        }
        for (Registration registration : registrations.values()) {
            String id = registration.descriptor.id();
            Set<String> edges = new LinkedHashSet<>();
            for (PluginDependency dependency : registration.descriptor.dependencies()) {
                String depId = dependency.pluginId();
                if (!registrations.containsKey(depId)) {
                    throw new PluginException(id, "Plugin '" + id + "' is missing required dependency '"
                            + depId + "'", null);
                }
                edges.add(depId);
            }
            for (PluginDependency dependency : registration.descriptor.optionalDependencies()) {
                String depId = dependency.pluginId();
                if (registrations.containsKey(depId)) {
                    edges.add(depId);
                }
            }
            for (String depId : edges) {
                dependents.get(depId).add(id);
                indegree.put(id, indegree.get(id) + 1);
            }
        }
        PriorityQueue<String> ready = new PriorityQueue<>();
        for (Map.Entry<String, Integer> entry : indegree.entrySet()) {
            if (entry.getValue() == 0) {
                ready.add(entry.getKey());
            }
        }
        List<String> order = new ArrayList<>(registrations.size());
        while (!ready.isEmpty()) {
            String id = ready.poll();
            order.add(id);
            for (String dependent : dependents.get(id)) {
                int remaining = indegree.get(dependent) - 1;
                indegree.put(dependent, remaining);
                if (remaining == 0) {
                    ready.add(dependent);
                }
            }
        }
        if (order.size() != registrations.size()) {
            List<String> cyclic = new ArrayList<>();
            for (Map.Entry<String, Integer> entry : indegree.entrySet()) {
                if (entry.getValue() > 0) {
                    cyclic.add(entry.getKey());
                }
            }
            Collections.sort(cyclic);
            throw new PluginException("Dependency cycle detected among plugins: " + cyclic);
        }
        return List.copyOf(order);
    }

    /**
     * Starts all registered plugins in deterministic dependency order.
     *
     * <p>If any plugin fails to start, already started plugins are stopped in reverse start
     * order, the failing plugin is left FAILED, and the original exception is preserved with any
     * rollback failures attached as suppressed exceptions.
     */
    public void startAll() {
        List<String> order = resolveOrder();
        for (String id : order) {
            Registration registration = registrations.get(id);
            if (registration.state == PluginState.STARTED) {
                continue;
            }
            try {
                startOne(registration);
            } catch (PluginException failure) {
                rollbackStarted(failure);
                throw failure;
            }
        }
    }

    /** Starts one plugin whose required dependencies are already STARTED. */
    public void start(String id) {
        Registration registration = requireRegistration(id);
        if (registration.state == PluginState.STARTED) {
            return;
        }
        startOne(registration);
    }

    private void startOne(Registration registration) {
        String id = registration.descriptor.id();
        if (registration.state == PluginState.STARTING || registration.state == PluginState.STOPPING) {
            throw new PluginException(id, "Plugin '" + id + "' is already transitioning: "
                    + registration.state, null);
        }
        for (PluginDependency dependency : registration.descriptor.dependencies()) {
            Registration dep = registrations.get(dependency.pluginId());
            if (dep == null || dep.state != PluginState.STARTED) {
                throw new PluginException(id, "Plugin '" + id + "' requires dependency '"
                        + dependency.pluginId() + "' to be STARTED", null);
            }
        }
        registration.state = PluginState.STARTING;
        try {
            registration.plugin.onStart(registration.context);
        } catch (Throwable failure) {
            registration.state = PluginState.FAILED;
            releaseServices(id);
            throw new PluginException(id, "Failed to start plugin '" + id + "': "
                    + messageOf(failure), failure);
        }
        registration.state = PluginState.STARTED;
        startedOrder.add(id);
    }

    /** Stops all started plugins in reverse start order. Repeated calls are idempotent. */
    public void stopAll() {
        List<String> snapshot = new ArrayList<>(startedOrder);
        Collections.reverse(snapshot);
        Throwable firstFailure = null;
        String firstPlugin = null;
        for (String id : snapshot) {
            Registration registration = registrations.get(id);
            if (registration == null || registration.state != PluginState.STARTED) {
                startedOrder.remove(id);
                continue;
            }
            try {
                stopOne(registration);
            } catch (PluginException failure) {
                if (firstFailure == null) {
                    firstFailure = failure.getCause() == null ? failure : failure.getCause();
                    firstPlugin = id;
                } else if (firstFailure != failure.getCause() && failure.getCause() != null) {
                    firstFailure.addSuppressed(failure.getCause());
                }
            }
        }
        if (firstFailure != null) {
            throw new PluginException(firstPlugin, "Failed to stop plugin '" + firstPlugin + "': "
                    + messageOf(firstFailure), firstFailure);
        }
    }

    /** Stops one started plugin. Stopping an already stopped or never started plugin is a no-op. */
    public void stop(String id) {
        Registration registration = requireRegistration(id);
        if (registration.state != PluginState.STARTED) {
            return;
        }
        stopOne(registration);
    }

    private void stopOne(Registration registration) {
        String id = registration.descriptor.id();
        registration.state = PluginState.STOPPING;
        try {
            registration.plugin.onStop(registration.context);
        } catch (Throwable failure) {
            registration.state = PluginState.FAILED;
            startedOrder.remove(id);
            releaseServices(id);
            throw new PluginException(id, "Failed to stop plugin '" + id + "': "
                    + messageOf(failure), failure);
        }
        registration.state = PluginState.STOPPED;
        startedOrder.remove(id);
        releaseServices(id);
    }

    private void rollbackStarted(Throwable primary) {
        List<String> snapshot = new ArrayList<>(startedOrder);
        Collections.reverse(snapshot);
        for (String id : snapshot) {
            Registration registration = registrations.get(id);
            if (registration == null || registration.state != PluginState.STARTED) {
                startedOrder.remove(id);
                continue;
            }
            registration.state = PluginState.STOPPING;
            try {
                registration.plugin.onStop(registration.context);
                registration.state = PluginState.STOPPED;
            } catch (Throwable rollbackFailure) {
                registration.state = PluginState.FAILED;
                if (rollbackFailure != primary) {
                    primary.addSuppressed(rollbackFailure);
                }
            } finally {
                startedOrder.remove(id);
                releaseServices(id);
            }
        }
    }

    /**
     * Looks up a service registered by a started plugin. This is the generic external access
     * point used by modules that obtain an adapter through the plugin API.
     */
    public <T> Optional<T> findService(Class<T> serviceType) {
        if (serviceType == null) {
            throw new PluginException("Service type must not be null");
        }
        ServiceEntry entry = services.get(serviceType);
        if (entry == null) {
            return Optional.empty();
        }
        return Optional.of(serviceType.cast(entry.service));
    }

    public PluginState stateOf(String id) {
        return requireRegistration(id).state;
    }

    public Map<String, PluginState> states() {
        Map<String, PluginState> copy = new LinkedHashMap<>();
        for (Registration registration : registrations.values()) {
            copy.put(registration.descriptor.id(), registration.state);
        }
        return Collections.unmodifiableMap(copy);
    }

    /** Actual start order of currently started plugins (oldest first). */
    public List<String> startupOrder() {
        return List.copyOf(startedOrder);
    }

    private Registration requireRegistration(String id) {
        if (id == null) {
            throw new PluginException("Plugin id must not be null");
        }
        Registration registration = registrations.get(id);
        if (registration == null) {
            throw new PluginException(id, "Unknown plugin id: " + id, null);
        }
        return registration;
    }

    private void releaseServices(String ownerId) {
        services.entrySet().removeIf(entry -> entry.getValue().ownerId.equals(ownerId));
    }

    private static String messageOf(Throwable failure) {
        String message = failure.getMessage();
        return message == null || message.isBlank() ? failure.getClass().getName() : message;
    }

    private static final class Registration {
        final McAiPlugin plugin;
        final PluginDescriptor descriptor;
        final CorePluginContext context;
        PluginState state = PluginState.REGISTERED;

        Registration(McAiPlugin plugin, PluginDescriptor descriptor, CorePluginContext context) {
            this.plugin = plugin;
            this.descriptor = descriptor;
            this.context = context;
        }
    }

    private static final class ServiceEntry {
        final String ownerId;
        final Object service;

        ServiceEntry(String ownerId, Object service) {
            this.ownerId = ownerId;
            this.service = service;
        }
    }

    private final class CorePluginContext implements PluginContext {
        private final String pluginId;

        CorePluginContext(String pluginId) {
            this.pluginId = pluginId;
        }

        @Override
        public String pluginId() {
            return pluginId;
        }

        @Override
        public <T> void registerService(Class<T> serviceType, T service) {
            if (serviceType == null) {
                throw new PluginException(pluginId, "Service type must not be null", null);
            }
            if (service == null) {
                throw new PluginException(pluginId, "Service instance must not be null", null);
            }
            if (!serviceType.isInterface()) {
                throw new PluginException(pluginId, "Service type must be an interface: "
                        + serviceType.getName(), null);
            }
            if (!serviceType.isInstance(service)) {
                throw new PluginException(pluginId, "Service instance does not implement "
                        + serviceType.getName(), null);
            }
            ServiceEntry existing = services.get(serviceType);
            if (existing != null) {
                throw new PluginException(pluginId, "Service already registered: "
                        + serviceType.getName() + " (owner " + existing.ownerId + ")", null);
            }
            services.put(serviceType, new ServiceEntry(pluginId, service));
        }

        @Override
        public <T> Optional<T> findService(Class<T> serviceType) {
            if (serviceType == null) {
                throw new PluginException(pluginId, "Service type must not be null", null);
            }
            ServiceEntry entry = services.get(serviceType);
            if (entry == null) {
                return Optional.empty();
            }
            return Optional.of(serviceType.cast(entry.service));
        }
    }
}
