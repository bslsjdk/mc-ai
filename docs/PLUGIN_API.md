# mc-ai Plugin API (Phase 2)

## Defining a plugin

A plugin is a Java class implementing `io.mcai.api.McAiPlugin` and an immutable
`PluginDescriptor`:

```java
McAiPlugin plugin = new McAiPlugin() {
    @Override public void onStart(PluginContext context) { /* initialize */ }
    @Override public void onStop(PluginContext context) { /* release resources */ }
};

PluginDescriptor descriptor = new PluginDescriptor(
        "example-plugin",            // id: lowercase letters/digits with . _ - separators
        "1.0.0",                     // plugin version: MAJOR.MINOR.PATCH
        PluginApiVersion.CURRENT,    // required plugin API version
        List.of(new PluginDependency("base-plugin")), // required dependencies
        List.of(),                   // optional dependencies
        Set.of(PluginCapability.CORE));
```

Validation rules:

- Plugin id: `^[a-z][a-z0-9]*(?:[._-][a-z0-9]+)*$`, 1–64 characters.
- Plugin version: `MAJOR.MINOR.PATCH` with optional `-`/`+` suffix.
- API version: `MAJOR.MINOR`; compatibility requires the same major and plugin minor <= current
  minor (`PluginApiVersion.CURRENT` is `1.0`). Incompatible versions are rejected at registration.
- Duplicate dependency ids within a descriptor are rejected.
- Null lists/sets/entries are rejected at descriptor construction.

## Declaring dependencies

- Required dependencies: `PluginDependency` entries in `dependencies`. A missing required
  dependency fails validation before any plugin starts.
- Optional dependencies: entries in `optionalDependencies`. Missing optional dependencies are
  allowed; if the optional dependency is registered, it is ordered before the dependent.
- Dependencies are identified by plugin id. Dependency cycles (including self-dependency) are
  rejected.

## Registering

```java
PluginManager manager = new PluginManager();
manager.register(plugin, descriptor);
```

Registration only accepts explicit Java instances provided by the program. Duplicate ids and
incompatible API versions throw `PluginException`; the registry is not modified on rejection.

## Starting and stopping

```java
manager.resolveOrder(); // validates graph and returns deterministic order (no state change)
manager.startAll();     // starts in dependency order, rolls back on failure
manager.stopAll();      // stops in reverse start order; idempotent
manager.start("id");    // requires required dependencies already STARTED
manager.stop("id");     // idempotent for non-started plugins
```

Lifecycle order is deterministic: required/present optional dependencies before dependents;
independent plugins in lexicographic plugin-id order. Stop order is the reverse of the actual
start order.

## Errors, states and exceptions

- `PluginState`: `REGISTERED`, `STARTING`, `STARTED`, `STOPPING`, `STOPPED`, `FAILED`.
- `PluginException` carries an optional `pluginId`, a message and the original cause.
- A plugin whose `onStart` throws is marked `FAILED`; all started plugins are stopped in reverse
  order. Rollback stop failures are attached as suppressed exceptions. The kernel never reports
  a failed startup as healthy.
- A plugin whose `onStop` throws is marked `FAILED`; `stopAll()` still attempts to stop the
  remaining started plugins and throws after preserving the first failure.
- Repeated `stop()`/`stopAll()` calls do not call `onStop` again.

## Context and services

`PluginContext` exposes only typed Java service interfaces:

```java
context.registerService(MyService.class, implementation);
Optional<MyService> service = context.findService(MyService.class);
```

The service type must be an interface, the instance must implement it, duplicate service types
are rejected, and services are removed when the owning plugin stops or fails. No Minecraft,
loader or class-loader types are exposed.

External modules that do not have a `PluginContext` (for example a loader adapter) can obtain a
registered service from the manager without knowing the owning plugin id:

```java
Optional<MyService> service = manager.findService(MyService.class);
```

The service is visible only while the owning plugin is `STARTED`; it disappears when the plugin
stops or fails. Phase 2 uses this to expose the Fabric `RuntimeAdapter` as a generic service
registered by the built-in `mc-ai-runtime` plugin.

## Not supported in Phase 2

- Scanning or loading external JARs or directories.
- Dynamic class loaders, AI-generated plugin code or sandboxing.
- Plugin signing, permissions or isolated execution.
- World/block/entity access, navigation, movement control, mining, inventory, model inference,
  MCP or GeoPath3D integration.
